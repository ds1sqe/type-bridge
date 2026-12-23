//! Generated-projection and query runtime for the Node binding.
//!
//! The addon exposes connection, transaction, verified projection, and staged
//! plan handles. Arbitrary descriptor registration, handwritten dynamic managers,
//! parser/generator entry points, and descriptor-marshalling functions are not
//! part of this boundary.

#![allow(missing_docs)]

#[cfg(feature = "contract-test-adapter")]
mod contract_test_adapter;
mod debug;
pub use debug::{flush_debug, set_debug_listener};
mod iid;
pub use iid::validate_iid;
pub mod limits;
mod match_runtime;
mod migration_catalog_runtime;
mod perf_stages;
#[cfg(feature = "perf-stages")]
pub use perf_stages::perf_stages;
#[cfg(test)]
#[path = "../../../../tests/support/borrowed_cancellation.rs"]
mod borrowed_cancellation;
mod plan_builder_runtime;
mod plan_model_remote_runtime;
pub mod plan_runtime;
mod proxy_connection_runtime;
#[cfg(test)]
#[path = "../../rust/tests/support/purchase_plan.rs"]
mod purchase_plan;
mod query_plan_codec;
mod raw_runtime;
mod runtime_projection;
#[cfg(test)]
#[path = "../../../../tests/support/sdk_profile_matrix.rs"]
#[allow(dead_code)]
mod sdk_profile_matrix;
mod staged_transaction_runtime;
mod step_runtime;

#[cfg(feature = "contract-test-adapter")]
pub use contract_test_adapter::{
    ProjectionRecordingFixture, new_projection_recording_authority, round_trip_contract_foundation,
};

pub use match_runtime::{
    NodeMatchBindingHandle, NodeMatchFieldHandle, NodeMatchFunctionArgumentHandle,
    NodeMatchFunctionCallHandle, NodeMatchFunctionHandle, NodeMatchFunctionValueHandle,
    NodeMatchOrderHandle, NodeMatchPredicateHandle, NodeMatchQueryHandle, NodeMatchRoleHandle,
    NodeMatchSelectionHandle, NodeMatchSessionHandle, NodeMatchShapeHandle, NodeQueryCancellation,
    NodeQueryExecutionResources, NodeQueryLimits, NodeValidatedMatchResultHandle,
    NodeValidatedThingHandle, canonical_enum_spelling,
};
pub use migration_catalog_runtime::{
    NodeMigrationApprovalBuilder, NodeMigrationApprovalSet, NodeMigrationBackfillObservation,
    NodeMigrationCancellation, NodeMigrationCatalog, NodeMigrationExecutionReport,
    NodeMigrationExecutionResources, NodeMigrationHistoryEntry, NodeMigrationIdentity,
    NodeMigrationPlan, NodeMigrationPreview, NodeMigrationPreviewEntry,
    NodeMigrationVerificationFinding, NodeMigrationVerificationReport, open_migration_catalog,
};
pub use plan_builder_runtime::{NodePlan, NodePlanBuilder, NodePlanOperand};
pub use plan_model_remote_runtime::{
    NodeMatchExplainTarget, NodePendingRemoteModelQuery, NodeRemoteModelQueryContext,
    match_explain_borrowed, match_explain_owned, match_explain_proxy, match_explain_remote,
    match_explain_staged, plan_explain_model_count, plan_explain_model_exists,
    plan_explain_model_page, plan_explain_model_reduce, plan_explain_model_reduce_by_field,
    plan_explain_model_reduce_by_fields, plan_explain_model_rows, plan_prepare_remote_model_count,
    plan_prepare_remote_model_exists, plan_prepare_remote_model_page,
    plan_prepare_remote_model_reduce, plan_prepare_remote_model_reduce_by_field,
    plan_prepare_remote_model_reduce_by_fields, plan_prepare_remote_model_rows,
    plan_remote_model_context_with_resources,
};
pub use proxy_connection_runtime::NodeProxyConnection;
pub use query_plan_codec::{_query_plan_round_trip, QueryPlanEncoding};
pub use runtime_projection::{
    NodeProjectedModelManager, NodeRuntimeProjection, install_plan_runtime_projection,
    projected_batch_deleted,
};
pub use step_runtime::{
    NodeStagedStep, NodeStep, NodeStepCondition, NodeStepCreated, NodeStepProgram, NodeStepThing,
    NodeStepValue, step_cross, step_insert, step_insert_many, step_plan, step_put, step_put_many,
    step_select,
};

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use napi::bindgen_prelude::*;
use napi_derive::napi;
use serde_json::{Map, Value};
use type_bridge_contract::value::ValueTypeTag;
use type_bridge_core_lib::version as core_version;
#[cfg(test)]
use type_bridge_orm::_descriptor::{EntityDescriptor, RelationDescriptor};
#[cfg(test)]
use type_bridge_orm::_registry::DescriptorRegistry;
#[cfg(test)]
use type_bridge_orm::session::backend::QueryResult;
use type_bridge_orm::{
    AttributeValue, OrmError, ProviderRuntimeOwner, TransactionContext, TxType, ValueType,
};

fn node_administration_control(
    timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
    cancellation: Option<&NodeMigrationCancellation>,
) -> Result<type_bridge_schema_migration::MigrationExecutionControl> {
    let milliseconds = timeout_milliseconds
        .as_ref()
        .map(|value| match_runtime::bigint_u64(value, "timeoutMilliseconds"))
        .transpose()?;

    let deadline = milliseconds
        .filter(|value| *value != 0)
        .map(|value| {
            Instant::now()
                .checked_add(Duration::from_millis(value))
                .ok_or_else(|| {
                    Error::new(
                        Status::InvalidArg,
                        "timeout exceeds the monotonic clock range",
                    )
                })
        })
        .transpose()?;
    Ok(
        type_bridge_schema_migration::MigrationExecutionControl::new(
            cancellation
                .map(NodeMigrationCancellation::inner)
                .unwrap_or_default(),
            deadline,
            Default::default(),
        ),
    )
}

