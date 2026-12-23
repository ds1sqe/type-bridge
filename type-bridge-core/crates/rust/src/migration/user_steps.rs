//! Schema-branded migration callbacks running step plans on the engine's transaction.
use std::collections::BTreeMap;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::migration::MigrationStepId;
use type_bridge_orm::TransactionContext;

use crate::Result;
use crate::schema::{PlanSchema, Schema};
use crate::step::{AllowedIn, IntoPlan, OfSchema, Read};

/// Callback-scoped execution on the engine's managed write transaction.
///
/// Typed step plans and raw TypeQL share one transaction. The engine commits
/// data and its completion marker together. Retained handles become invalid
/// when the callback returns.
pub struct MigrationTransaction<S: Schema> {
    tx: TransactionContext,
    schema: PhantomData<fn() -> S>,
}

impl<S: PlanSchema> MigrationTransaction<S> {
    /// Run a read plan in this callback's transaction, including its earlier writes.
    pub async fn read<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Kind: AllowedIn<Read>,
        P::Schema: OfSchema<S>,
    {
        self.write(plan).await
    }

    /// Run a plan in this callback's transaction and return its typed answer.
    /// The migration engine commits when the callback succeeds and the
    /// transaction is still usable. After a dispatched write fails, later
    /// calls and a normal callback return report the first failure.
    /// Bulk rows require staging and return `plan_batch_requires_staging` here.
    pub async fn write<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Schema: OfSchema<S>,
    {
        crate::step::execute_borrowed(&self.tx, plan).await
    }
}

impl<S: Schema> MigrationTransaction<S> {
    /// Execute raw TypeQL and return the same JSON answer as `Database::execute_query`.
    pub async fn execute_query(&self, query: &str) -> crate::Result<serde_json::Value> {
        use type_bridge_orm::session::raw::ContextQueryError;
        let bytes = self
            .tx
            .execute_query_classified(query)
            .await
            .map_err(|error| match error {
                ContextQueryError::Raw(error) => crate::Error::from_raw(error),
                ContextQueryError::Refused(cause) => crate::Error::from_sdk(*cause),
            })?;
        serde_json::from_slice(&bytes).map_err(|_| {
            crate::Error::coded(
                crate::ErrorCode::RAW_ANSWER_ENCODING,
                Vec::new(),
                "raw query returned invalid JSON",
                None,
            )
        })
    }
}

type Callback<S> = Arc<
    dyn Fn(MigrationTransaction<S>) -> Pin<Box<dyn Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;
type Functions<S> = BTreeMap<MigrationStepId, (Callback<S>, Option<Callback<S>>)>;

pub(super) struct UserSteps<S: Schema>(Functions<S>);
impl<S: Schema> Default for UserSteps<S> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}
impl<S: Schema> Clone for UserSteps<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<S: Schema> std::fmt::Debug for UserSteps<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.keys()).finish()
    }
}
impl<S: Schema> UserSteps<S> {
    pub(super) fn insert(
        &mut self,
        id: &str,
        forward: Callback<S>,
        reverse: Option<Callback<S>>,
    ) -> Result<()> {
        let id = MigrationStepId::new(id).map_err(super::migration_diagnostic)?;
        if self.0.contains_key(&id) {
            return Err(super::migration_diagnostic(Diagnostic::new(
                ErrorCode::MIGRATION_USER_STEP_DUPLICATE,
                "A callback is already registered for this step",
            )));
        }
        self.0.insert(id, (forward, reverse));
        Ok(())
    }

    pub(super) fn bind(&self) -> Result<type_bridge_schema_migration_typedb::MigrationUserSteps> {
        if self.0.is_empty() {
            return Ok(Default::default());
        }
        let mut result = type_bridge_schema_migration_typedb::MigrationUserSteps::default();
        let bind = |callback: &Callback<S>| {
            let callback = Arc::clone(callback);
            move |tx| {
                let future = callback(MigrationTransaction {
                    tx,
                    schema: PhantomData,
                });
                async move {
                    future.await.map_err(|error| Diagnostic::new(
                    ErrorCode::MIGRATION_USER_STEP_FAILED,
                    format!("user migration callback failed; its transaction will be rolled back: {error}")).with_detail("cause", error.to_string()))
                }
            }
        };
        for (id, (forward, reverse)) in &self.0 {
            match reverse {
                Some(reverse) => {
                    result.register_with_reverse(id.clone(), bind(forward), bind(reverse))
                }
                None => result.register(id.clone(), bind(forward)),
            }
            .map_err(super::migration_diagnostic)?;
        }
        Ok(result)
    }
}
