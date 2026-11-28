#![deny(missing_docs)]
//! Staged transactions: [`Database::transaction`](crate::Database::transaction)
//! and [`ProxyDatabase::transaction`](crate::ProxyDatabase::transaction).
//!
//! Nothing reaches TypeDB until [`Transaction::commit`]: commit opens one
//! provider transaction, runs every staged plan in order and commits. A
//! failing plan stops the commit and nothing is stored. Each staged plan's
//! [`Pending`] answer resolves only after a successful commit.

use std::marker::PhantomData;
use type_bridge_contract::error_code::ErrorCode;

pub use crate::plan::Pending;
pub(crate) use type_bridge_orm::session::staged::PendingError;
pub use type_bridge_orm::session::staged::{PlanAnswer, TransactionKind, TransactionOptions};

use crate::plan::{Plan, PlanResult, StageSchema};
use crate::schema::Schema;

/// A reusable staged transaction over plans of schema `S`.
///
/// - [`Self::stage`] queues a plan and returns its pending answer.
/// - [`Self::commit`] runs the queue as one atomic provider transaction. A
///   `Read` transaction is closed instead of committed.
/// - [`Self::rollback`] discards the queue and keeps the transaction
///   usable; [`Self::close`] ends it.
///
/// The kind comes from [`TransactionOptions::kind`], or is inferred as
/// `Write` when a staged plan writes. A `Read` transaction refuses write
/// plans and a `Schema` transaction refuses every plan, both at stage time;
/// schema changes go through migrations. Dropping the transaction discards
/// its queue without committing.
pub struct Transaction<S: Schema> {
    inner: type_bridge_orm::session::staged::Transaction,
    origin: type_bridge_orm::ProjectedQueryOrigin,
    installed: Option<std::sync::Arc<type_bridge_orm::InstalledRuntimeProjection>>,
    registry: Option<std::sync::Arc<type_bridge_orm::_registry::DescriptorRegistry>>,
    marker: PhantomData<fn() -> S>,
}

impl<S: Schema> std::fmt::Debug for Transaction<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl<S: Schema> Transaction<S> {
    pub(crate) fn new(inner: type_bridge_orm::session::staged::Transaction) -> Self {
        Self {
            inner,
            installed: None,
            registry: None,
            origin: type_bridge_orm::ProjectedQueryOrigin::remote_unbound(),
            marker: PhantomData,
        }
    }

    pub(crate) fn with_origin(mut self, origin: type_bridge_orm::ProjectedQueryOrigin) -> Self {
        self.origin = origin;
        self
    }

    /// The projection origin models of this transaction are read through.
    pub(crate) fn origin(&self) -> &type_bridge_orm::ProjectedQueryOrigin {
        &self.origin
    }

    /// The ORM transaction the native step layer stages on.
    pub(crate) fn inner_mut(&mut self) -> &mut type_bridge_orm::session::staged::Transaction {
        &mut self.inner
    }

    pub(crate) fn with_query_schema(
        mut self,
        installed: Option<std::sync::Arc<type_bridge_orm::InstalledRuntimeProjection>>,
        registry: Option<std::sync::Arc<type_bridge_orm::_registry::DescriptorRegistry>>,
    ) -> Self {
        self.installed = installed;
        self.registry = registry;
        self
    }