/// Private registry fixture used by native match-runtime unit tests only.
///
/// Generated JavaScript obtains a registry exclusively through an installed
/// `NodeRuntimeProjection`; this type carries no N-API export.
#[cfg(test)]
pub(crate) struct NodeDescriptorRegistry {
    inner: Arc<DescriptorRegistry>,
}

#[cfg(test)]
impl NodeDescriptorRegistry {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(DescriptorRegistry::new()),
        }
    }

    pub(crate) fn register_entity_json(&self, descriptor_json: String) -> Result<String> {
        let descriptor: EntityDescriptor =
            serde_json::from_str(&descriptor_json).map_err(invalid_json_error("entity"))?;
        let registered = self
            .inner
            .register_entity(descriptor)
            .map_err(napi_orm_error)?;
        serde_json::to_string(registered.as_ref()).map_err(json_serialize_error)
    }

    pub(crate) fn register_relation_json(&self, descriptor_json: String) -> Result<String> {
        let descriptor: RelationDescriptor =
            serde_json::from_str(&descriptor_json).map_err(invalid_json_error("relation"))?;
        let registered = self
            .inner
            .register_relation(descriptor)
            .map_err(napi_orm_error)?;
        serde_json::to_string(registered.as_ref()).map_err(json_serialize_error)
    }

    pub(crate) fn shared_registry(&self) -> Arc<DescriptorRegistry> {
        Arc::clone(&self.inner)
    }
}

/// JavaScript-facing Rust database handle backed by the shared ORM runtime.
#[napi]
pub struct NodeDatabase {
    db: Arc<type_bridge_orm::Database>,
    runtime: Arc<ProviderRuntimeOwner>,
    managed_scope_id: Option<type_bridge_contract::managed_scope::ManagedScopeId>,
}

impl NodeDatabase {
    pub(crate) fn from_handles(
        db: Arc<type_bridge_orm::Database>,
        runtime: Arc<ProviderRuntimeOwner>,
        managed_scope_id: Option<type_bridge_contract::managed_scope::ManagedScopeId>,
    ) -> Self {
        Self {
            db,
            runtime,
            managed_scope_id,
        }
    }

    pub(crate) fn handles(&self) -> (Arc<type_bridge_orm::Database>, Arc<ProviderRuntimeOwner>) {
        (Arc::clone(&self.db), Arc::clone(&self.runtime))
    }

    fn pair_administrator(
        &self,
    ) -> Result<type_bridge_schema_migration_typedb::ManagedDatabasePairAdministrator> {
        let scope = self.managed_scope_id.clone().ok_or_else(|| {
            Error::new(
                Status::InvalidArg,
                "managed database administration requires verified generated schema authority",
            )
        })?;
        type_bridge_schema_migration_typedb::ManagedDatabasePairAdministrator::from_managed_database(
            Arc::clone(&self.db),
            scope,
        )
        .map_err(napi_administration_error)
    }
}

#[napi]
pub struct NodeManagedDatabaseDeletionPlan {
    inner: Option<type_bridge_schema_migration_typedb::ManagedDatabasePairDeletionPlan>,
    runtime: Arc<ProviderRuntimeOwner>,
}

#[napi]
impl NodeManagedDatabaseDeletionPlan {
    #[napi(js_name = "inspectedState")]
    pub fn inspected_state(&self) -> Result<String> {
        self.inner
            .as_ref()
            .map(|plan| node_pair_state(plan.inspected_state()).to_owned())
            .ok_or_else(|| {
                plan_runtime::coded_error(
                    type_bridge_contract::error_code::ErrorCode::DATABASE_DELETION_PLAN_CLOSED,
                    "database deletion plan is closed",
                )
            })
    }

    #[napi(js_name = "execute")]
    pub fn execute(&mut self) -> Result<String> {
        let plan = self.inner.take().ok_or_else(|| {
            plan_runtime::coded_error(
                type_bridge_contract::error_code::ErrorCode::DATABASE_DELETION_PLAN_CLOSED,
                "database deletion plan is closed",
            )
        })?;
        self.runtime
            .block_on(plan.execute())
            .map(node_delete_outcome)
            .map(str::to_owned)
            .map_err(napi_administration_error)
    }

    #[napi(js_name = "executeControlled")]
    pub fn execute_controlled(
        &mut self,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        cancellation: Option<&NodeMigrationCancellation>,
    ) -> Result<String> {
        let control = node_administration_control(timeout_milliseconds, cancellation)?;
        let plan = self.inner.take().ok_or_else(|| {
            plan_runtime::coded_error(
                type_bridge_contract::error_code::ErrorCode::DATABASE_DELETION_PLAN_CLOSED,
                "database deletion plan is closed",
            )
        })?;
        self.runtime
            .block_on(plan.execute_controlled(&control))
            .map(node_delete_outcome)
            .map(str::to_owned)
            .map_err(napi_administration_error)
    }

    #[napi(js_name = "close")]
    pub fn close(&mut self) {
        self.inner = None;
    }
}

fn node_pair_state(
    state: type_bridge_schema_migration_typedb::ManagedDatabasePairState,
) -> &'static str {
    match state {
        type_bridge_schema_migration_typedb::ManagedDatabasePairState::Absent => "absent",
        type_bridge_schema_migration_typedb::ManagedDatabasePairState::ImportPending => {
            "import_pending"
        }
        type_bridge_schema_migration_typedb::ManagedDatabasePairState::StandaloneManaged => {
            "standalone_managed"
        }
        type_bridge_schema_migration_typedb::ManagedDatabasePairState::OwnedPair => "owned_pair",
        type_bridge_schema_migration_typedb::ManagedDatabasePairState::OwnedJournalOrphan => {
            "owned_journal_orphan"
        }
    }
}

fn node_delete_outcome(
    outcome: type_bridge_schema_migration_typedb::ManagedDatabasePairDeleteOutcome,
) -> &'static str {
    match outcome {
        type_bridge_schema_migration_typedb::ManagedDatabasePairDeleteOutcome::AlreadyAbsent => {
            "already_absent"
        }
        type_bridge_schema_migration_typedb::ManagedDatabasePairDeleteOutcome::DeletedStandaloneManaged => "deleted_standalone_managed",
        type_bridge_schema_migration_typedb::ManagedDatabasePairDeleteOutcome::DeletedOwnedPair => {
            "deleted_owned_pair"
        }
        type_bridge_schema_migration_typedb::ManagedDatabasePairDeleteOutcome::DeletedOwnedJournalOrphan => "deleted_owned_journal_orphan",
    }
}

fn napi_administration_error(error: type_bridge_contract::diagnostic::Diagnostic) -> Error {
    crate::plan_runtime::napi_error(&error)
}

#[napi]
impl NodeDatabase {
    #[napi(js_name = "isConnected")]
    pub fn is_connected(&self) -> bool {
        self.db.is_connected()
    }

    #[napi(js_name = "close")]
    pub fn close(&self) -> Result<()> {
        self.db.close().map_err(napi_orm_error)
    }

    #[napi(js_name = "databaseName")]
    pub fn database_name(&self) -> String {
        self.db.database_name().to_string()
    }

    #[napi(js_name = "databaseExists")]
    pub fn database_exists(&self) -> Result<bool> {
        self.runtime
            .block_on(self.db.database_exists())
            .map_err(napi_orm_error)
    }

    #[napi(js_name = "databaseExistsControlled")]
    pub fn database_exists_controlled(
        &self,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        cancellation: Option<&NodeMigrationCancellation>,
    ) -> Result<bool> {
        let control = node_administration_control(timeout_milliseconds, cancellation)?;
        if self.managed_scope_id.is_some() {
            return self
                .runtime
                .block_on(
                    self.pair_administrator()?
                        .database_exists_controlled(&control),
                )
                .map_err(napi_administration_error);
        }
        control.check().map_err(napi_administration_error)?;
        self.database_exists()
    }

    #[napi(js_name = "createDatabase")]
    pub fn create_database(&self) -> Result<()> {
        self.create_database_outcome().map(|_| ())
    }

    #[napi(js_name = "createDatabaseControlled")]
    pub fn create_database_controlled(
        &self,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        cancellation: Option<&NodeMigrationCancellation>,
    ) -> Result<()> {
        self.create_database_outcome_controlled(timeout_milliseconds, cancellation)
            .map(|_| ())
    }

    #[napi(js_name = "createDatabaseOutcome")]
    pub fn create_database_outcome(&self) -> Result<String> {
        if self.managed_scope_id.is_some() {
            return self
                .runtime
                .block_on(self.pair_administrator()?.create_database_outcome())
                .map(|outcome| match outcome {
                    type_bridge_schema_migration_typedb::ManagedDatabasePairCreateOutcome::Created => "created".to_owned(),
                    type_bridge_schema_migration_typedb::ManagedDatabasePairCreateOutcome::AlreadyExists => "already_exists".to_owned(),
                })
                .map_err(napi_administration_error);
        }
        self.runtime
            .block_on(self.db.create_database_outcome())
            .map(|outcome| match outcome {
                type_bridge_orm::session::DatabaseCreateOutcome::Created => "created".to_owned(),
                type_bridge_orm::session::DatabaseCreateOutcome::AlreadyExists => {
                    "already_exists".to_owned()
                }
            })
            .map_err(napi_orm_error)
    }

    #[napi(js_name = "createDatabaseOutcomeControlled")]
    pub fn create_database_outcome_controlled(
        &self,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        cancellation: Option<&NodeMigrationCancellation>,
    ) -> Result<String> {
        let control = node_administration_control(timeout_milliseconds, cancellation)?;
        if self.managed_scope_id.is_some() {
            return self.runtime.block_on(self.pair_administrator()?.create_database_outcome_controlled(&control)).map(|outcome| match outcome {
                type_bridge_schema_migration_typedb::ManagedDatabasePairCreateOutcome::Created => "created".to_owned(),
                type_bridge_schema_migration_typedb::ManagedDatabasePairCreateOutcome::AlreadyExists => "already_exists".to_owned(),
            }).map_err(napi_administration_error);
        }
        control.check().map_err(napi_administration_error)?;
        self.create_database_outcome()
    }

    #[napi(js_name = "deleteDatabase")]
    pub fn delete_database(&self) -> Result<()> {
        self.delete_database_outcome().map(|_| ())
    }

    #[napi(js_name = "deleteDatabaseOutcome")]
    pub fn delete_database_outcome(&self) -> Result<String> {
        if self.managed_scope_id.is_some() {
            return self.runtime.block_on(async {
                self.pair_administrator()?.plan_delete().await
                    .map_err(napi_administration_error)?.execute().await
                    .map(|outcome| match outcome {
                        type_bridge_schema_migration_typedb::ManagedDatabasePairDeleteOutcome::AlreadyAbsent => "already_absent".to_owned(),
                        _ => "deleted".to_owned(),
                    }).map_err(napi_administration_error)
            });
        }
        self.runtime
            .block_on(self.db.delete_database_outcome())
            .map(|outcome| match outcome {
                type_bridge_orm::session::DatabaseDeleteOutcome::Deleted => "deleted".to_owned(),
                type_bridge_orm::session::DatabaseDeleteOutcome::AlreadyAbsent => {
                    "already_absent".to_owned()
                }
            })
            .map_err(napi_orm_error)
    }

    #[napi(js_name = "resetDatabase")]
    pub fn reset_database(&self) -> Result<()> {
        if self.managed_scope_id.is_some() {
            return Err(Error::new(
                Status::InvalidArg,
                "managed database reset is not a recovery-safe pair operation",
            ));
        }
        self.runtime
            .block_on(async {
                if self.db.database_exists().await? {
                    self.db.delete_database().await?;
                }
                self.db.create_database().await
            })
            .map_err(napi_orm_error)
    }