    /// Author typed reads queued on this transaction, seeing earlier writes.
    ///
    /// Each terminal returns a [`crate::query::Pending`] with the direct
    /// terminal's output type. Drop the session before committing.
    ///
    /// Missing schema authority is reported at the terminal.
    pub fn query(&mut self) -> crate::query::QuerySession<'_, S, crate::query::Staged> {
        self.query_with_resources(Default::default(), Default::default())
    }

    /// Author staged typed reads with a caller resource policy and cancellation.
    /// Transaction limits remain an additional ceiling at commit.
    ///
    /// Missing schema authority is reported at the terminal.
    pub fn query_with_resources(
        &mut self,
        resources: type_bridge_orm::QueryExecutionResourceLimits,
        cancellation: type_bridge_orm::AnswerCancellation,
    ) -> crate::query::QuerySession<'_, S, crate::query::Staged> {
        crate::query::QuerySession::staged(
            self.installed.clone().zip(self.registry.clone()),
            &mut self.inner,
            self.origin.clone(),
            resources,
            cancellation,
        )
    }

    /// Queue `plan` without opening a provider transaction.
    ///
    /// # Errors
    ///
    /// Returns `transaction_read_only` for a write plan in a `Read`
    /// transaction, a contract refusal in a `Schema` transaction or when
    /// the plan cannot run on this backend, and `transaction_closed` after
    /// [`Self::close`].
    ///
    /// A branded plan cannot cross generated schema packages:
    ///
    /// ```compile_fail
    /// use type_bridge::schema::{Schema, sealed};
    /// use type_bridge::__legacy::plan::{Plan, StageSchema};
    /// use type_bridge::__legacy::staged::{PlanAnswer, Transaction};
    /// struct A;
    /// struct B;
    /// impl sealed::Sealed for A {}
    /// impl sealed::Sealed for B {}
    /// impl Schema for A {}
    /// impl Schema for B {}
    /// impl StageSchema<A> for A {}
    /// impl StageSchema<B> for B {}
    /// fn reject(tx: &mut Transaction<A>, plan: &Plan<PlanAnswer, B>) {
    ///     tx.stage(plan).unwrap();
    /// }
    /// ```
    pub fn stage<R: PlanResult, P: StageSchema<S>>(
        &mut self,
        plan: &Plan<R, P>,
    ) -> crate::Result<Pending<R>> {
        plan.inner().map_err(|_| {
            crate::Error::from_pending(PendingError::InvalidPlan(Box::new(
                type_bridge_contract::diagnostic::Diagnostic::new(
                    ErrorCode::PLAN_CONTEXT_MISSING,
                    "finish the recording before staging its held result",
                ),
            )))
        })?;
        plan.stage(&mut self.inner, self.origin.clone())
            .map_err(crate::Error::from_pending)
    }

    /// Queue an authored stack whose later inputs reference earlier IID answers.
    /// Source indexes are block-local; every answer resolves only after commit.
    /// # Errors
    /// Returns an invalid dependency graph or a transaction admission failure.
    pub fn stage_stack(
        &mut self,
        plans: &[crate::plan::StagedPlan<S>],
    ) -> crate::Result<Vec<Pending<PlanAnswer>>> {
        crate::plan::StagedPlan::stage_stack(plans, &mut self.inner)
            .map_err(crate::Error::from_pending)
    }

    /// Run every staged plan in order as one provider transaction and
    /// resolve their answers. An empty queue commits nothing.
    ///
    /// # Errors
    ///
    /// Returns the failing plan's index and its typed failure; nothing was
    /// stored unless the failure says the outcome is unknown, as with a
    /// lost proxy reply; then the caller reads the database to find out.
    /// [`Error::commit_failure`](crate::Error::commit_failure) says how a
    /// failed commit ended.
    pub async fn commit(&mut self) -> crate::Result<()> {
        self.inner.commit().await.map_err(crate::Error::from_commit)
    }

    /// Discard the staged plans and keep the transaction usable. Their
    /// pending answers read `transaction_rolled_back`.
    ///
    /// # Errors
    ///
    /// Returns `transaction_closed` after [`Self::close`].
    pub fn rollback(&mut self) -> crate::Result<()> {
        self.inner.rollback().map_err(crate::Error::from_pending)
    }

    /// Discard the staged plans and end the transaction.
    ///
    /// # Errors
    ///
    /// Returns `transaction_closed` when already closed.
    pub fn close(&mut self) -> crate::Result<()> {
        self.inner.close().map_err(crate::Error::from_pending)
    }
}

#[cfg(test)]
mod document_answers {
    use super::PlanAnswer;

    #[test]
    fn documents_are_part_of_the_public_answer_enum() {
        let answer = PlanAnswer::Documents(vec![serde_json::json!({
            "_iid": "0x01", "_type": "person", "attributes": {"name": ["Ada"]}
        })]);
        match answer {
            PlanAnswer::Documents(documents) => assert_eq!(documents[0]["_type"], "person"),
            other => panic!("expected documents, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod pending_diagnostic_redaction_tests {
    use super::*;
    #[test]
    fn pending_failure_uses_the_canonical_diagnostic_without_server_text() {
        let error = PendingError::Failed {
            diagnostic: Box::new(
                type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic::commit_failure(
                    type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome::Unknown,
                ),
            ),
            op_index: None,
            message: "signed-server-secret".into(),
            failure: Some(Box::new(
                type_bridge_contract::failure::Failure::Indeterminate { code: None },
            )),
            context: Default::default(),
        };
        assert!(!error.to_string().contains("signed-server-secret"));
        let surfaced = crate::Error::from(error);
        assert!(!surfaced.to_string().contains("signed-server-secret"));
        assert!(!format!("{surfaced:?}").contains("signed-server-secret"));
    }
}