    #[napi(js_name = "inspectDatabasePair")]
    pub fn inspect_database_pair(&self) -> Result<String> {
        self.runtime
            .block_on(self.pair_administrator()?.inspect())
            .map(node_pair_state)
            .map(str::to_owned)
            .map_err(napi_administration_error)
    }

    #[napi(js_name = "inspectDatabasePairControlled")]
    pub fn inspect_database_pair_controlled(
        &self,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        cancellation: Option<&NodeMigrationCancellation>,
    ) -> Result<String> {
        let control = node_administration_control(timeout_milliseconds, cancellation)?;
        self.runtime
            .block_on(self.pair_administrator()?.inspect_controlled(&control))
            .map(node_pair_state)
            .map(str::to_owned)
            .map_err(napi_administration_error)
    }

    #[napi(js_name = "planDatabaseDelete")]
    pub fn plan_database_delete(&self) -> Result<NodeManagedDatabaseDeletionPlan> {
        let inner = self
            .runtime
            .block_on(self.pair_administrator()?.plan_delete())
            .map_err(napi_administration_error)?;
        Ok(NodeManagedDatabaseDeletionPlan {
            inner: Some(inner),
            runtime: Arc::clone(&self.runtime),
        })
    }

    #[napi(js_name = "planDatabaseDeleteControlled")]
    pub fn plan_database_delete_controlled(
        &self,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        cancellation: Option<&NodeMigrationCancellation>,
    ) -> Result<NodeManagedDatabaseDeletionPlan> {
        let control = node_administration_control(timeout_milliseconds, cancellation)?;
        let inner = self
            .runtime
            .block_on(self.pair_administrator()?.plan_delete_controlled(&control))
            .map_err(napi_administration_error)?;
        Ok(NodeManagedDatabaseDeletionPlan {
            inner: Some(inner),
            runtime: Arc::clone(&self.runtime),
        })
    }

    #[napi(js_name = "transaction")]
    pub fn transaction(
        &self,
        transaction_type: Option<String>,
    ) -> Result<NodeRustTransactionContext> {
        let tx_type =
            match_runtime::parse_enum::<TxType>(transaction_type.as_deref().unwrap_or("read"))?;
        let context = self
            .runtime
            .block_on(self.db.transaction_context(tx_type))
            .map_err(napi_orm_error)?;
        Ok(NodeRustTransactionContext {
            context,
            runtime: Arc::clone(&self.runtime),
            successor_batch_invoked: Arc::new(AtomicBool::new(false)),
        })
    }
}

#[napi]
impl NodeDatabase {
    /// The query limits this connection was given, which bound its step
    /// statements; null leaves them the released defaults.
    #[napi(getter)]
    pub fn given_query_limits(&self) -> Option<NodeQueryLimits> {
        self.db
            .given_query_limits()
            .map(NodeQueryLimits::from_inner)
    }

    /// Create a deferred staged transaction; nothing opens until commit.
    /// An omitted kind is inferred from the staged writes. Timeout defaults to
    /// 60000 ms; zero disables it and negatives reject. Phase collection defaults off.
    #[napi(js_name = "stagedTransaction")]
    pub fn staged_transaction(
        &self,
        kind: Option<String>,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        collect_phase_timestamps: Option<bool>,
        cancellation: Option<&match_runtime::NodeQueryCancellation>,
    ) -> Result<staged_transaction_runtime::NodeStagedTransaction> {
        let mut options = staged_transaction_runtime::staged_options(
            kind.as_deref(),
            timeout_milliseconds,
            collect_phase_timestamps,
        )?;
        let cancellation = cancellation.map(match_runtime::NodeQueryCancellation::inner);
        // A connection ceiling, or a derived handle's tighter limits, bound
        // every staged answer, value plans included; a cancellable handle's
        // token interrupts them.
        if self.db.answer_limits().is_some() || cancellation.is_some() {
            options = options.with_answer_limits(staged_transaction_runtime::staged_answer_limits(
                self.db.answer_limits().unwrap_or_default(),
                cancellation.clone().unwrap_or_default(),
            ));
        }
        Ok(staged_transaction_runtime::NodeStagedTransaction::new(
            self.db.transaction(options),
            Arc::clone(&self.runtime),
        )
        .with_origin(type_bridge_orm::ProjectedQueryOrigin::for_database(
            &self.db,
        ))
        .with_limits(self.db.answer_limits().unwrap_or_default())
        .with_cancellation(cancellation))
    }

    /// A handle over the same connection whose plans run under `limits`.
    /// Limits only tighten: a limit looser than this handle's own (the
    /// connection's policy, or the defaults) is clamped to it.
    #[napi(js_name = "withAnswerLimits")]
    pub fn with_answer_limits(
        &self,
        limits: &match_runtime::NodeQueryExecutionResources,
    ) -> NodeDatabase {
        NodeDatabase {
            db: Arc::new(self.db.with_answer_limits(limits.inner())),
            runtime: Arc::clone(&self.runtime),
            managed_scope_id: self.managed_scope_id.clone(),
        }
    }
}

/// JavaScript-facing Rust transaction context.
#[napi]
pub struct NodeRustTransactionContext {
    context: TransactionContext,
    runtime: Arc<ProviderRuntimeOwner>,
    successor_batch_invoked: Arc<AtomicBool>,
}

impl NodeRustTransactionContext {
    pub(crate) fn from_borrowed(
        context: TransactionContext,
        runtime: Arc<ProviderRuntimeOwner>,
    ) -> Self {
        Self {
            context,
            runtime,
            successor_batch_invoked: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn handles(&self) -> (TransactionContext, Arc<ProviderRuntimeOwner>) {
        (self.context.clone(), Arc::clone(&self.runtime))
    }

    pub(crate) fn successor_batch_marker(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.successor_batch_invoked)
    }
}

fn connection_credentials(
    username: Option<String>,
    password: Option<String>,
) -> Result<(String, String)> {
    match (username, password) {
        (None, None) => Ok(("admin".into(), "password".into())),
        (Some(username), Some(password)) if !username.is_empty() && !password.is_empty() => {
            Ok((username, password))
        }
        _ => {
            use type_bridge_contract::error_code::ErrorCode;
            use type_bridge_contract::sdk_diagnostic::{
                SdkDiagnosticMessage, SdkExecutionDiagnostic,
            };
            Err(match_runtime::napi_sdk_diagnostic(
                SdkExecutionDiagnostic::new(
                    ErrorCode::CONNECTION_CREDENTIALS_INVALID,
                    SdkDiagnosticMessage::new(
                        "username and password must both be nonempty when supplied",
                    )
                    .expect("static credential message"),
                ),
            ))
        }
    }
}

#[napi]
impl NodeRustTransactionContext {
    /// The query limits this connection was given, which bound its step
    /// statements; null leaves them the released defaults.
    #[napi(getter)]
    pub fn given_query_limits(&self) -> Option<NodeQueryLimits> {
        self.context
            .given_query_limits()
            .map(NodeQueryLimits::from_inner)
    }

    #[napi(js_name = "executeQuery", ts_return_type = "Promise<unknown>")]
    pub fn execute_query(
        &self,
        env: Env,
        query: String,
    ) -> napi::Result<napi::bindgen_prelude::Object<'static>> {
        let tx = self.context.clone();
        crate::proxy_connection_runtime::settle(&env, &self.runtime, async move {
            use type_bridge_orm::session::raw::ContextQueryError;
            let bytes = tx
                .execute_query_classified(&query)
                .await
                .map_err(|error| match error {
                    ContextQueryError::Raw(error) => crate::raw_runtime::raw_error(error),
                    ContextQueryError::Refused(cause) => match_runtime::napi_sdk_diagnostic(*cause),
                })?;
            serde_json::from_slice(&bytes)
                .map(crate::raw_runtime::RawJson)
                .map_err(|_| {
                    crate::plan_runtime::table_error(
                        type_bridge_contract::error_code::ErrorCode::RAW_ANSWER_ENCODING,
                    )
                })
        })
    }

    #[napi(js_name = "commit")]
    pub fn commit(&self) -> Result<()> {
        if self.successor_batch_invoked.load(Ordering::Acquire) {
            self.runtime
                .block_on(self.context.commit_sdk())
                .map_err(match_runtime::napi_sdk_diagnostic)
        } else {
            self.runtime
                .block_on(self.context.commit())
                .map_err(napi_orm_error)
        }
    }

    /// Roll back writes and retain this context for more work.
    #[napi(js_name = "rollback")]
    pub fn rollback(&self) -> Result<()> {
        self.runtime
            .block_on(self.context.rollback())
            .map_err(napi_orm_error)
    }

    #[napi(js_name = "close")]
    pub fn close(&self) -> Result<()> {
        self.runtime
            .block_on(self.context.close())
            .map_err(napi_orm_error)
    }

    #[napi(js_name = "transactionType")]
    pub fn transaction_type(&self) -> String {
        self.context.tx_type().spelling().to_string()
    }
}

/// Ensure a TypeDB database exists, creating it if absent.
#[napi(js_name = "ensureRustDatabase")]
#[allow(
    clippy::too_many_arguments,
    reason = "the stable N-API connection function has explicit transport fields"
)]
pub fn ensure_rust_database(
    address: String,
    database: String,
    username: Option<String>,
    password: Option<String>,
    http_port: Option<u32>,
    server_version: Option<String>,
    tls_enabled: Option<bool>,
    tls_root_ca: Option<String>,
) -> Result<()> {
    let (username, password) = connection_credentials(username, password)?;
    let options = napi_secure_connect_options(http_port, server_version, tls_enabled, tls_root_ca)?;
    let prepared = options
        .prepare_transport()
        .map_err(napi_secure_connect_error)?;
    let runtime = ProviderRuntimeOwner::new().map(Arc::new).map_err(|error| {
        plan_runtime::coded_error(
            type_bridge_contract::error_code::ErrorCode::INTERNAL_FAILURE,
            format!("Failed to create Tokio runtime: {error}"),
        )
    })?;
    runtime
        .block_on(type_bridge_orm::ensure_database_exists_prepared_secure(
            &address, &database, &username, &password, prepared,
        ))
        .map_err(napi_secure_connect_error)
}

/// Connect to TypeDB through the shared Rust session layer.
#[napi(js_name = "connectRustDatabase")]
#[allow(
    clippy::too_many_arguments,
    reason = "the stable N-API connection function has explicit transport fields"
)]
pub fn connect_rust_database(
    address: String,
    database: String,
    username: Option<String>,
    password: Option<String>,
    http_port: Option<u32>,
    server_version: Option<String>,
    tls_enabled: Option<bool>,
    tls_root_ca: Option<String>,
    query_limits: Option<&match_runtime::NodeQueryLimits>,
) -> Result<NodeDatabase> {
    let (username, password) = connection_credentials(username, password)?;
    let query_limits = query_limits
        .map(|limits| limits.inner().validate_plan())
        .transpose()
        .map_err(|error| {
            plan_runtime::coded_error(
                type_bridge_contract::error_code::ErrorCode::QUERY_LIMITS_INVALID,
                error.to_string(),
            )
        })?;
    let options = napi_secure_connect_options(http_port, server_version, tls_enabled, tls_root_ca)?;
    let prepared = options
        .prepare_transport()
        .map_err(napi_secure_connect_error)?;
    let runtime = ProviderRuntimeOwner::new().map(Arc::new).map_err(|error| {
        plan_runtime::coded_error(
            type_bridge_contract::error_code::ErrorCode::INTERNAL_FAILURE,
            format!("Failed to create Tokio runtime: {error}"),
        )
    })?;
    let db = runtime
        .block_on(
            type_bridge_orm::Database::connect_prepared_secure_with_options(
                &address, &database, &username, &password, prepared,
            ),
        )
        .map_err(napi_secure_connect_error)?;

    let db = match query_limits {
        Some(limits) => db.with_query_limits(limits).map_err(|error| {
            plan_runtime::coded_error(
                type_bridge_contract::error_code::ErrorCode::QUERY_LIMITS_INVALID,
                error.to_string(),
            )
        })?,
        None => db,
    };

    Ok(NodeDatabase {
        db: Arc::new(db),
        runtime,
        managed_scope_id: None,
    })
}

pub(crate) fn attribute_value_from_js(
    value: &Value,
    expected_type: Option<ValueType>,
) -> Result<AttributeValue> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::from_reason("Attribute value must be an object"))?;
    // Generated code sends the projected wire's scalar-domain spelling.
    let value_type = ValueType::from(match_runtime::parse_enum::<ValueTypeTag>(
        &required_string(object, "value_type")?,
    )?);
    if let Some(expected_type) = expected_type
        && value_type != expected_type
    {
        return Err(Error::from_reason(format!(
            "Expected {} attribute value, got {}",
            expected_type.as_str(),
            value_type.as_str()
        )));
    }
    let raw = object
        .get("value")
        .ok_or_else(|| Error::from_reason("Attribute value missing value"))?;

    match value_type {
        ValueType::String => Ok(AttributeValue::String(required_value_string(
            raw, "string",
        )?)),
        ValueType::Long => Ok(AttributeValue::Long(long_from_js(raw)?)),
        ValueType::Double => raw
            .as_f64()
            .map(AttributeValue::Double)
            .ok_or_else(|| Error::from_reason("double value must be a number")),
        ValueType::Boolean => raw
            .as_bool()
            .map(AttributeValue::Boolean)
            .ok_or_else(|| Error::from_reason("boolean value must be a boolean")),
        ValueType::Date => Ok(AttributeValue::Date(required_value_string(raw, "date")?)),
        ValueType::DateTime => Ok(AttributeValue::DateTime(required_value_string(
            raw, "datetime",
        )?)),
        ValueType::DateTimeTz => Ok(AttributeValue::DateTimeTZ(required_value_string(
            raw,
            "datetime-tz",
        )?)),
        ValueType::Decimal => Ok(AttributeValue::Decimal(required_value_string(
            raw, "decimal",
        )?)),
        ValueType::Duration => Ok(AttributeValue::Duration(required_value_string(
            raw, "duration",
        )?)),
        ValueType::Vector { .. } => vector_from_json(raw)
            .map(AttributeValue::Vector)
            .ok_or_else(|| Error::from_reason("vector value must be an array of numbers")),
    }
}

/// A JSON array of numbers as float32 elements, each rounded to its nearest
/// float32 as TypeDB rounds it.
pub(crate) fn vector_from_json(raw: &Value) -> Option<Vec<f32>> {
    raw.as_array()?
        .iter()
        .map(|element| element.as_f64().map(|element| element as f32))
        .collect()
}

/// A vector as a JSON array, each element the double its float32 widens
/// to, as TypeDB prints it.
pub(crate) fn vector_json(elements: &[f32]) -> Value {
    Value::Array(
        elements
            .iter()
            .map(|element| serde_json::json!(f64::from(*element)))
            .collect(),
    )
}

pub(crate) fn attribute_value_to_json(value: &AttributeValue) -> Value {
    match value {
        AttributeValue::String(value) => serde_json::json!({ "String": value }),
        AttributeValue::Long(value) => serde_json::json!({ "Long": value.to_string() }),
        AttributeValue::Double(value) => serde_json::json!({ "Double": value }),
        AttributeValue::Boolean(value) => serde_json::json!({ "Boolean": value }),
        AttributeValue::Date(value) => serde_json::json!({ "Date": value }),
        AttributeValue::DateTime(value) => serde_json::json!({ "DateTime": value }),
        AttributeValue::DateTimeTZ(value) => serde_json::json!({ "DateTimeTZ": value }),
        AttributeValue::Decimal(value) => serde_json::json!({ "Decimal": value }),
        AttributeValue::Duration(value) => serde_json::json!({ "Duration": value }),
        AttributeValue::Vector(value) => serde_json::json!({ "Vector": vector_json(value) }),
    }
}

fn long_from_js(value: &Value) -> Result<i64> {
    let value = value.as_str().ok_or_else(|| {
        Error::from_reason("long value must be a string produced from TypeScript bigint")
    })?;
    value
        .parse::<i64>()
        .map_err(|error| Error::from_reason(format!("Invalid i64 long value '{value}': {error}")))
}

fn required_value_string(value: &Value, value_type: &str) -> Result<String> {
    value
        .as_str()
        .map(ToString::to_string)
        .ok_or_else(|| Error::from_reason(format!("{value_type} value must be a string")))
}

fn required_string(object: &Map<String, Value>, key: &str) -> Result<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| Error::from_reason(format!("Missing or invalid string field '{key}'")))
}

#[cfg(test)]
fn invalid_json_error(kind: &'static str) -> impl Fn(serde_json::Error) -> napi::Error {
    move |error| Error::from_reason(format!("Invalid {kind} descriptor JSON: {error}"))
}

#[cfg(test)]
fn json_serialize_error(error: serde_json::Error) -> napi::Error {
    Error::from_reason(format!("Failed to serialize Node runtime JSON: {error}"))
}

fn napi_secure_connect_options(
    http_port: Option<u32>,
    server_version: Option<String>,
    tls_enabled: Option<bool>,
    tls_root_ca: Option<String>,
) -> Result<type_bridge_orm::SecureConnectOptions> {
    let tls_mode = match (tls_enabled, tls_root_ca) {
        (None | Some(false), None) => type_bridge_orm::TlsMode::Disabled,
        (Some(true), None) => type_bridge_orm::TlsMode::NativeRoots,
        (Some(true), Some(path)) if path.is_empty() => {
            return Err(Error::new(
                Status::InvalidArg,
                "tlsRootCa must not be empty".to_string(),
            ));
        }
        (Some(true), Some(path)) => type_bridge_orm::TlsMode::CustomRootCa(PathBuf::from(path)),
        (Some(false), Some(_)) => {
            return Err(Error::new(
                Status::InvalidArg,
                "tlsRootCa contradicts explicit tlsEnabled=false".to_string(),
            ));
        }
        (None, Some(_)) => {
            return Err(Error::new(
                Status::InvalidArg,
                "tlsRootCa requires explicit tlsEnabled=true".to_string(),
            ));
        }
    };
    let mut options = {
        let mut options = type_bridge_orm::SecureConnectOptions::default();
        options.tls_mode = tls_mode;
        options
    };
    if let Some(port) = http_port {
        options.http_port = u16::try_from(port).map_err(|_| {
            Error::new(
                Status::InvalidArg,
                format!("httpPort {port} is out of the valid port range (0–65535)"),
            )
        })?;
    }
    if let Some(version) = server_version {
        options.server_version =
            Some(version.parse::<core_version::Version>().map_err(|error| {
                Error::new(
                    Status::InvalidArg,
                    format!("serverVersion must be a TypeDB semantic version: {error}"),
                )
            })?);
    }
    Ok(options)
}

fn napi_secure_connect_error(error: type_bridge_orm::SecureConnectError) -> napi::Error {
    match_runtime::napi_sdk_diagnostic(type_bridge_orm::lower_secure_connect_error(error))
}

pub(crate) fn napi_orm_error(error: OrmError) -> napi::Error {
    let operation = if matches!(error, OrmError::Connection(_)) {
        type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Connect
    } else {
        type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write
    };
    match_runtime::napi_sdk_diagnostic(type_bridge_orm::lower_execution_error(error, operation))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use type_bridge_orm::error::OrmError;
    use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, TransactionOps, TxType};

    use super::*;

    struct ReusableBackend(Arc<Mutex<Vec<&'static str>>>);
    impl DriverBackend for ReusableBackend {
        fn open_transaction(
            &self,
            _: &str,
            _: TxType,
        ) -> BoxFuture<'_, std::result::Result<Box<dyn TransactionOps>, OrmError>> {
            self.0.lock().unwrap().push("open");
            let transaction = ReusableProvider(Arc::clone(&self.0));
            Box::pin(async { Ok(Box::new(transaction) as Box<dyn TransactionOps>) })
        }
        fn is_open(&self) -> bool {
            true
        }
    }
    struct ReusableProvider(Arc<Mutex<Vec<&'static str>>>);
    impl TransactionOps for ReusableProvider {
        fn query(&mut self, _: &str) -> BoxFuture<'_, std::result::Result<QueryResult, OrmError>> {
            self.0.lock().unwrap().push("query");
            Box::pin(async { Ok(QueryResult::Rows(Vec::new())) })
        }
        fn commit(&mut self) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            self.0.lock().unwrap().push("commit");
            Box::pin(async { Ok(()) })
        }
        fn rollback(&mut self) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            self.0.lock().unwrap().push("rollback");
            Box::pin(async { Ok(()) })
        }
        fn close(&mut self) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            self.0.lock().unwrap().push("close");
            Box::pin(async { Ok(()) })
        }
    }
    #[test]
    fn node_transaction_queries_and_commits_after_rollback_on_the_same_provider() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let database = NodeDatabase {
            db: Arc::new(type_bridge_orm::Database::with_backend(
                Box::new(ReusableBackend(Arc::clone(&events))),
                "test",
            )),
            runtime: Arc::new(ProviderRuntimeOwner::new().unwrap()),
            managed_scope_id: None,
        };
        let transaction = database.transaction(Some("write".into())).unwrap();
        transaction
            .runtime
            .block_on(transaction.context.query("before"))
            .unwrap();
        transaction.rollback().unwrap();
        transaction
            .runtime
            .block_on(transaction.context.query("after"))
            .unwrap();
        transaction.commit().unwrap();
        assert_eq!(
            *events.lock().unwrap(),
            ["open", "query", "rollback", "query", "commit"]
        );
    }

    #[test]
    fn node_secure_connect_diagnostic_redacts_credentials_and_private_paths() {
        let error = core_version::TlsConfigurationError::CustomRootCaUnreadable {
            path: PathBuf::from("/private/password-private-secret-key.pem"),
        };
        let mapped = napi_secure_connect_error(error.into());
        let diagnostic: serde_json::Value = serde_json::from_str(&mapped.reason).unwrap();
        assert_eq!(diagnostic["code"], "tls_custom_root_ca_unreadable");
        assert!(!mapped.reason.contains("private-secret"));
        assert!(!mapped.reason.contains("/private/"));
    }

    #[test]
    fn node_connection_and_query_errors_use_redacted_sdk_diagnostics() {
        for error in [
            OrmError::Connection("private-provider-secret".into()),
            OrmError::QueryExecution("private-provider-secret".into()),
        ] {
            let mapped = napi_orm_error(error);
            let diagnostic: serde_json::Value = serde_json::from_str(&mapped.reason).unwrap();
            assert_eq!(diagnostic["code"], "provider_operation_failed");
            assert!(!mapped.reason.contains("private-provider-secret"));
        }
    }

    /// A TypeDB rejection naming a type the schema lacks reaches Node as
    /// `stale_schema`, with the provider code kept in the failure details.
    #[test]
    fn node_unknown_schema_rejections_are_stale_schema() {
        for (message, code) in [
            ("Query failed: [INF2] TypeDB query rejected", "stale_schema"),
            (
                "Query failed: [DVL15] TypeDB query rejected",
                "stale_schema",
            ),
            (
                "Query failed: [INF11] TypeDB query rejected",
                "provider_operation_failed",
            ),
        ] {
            let mapped = napi_orm_error(OrmError::QueryExecution(message.into()));
            let diagnostic: serde_json::Value = serde_json::from_str(&mapped.reason).unwrap();
            assert_eq!(diagnostic["code"], code, "{message}");
            assert!(
                mapped.reason.contains(&message[15..19]),
                "{}",
                mapped.reason
            );
        }
    }

    #[test]
    fn node_double_commit_uses_the_shared_lifecycle_diagnostic() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let database = NodeDatabase {
            db: Arc::new(type_bridge_orm::Database::with_backend(
                Box::new(ReusableBackend(Arc::clone(&events))),
                "test",
            )),
            runtime: Arc::new(ProviderRuntimeOwner::new().unwrap()),
            managed_scope_id: None,
        };
        let transaction = database.transaction(Some("write".into())).unwrap();
        transaction.commit().unwrap();
        // Refused before dispatch: no unknown-outcome diagnostic.
        let error = transaction.commit().unwrap_err();
        let diagnostic: serde_json::Value = serde_json::from_str(&error.reason).unwrap();
        assert_eq!(diagnostic["code"], "transaction_state_invalid");
        assert_eq!(diagnostic["category"], "transaction");
        assert!(!error.reason.contains("commit_outcome_unknown"));
        assert_eq!(*events.lock().unwrap(), ["open", "commit"]);
    }

    #[test]
    fn attribute_values_accept_the_2_2_datetime_tz_spelling() {
        for spelling in ["datetime_tz", "datetime-tz"] {
            let value = serde_json::json!({
                "value_type": spelling,
                "value": "2026-10-25T00:30:00Z",
            });
            assert_eq!(
                attribute_value_from_js(&value, Some(ValueType::DateTimeTz)).unwrap(),
                AttributeValue::DateTimeTZ("2026-10-25T00:30:00Z".to_owned())
            );
        }
    }

    struct AdministrationBackend {
        databases: Arc<Mutex<BTreeSet<String>>>,
    }

    impl DriverBackend for AdministrationBackend {
        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, std::result::Result<Box<dyn TransactionOps>, OrmError>> {
            Box::pin(async { Err(OrmError::Connection("unexpected transaction".into())) })
        }

        fn is_open(&self) -> bool {
            true
        }

        fn database_exists(
            &self,
            database: &str,
        ) -> BoxFuture<'_, std::result::Result<bool, OrmError>> {
            let exists = self.databases.lock().unwrap().contains(database);
            Box::pin(async move { Ok(exists) })
        }

        fn create_database(
            &self,
            database: &str,
        ) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            self.databases.lock().unwrap().insert(database.to_owned());
            Box::pin(async { Ok(()) })
        }

        fn delete_database(
            &self,
            database: &str,
        ) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            self.databases.lock().unwrap().remove(database);
            Box::pin(async { Ok(()) })
        }

        fn schema_text(
            &self,
            _database: &str,
        ) -> BoxFuture<'_, std::result::Result<String, OrmError>> {
            Box::pin(async { Ok(String::new()) })
        }
    }

    #[test]
    fn node_generated_administration_is_pair_aware_and_plan_owned() {
        let databases = Arc::new(Mutex::new(BTreeSet::new()));
        let database = NodeDatabase {
            db: Arc::new(type_bridge_orm::Database::with_backend(
                Box::new(AdministrationBackend {
                    databases: Arc::clone(&databases),
                }),
                "app",
            )),
            runtime: Arc::new(ProviderRuntimeOwner::new().unwrap()),
            managed_scope_id: Some(
                type_bridge_contract::managed_scope::ManagedScopeId::new("generated-scope")
                    .unwrap(),
            ),
        };

        assert_eq!(database.create_database_outcome().unwrap(), "created");
        let cancellation = NodeMigrationCancellation::new();
        cancellation.cancel();
        assert!(
            database
                .database_exists_controlled(None, Some(&cancellation))
                .is_err()
        );
        assert_eq!(
            database.inspect_database_pair().unwrap(),
            "standalone_managed"
        );
        assert_eq!(database.delete_database_outcome().unwrap(), "deleted");
        assert_eq!(
            database.delete_database_outcome().unwrap(),
            "already_absent"
        );
        assert_eq!(database.create_database_outcome().unwrap(), "created");
        let mut plan = database.plan_database_delete().unwrap();
        drop(database);
        assert_eq!(plan.execute().unwrap(), "deleted_standalone_managed");
        assert!(databases.lock().unwrap().is_empty());
    }

    #[test]
    fn node_tls_inputs_follow_the_canonical_truth_table() {
        assert!(matches!(
            napi_secure_connect_options(None, None, None, None)
                .unwrap()
                .tls_mode,
            type_bridge_orm::TlsMode::Disabled
        ));
        assert!(matches!(
            napi_secure_connect_options(None, None, Some(false), None)
                .unwrap()
                .tls_mode,
            type_bridge_orm::TlsMode::Disabled
        ));
        assert!(matches!(
            napi_secure_connect_options(None, None, Some(true), None)
                .unwrap()
                .tls_mode,
            type_bridge_orm::TlsMode::NativeRoots
        ));
        assert!(matches!(
            napi_secure_connect_options(None, None, Some(true), Some("ca.pem".into()))
                .unwrap()
                .tls_mode,
            type_bridge_orm::TlsMode::CustomRootCa(path)
                if path == std::path::Path::new("ca.pem")
        ));
        assert!(
            napi_secure_connect_options(None, None, Some(false), Some("ca.pem".into())).is_err()
        );
        assert!(napi_secure_connect_options(None, None, None, Some("ca.pem".into())).is_err());
        assert!(napi_secure_connect_options(None, None, Some(true), Some(String::new())).is_err());
    }
}

#[cfg(test)]
mod credential_tests {
    use super::connection_credentials;

    #[test]
    fn defaults_require_a_fully_omitted_pair() {
        assert_eq!(
            connection_credentials(None, None).unwrap(),
            ("admin".into(), "password".into())
        );
        assert_eq!(
            connection_credentials(Some("alice".into()), Some("secret".into())).unwrap(),
            ("alice".into(), "secret".into())
        );
        for (username, password) in [
            (Some("alice"), None),
            (None, Some("secret")),
            (Some("alice"), Some("")),
            (Some(""), Some("secret")),
            (Some(""), Some("")),
        ] {
            let error =
                connection_credentials(username.map(str::to_owned), password.map(str::to_owned))
                    .unwrap_err();
            assert!(error.reason.contains("username and password"));
        }
    }
}
