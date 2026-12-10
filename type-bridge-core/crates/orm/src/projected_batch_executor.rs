//! Atomic binding-neutral execution for homogeneous projected mutation batches.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;

use serde_json::Value;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{RoleId, TypeId, TypeKind, is_canonical_thing_iid};
use type_bridge_contract::projection::{ModelProjection, ProjectedModelForm, ReadRoleProjection};
use type_bridge_contract::schema::{AnnotationKindId, OwnsFactId};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticMessage, SdkDiagnosticName, SdkDiagnosticPathSegment,
    SdkExecutionDiagnostic, SdkProviderOperation,
};
use type_bridge_contract::split::SplitLimits;
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};

use crate::_dynamic::{
    DynamicAttributeMap, DynamicEntityRow, DynamicRelationRow, DynamicRolePlayer,
};
use crate::_manager::hydration::{hydrate_dynamic_entity, hydrate_dynamic_relation};
use crate::OrmError;
use crate::execution_diagnostic::lower_orm_error;
use crate::plan_builders::batch::{split_lookups, split_stage};
use crate::projected_batch::{
    PreparedProjectedBatchInvocation, ProjectedBatch, ProjectedBatchInvocationControl,
    ProjectedBatchOperation, ProjectedBatchRow,
};
use crate::projected_model::{
    ProjectedAttributeValue, ProjectedCreate, ProjectedReference, ProjectedRolePlayer,
    ProjectedThing,
};
use crate::query_execution_limits::{QueryExecutionDeadline, QueryExecutionResourceLimits};
use crate::runtime_projection::InstalledRuntimeProjection;
use crate::session::backend::{
    AnswerConsumer, AnswerControl, AnswerItem, AnswerLimits, BoundedAnswerLimits,
    BoundedAnswerReader, BoundedAnswerStats, GivenRowsSpec, GivenValue,
};
use crate::session::context::TransactionContextMutationLease;
use crate::session::database::DatabaseExecutionIdentity;
use crate::session::{Database, TransactionContext, TxType};
use crate::value::AttributeValue;

#[path = "projected_batch_key_guard.rs"]
mod key_guard;
#[path = "projected_batch_native.rs"]
mod native;

const COMPILER_CARDINALITY_MAX: u64 = u16::MAX as u64;
const MAX_PROVIDER_IID_BYTES: u64 = (2 + type_bridge_contract::id::MAX_THING_IID_HEX_DIGITS) as u64;

enum MappedExecutionFailure {
    Diagnostic(SdkExecutionDiagnostic),
    Panic(Box<dyn std::any::Any + Send + 'static>),
}

impl From<SdkExecutionDiagnostic> for MappedExecutionFailure {
    fn from(diagnostic: SdkExecutionDiagnostic) -> Self {
        Self::Diagnostic(diagnostic)
    }
}

/// Result of one homogeneous projected mutation batch.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ProjectedBatchResult {
    /// Complete post-mutation projected things in input ordinal order.
    Things(crate::BatchWriteResult<ProjectedThing>),
    /// Every requested delete was applied as an idempotent present-or-absent operation.
    Deleted,
}

/// Binding-neutral atomic executor for [`ProjectedBatch`].
pub struct ProjectedBatchExecutor<'projection> {
    installed: &'projection InstalledRuntimeProjection,
    return_deleted: bool,
    #[cfg(test)]
    fail_hydration_allocation: bool,
}

struct PreparedNativeBatch<'a> {
    invocation: PreparedProjectedBatchInvocation<'a>,
    program: Option<(BatchPlan<'a>, DatabaseExecutionIdentity)>,
}

impl<'projection> ProjectedBatchExecutor<'projection> {
    fn prepare_native_batch<'a>(
        &'a self,
        target: crate::projected_crud::ProjectedWriteTarget<'_>,
        batch: &'a ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> std::result::Result<PreparedNativeBatch<'a>, SdkExecutionDiagnostic> {
        use crate::projected_crud::ProjectedWriteTarget as Target;
        if self.return_deleted && batch.operation() != ProjectedBatchOperation::Delete {
            return Err(diagnostic_at_type(
                ErrorCode::DELETE_RETURNING_OPERATION,
                "Deletion snapshots require a delete batch",
                batch.model(),
            ));
        }
        let ceiling = match target {
            Target::Database(database) => database.answer_limits(),
            Target::Transaction(transaction) => transaction.answer_limits(),
        };
        let invocation = PreparedProjectedBatchInvocation::try_new(
            self.installed,
            batch,
            control.constrained_by(ceiling),
        )?;
        if batch.is_empty() {
            return Ok(PreparedNativeBatch {
                invocation,
                program: None,
            });
        }
        if let Target::Transaction(transaction) = target
            && transaction.tx_type() != TxType::Write
        {
            return Err(diagnostic_at_type(
                ErrorCode::TRANSACTION_TYPE_MISMATCH,
                "Projected batch execution requires a borrowed write transaction",
                batch.model(),
            ));
        }
        invocation.check_control()?;
        let (identity, limits, version) = match target {
            Target::Database(database) => (
                database.execution_identity(),
                database.shared_query_limits(),
                database.server_version(),
            ),
            Target::Transaction(transaction) => (
                transaction.execution_identity().clone(),
                transaction.shared_query_limits(),
                transaction.server_version(),
            ),
        };
        require_native_provider(version)?;
        let plan = BatchPlan::compile(
            self.installed,
            &invocation,
            &identity,
            self.return_deleted,
            limits,
        )?;
        invocation.check_control()?;
        Ok(PreparedNativeBatch {
            invocation,
            program: Some((plan, identity)),
        })
    }

    /// Create an executor over one verified installed runtime projection.
    #[must_use]
    pub const fn new(installed: &'projection InstalledRuntimeProjection) -> Self {
        Self {
            installed,
            return_deleted: false,
            #[cfg(test)]
            fail_hydration_allocation: false,
        }
    }

    /// Capture complete deleted things before mutation, in input order.
    ///
    /// Only delete batches may use this mode. Missing IIDs are omitted.
    #[must_use]
    pub const fn returning_deleted(mut self) -> Self {
        self.return_deleted = true;
        self
    }

    /// Construct the shared redacted diagnostic for one binding
    /// materialization failure after projected hydration.
    #[doc(hidden)]
    #[must_use]
    pub fn binding_materialization_failure(ordinal: u64) -> SdkExecutionDiagnostic {
        SdkExecutionDiagnostic::new(
            ErrorCode::GENERATED_MODEL_MATERIALIZATION_FAILED,
            message("The generated model could not materialize validated projected evidence"),
        )
        .try_at(SdkDiagnosticPathSegment::Argument(name("rows")))
        .and_then(|diagnostic| diagnostic.try_at(SdkDiagnosticPathSegment::Index(ordinal)))
        .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
    }

    fn binding_materialization_panic() -> SdkExecutionDiagnostic {
        SdkExecutionDiagnostic::new(
            ErrorCode::GENERATED_MODEL_MATERIALIZATION_FAILED,
            message("The generated model could not materialize validated projected evidence"),
        )
        .try_at(SdkDiagnosticPathSegment::Argument(name("rows")))
        .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
    }

    #[cfg(test)]
    fn failing_hydration_allocation_for_test(mut self) -> Self {
        self.fail_hydration_allocation = true;
        self
    }

    /// Execute a batch on the connection-selected target with the same mapper.
    ///
    /// Empty batches validate admission without dispatch or materialization.
    /// Direct owned writes retain pre-commit mapping; borrowed writes retain
    /// their mutation lease. Proxy mapping preserves the staged commit outcome.
    #[doc(hidden)]
    pub async fn execute_on_target_mapped<T, F>(
        &self,
        target: crate::QueryTarget<'_>,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        empty: T,
        mapper: F,
    ) -> std::result::Result<T, crate::QueryTargetError>
    where
        F: FnOnce(ProjectedBatchResult) -> std::result::Result<T, SdkExecutionDiagnostic>,
    {
        match target {
            crate::QueryTarget::Database(database) => self
                .execute_mapped(database, batch, control, empty, mapper)
                .await
                .map_err(Into::into),
            crate::QueryTarget::Transaction(transaction) => self
                .execute_in_transaction_mapped(transaction, batch, control, empty, mapper)
                .await
                .map_err(Into::into),
            crate::QueryTarget::Proxy(proxy) => {
                self.execute_on_proxy_mapped(proxy, batch, control, empty, mapper)
                    .await
            }
        }
    }

    /// Execute and commit one batch in an owned write transaction.
    pub async fn execute(
        &self,
        database: &Database,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> std::result::Result<ProjectedBatchResult, SdkExecutionDiagnostic> {
        self.execute_mapped(
            database,
            batch,
            control,
            if self.return_deleted {
                ProjectedBatchResult::Things(crate::BatchWriteResult::default())
            } else {
                empty_result(batch.operation())
            },
            Ok,
        )
        .await
    }

    /// Execute, synchronously map the fully hydrated result while atomicity is
    /// still armed, and commit one batch in an owned write transaction.
    ///
    /// An authority-valid empty batch returns `empty` without invoking the
    /// mapper. For a nonempty batch, the mapper receives no transaction or
    /// provider handle and cannot yield. It must not synchronously re-enter a
    /// captured transaction or provider API: the mutation lease remains held
    /// during mapping, so re-entry could self-deadlock.
    /// Its exact diagnostic is treated as a pre-commit failure: owned execution
    /// rolls back, while borrowed execution through
    /// [`Self::execute_in_transaction_mapped`] becomes rollback-only.
    /// A mapper panic is recorded as the same redacted materialization failure;
    /// the original panic resumes only after rollback or rollback-only latching.
    #[doc(hidden)]
    pub async fn execute_mapped<T, F>(
        &self,
        database: &Database,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        empty: T,
        mapper: F,
    ) -> std::result::Result<T, SdkExecutionDiagnostic>
    where
        F: FnOnce(ProjectedBatchResult) -> std::result::Result<T, SdkExecutionDiagnostic>,
    {
        let PreparedNativeBatch {
            invocation: prepared,
            program,
        } = self.prepare_native_batch(
            crate::projected_crud::ProjectedWriteTarget::Database(database),
            batch,
            control,
        )?;
        let Some((plan, identity)) = program else {
            return Ok(empty);
        };

        let transaction = await_controlled(
            database.transaction_context(TxType::Write),
            prepared.deadline(),
            prepared.cancellation(),
        )
        .await
        .map_err(|error| match error {
            ControlledAwaitError::Interrupted(diagnostic) => diagnostic,
            ControlledAwaitError::Inner(error) => at_type(
                lower_orm_error(&error, SdkProviderOperation::OpenWriteTransaction),
                batch.model(),
            ),
        })?;

        let result = self
            .execute_prepared_in_transaction(&transaction, &prepared, plan, &identity, mapper)
            .await;
        match result {
            Ok(value) => {
                // The mutation lease has been consumed before this point. Once
                // commit is attempted, its outcome is terminal and rollback is
                // never dispatched.
                if let Err(primary) = prepared.check_control() {
                    let _ = await_controlled(
                        transaction.rollback(),
                        prepared.deadline(),
                        prepared.cancellation(),
                    )
                    .await;
                    return Err(primary);
                }
                transaction
                    .commit_sdk()
                    .await
                    .map_err(|diagnostic| at_type(diagnostic, batch.model()))?;
                Ok(value)
            }
            Err(primary) => {
                let _ = await_controlled(
                    transaction.rollback(),
                    prepared.deadline(),
                    prepared.cancellation(),
                )
                .await;
                match primary {
                    MappedExecutionFailure::Diagnostic(diagnostic) => Err(diagnostic),
                    MappedExecutionFailure::Panic(payload) => resume_unwind(payload),
                }
            }
        }
    }

    /// Execute one batch inside a caller-owned write transaction.
    pub async fn execute_in_transaction(
        &self,
        transaction: &TransactionContext,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> std::result::Result<ProjectedBatchResult, SdkExecutionDiagnostic> {
        self.execute_in_transaction_mapped(
            transaction,
            batch,
            control,
            if self.return_deleted {
                ProjectedBatchResult::Things(crate::BatchWriteResult::default())
            } else {
                empty_result(batch.operation())
            },
            Ok,
        )
        .await
    }

    /// Execute and synchronously map one fully hydrated batch result inside a
    /// caller-owned write transaction while its mutation lease remains armed.
    ///
    /// An authority-valid empty batch returns `empty` without invoking the
    /// mapper. For a nonempty batch, the mapper receives no transaction or
    /// provider handle and cannot yield. It must not synchronously re-enter a
    /// captured transaction or provider API: the mutation lease remains held
    /// during mapping, so re-entry could self-deadlock.
    /// Its exact diagnostic becomes the transaction's first rollback-only
    /// cause after mutation dispatch.
    /// A mapper panic is recorded as a redacted materialization failure before
    /// the original panic resumes.
    #[doc(hidden)]
    pub async fn execute_in_transaction_mapped<T, F>(
        &self,
        transaction: &TransactionContext,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        empty: T,
        mapper: F,
    ) -> std::result::Result<T, SdkExecutionDiagnostic>
    where
        F: FnOnce(ProjectedBatchResult) -> std::result::Result<T, SdkExecutionDiagnostic>,
    {
        let PreparedNativeBatch {
            invocation: prepared,
            program,
        } = self.prepare_native_batch(
            crate::projected_crud::ProjectedWriteTarget::Transaction(transaction),
            batch,
            control,
        )?;
        let Some((plan, identity)) = program else {
            return Ok(empty);
        };
        match self
            .execute_prepared_in_transaction(transaction, &prepared, plan, &identity, mapper)
            .await
        {
            Ok(value) => Ok(value),
            Err(MappedExecutionFailure::Diagnostic(diagnostic)) => Err(diagnostic),
            Err(MappedExecutionFailure::Panic(payload)) => resume_unwind(payload),
        }
    }

    async fn refuse_changed_update_keys(
        &self,
        lease: &mut TransactionContextMutationLease,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        plan: &BatchPlan<'_>,
        things: &crate::BatchWriteResult<ProjectedThing>,
        unmatched: &std::collections::BTreeSet<usize>,
        ledger: &mut ExecutionLedger,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        if prepared.batch().operation() != ProjectedBatchOperation::Update {
            return Ok(());
        }
        if things.input_indexes().len() == plan.rows.len() && unmatched.is_empty() {
            return Ok(());
        }
        let returned = things
            .input_indexes()
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let missed = plan
            .rows
            .iter()
            .filter(|(ordinal, _)| !returned.contains(ordinal) || unmatched.contains(ordinal))
            .copied()
            .collect::<Vec<_>>();
        let Some(guard) = key_guard::build(&plan.authority, plan.model, &missed)? else {
            return Ok(());
        };
        let proofs = guard.proofs();
        ledger.admit_additional_statements(proofs.len(), prepared.limits())?;
        let limits = crate::query_plan_exec::plan_answer_limits(
            prepared.limits(),
            prepared.cancellation(),
            prepared.deadline(),
        )
        .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
        for (entry, expected) in proofs {
            prepared.check_control()?;
            let proof = entry
                .bound_plan(plan.authority.declared())
                .map_err(crate::execution_diagnostic::lower_remote_query_diagnostic)?;
            let query = lease
                .prepare_plan(&proof)
                .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
            ledger.charge_bytes(
                native_request_bytes(&query)?,
                type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT,
            )?;
            let limits = ledger.remaining_answer_limits(limits.clone());
            let (answer, stats) = lease
                .dispatch_plan_counted(query, limits, Some(&proof))
                .await
                .map_err(|error| {
                    at_type(
                        lower_orm_error(&error, SdkProviderOperation::Read),
                        plan.model.id(),
                    )
                })?;
            ledger.record_reply(stats)?;
            let answer = TransactionContext::resolve_plan(&proof, answer)
                .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
            let proof_answer = answer
                .to_staged(&proof)
                .map_err(crate::execution_diagnostic::lower_remote_query_diagnostic)?;
            if let Some(error) =
                key_guard::postflight_refusal(proof_answer, expected, plan.model.id())?
            {
                return Err(error);
            }
        }
        Ok(())
    }

    async fn execute_prepared_in_transaction<T, F>(
        &self,
        transaction: &TransactionContext,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        mut plan: BatchPlan<'_>,
        identity: &DatabaseExecutionIdentity,
        mapper: F,
    ) -> std::result::Result<T, MappedExecutionFailure>
    where
        F: FnOnce(ProjectedBatchResult) -> std::result::Result<T, SdkExecutionDiagnostic>,
    {
        let mut lease = await_controlled(
            transaction.acquire_mutation_lease(),
            prepared.deadline(),
            prepared.cancellation(),
        )
        .await
        .map_err(|error| controlled_orm(error, SdkProviderOperation::Write, plan.model.id()))?;
        let result = match self
            .run_native(&mut lease, prepared, &mut plan, identity)
            .await
        {
            Err(diagnostic) => Err(MappedExecutionFailure::Diagnostic(diagnostic)),
            Ok(batch_result) => match catch_unwind(AssertUnwindSafe(|| mapper(batch_result))) {
                Ok(Err(diagnostic)) => Err(MappedExecutionFailure::Diagnostic(diagnostic)),
                Ok(Ok(value)) => prepared
                    .check_control()
                    .map(|()| value)
                    .map_err(MappedExecutionFailure::Diagnostic),
                Err(payload) => Err(MappedExecutionFailure::Panic(payload)),
            },
        };
        match result {
            Ok(value) => {
                lease.complete_success();
                Ok(value)
            }
            Err(MappedExecutionFailure::Diagnostic(diagnostic)) => {
                lease.record_failure(&diagnostic);
                Err(MappedExecutionFailure::Diagnostic(diagnostic))
            }
            Err(MappedExecutionFailure::Panic(payload)) => {
                lease.record_failure(&Self::binding_materialization_panic());
                Err(MappedExecutionFailure::Panic(payload))
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn inline_batch_plan_bytes_for_test(
    installed: &InstalledRuntimeProjection,
    batch: &ProjectedBatch,
    identity: &DatabaseExecutionIdentity,
    returning: bool,
) -> std::result::Result<Vec<u8>, SdkExecutionDiagnostic> {
    let prepared = PreparedProjectedBatchInvocation::try_new(
        installed,
        batch,
        ProjectedBatchInvocationControl::capture(Default::default(), Default::default()),
    )?;
    let mut plan = BatchPlan::compile(installed, &prepared, identity, returning, None)?;
    let native = if let Some((mut program, _)) = plan.write_program.take() {
        assert_eq!(program.statement_count(), 1);
        program
            .next()
            .map_err(|error| {
                lower_orm_error(
                    &crate::plan_builders::manager::diagnostic(error),
                    SdkProviderOperation::Write,
                )
            })?
            .expect("one inline direct write")
            .plan
    } else if returning {
        let iids = plan
            .rows
            .iter()
            .map(|(_, row)| row_iid(row).unwrap().to_owned())
            .collect::<Vec<_>>();
        let plans = crate::plan_builders::manager::ManagerPlans::new(
            installed
                .manager_registry()
                .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?,
        );
        plans
            .delete_many(plan.model.id().label().as_str(), &iids, true, true)
            .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?
    } else {
        plan.native_delete(plan.delete_rows()?)?
    };
    native.local().canonical_bytes().map_err(|error| {
        lower_orm_error(
            &crate::plan_builders::manager::diagnostic(error),
            SdkProviderOperation::Write,
        )
    })
}

fn empty_result(operation: ProjectedBatchOperation) -> ProjectedBatchResult {
    if operation == ProjectedBatchOperation::Delete {
        ProjectedBatchResult::Deleted
    } else {
        ProjectedBatchResult::Things(crate::BatchWriteResult::default())
    }
}

pub(crate) fn require_native_provider(
    version: Option<type_bridge_core_lib::version::Version>,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    if version
        .is_none_or(|version| version >= type_bridge_core_lib::version::Version::new(3, 12, 0))
    {
        Ok(())
    } else {
        Err(SdkExecutionDiagnostic::new(
            ErrorCode::PROJECTED_BATCH_TRANSPORT_UNSUPPORTED,
            message("Projected batch execution requires TypeDB 3.12 or newer"),
        ))
    }
}

enum ControlledAwaitError<E> {
    Interrupted(SdkExecutionDiagnostic),
    Inner(E),
}

async fn await_controlled<F, T, E>(
    future: F,
    deadline: QueryExecutionDeadline,
    cancellation: &crate::session::backend::AnswerCancellation,
) -> std::result::Result<T, ControlledAwaitError<E>>
where
    F: Future<Output = std::result::Result<T, E>>,
{
    tokio::pin!(future);
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(ControlledAwaitError::Interrupted(SdkExecutionDiagnostic::data_operation_cancelled())),
        _ = deadline.elapsed() => Err(ControlledAwaitError::Interrupted(SdkExecutionDiagnostic::data_operation_deadline_exceeded())),
        result = &mut future => result.map_err(ControlledAwaitError::Inner),
    }
}

fn controlled_orm(
    error: ControlledAwaitError<OrmError>,
    operation: SdkProviderOperation,
    type_id: &TypeId,
) -> SdkExecutionDiagnostic {
    match error {
        ControlledAwaitError::Interrupted(diagnostic) => at_type(diagnostic, type_id),
        ControlledAwaitError::Inner(error) => at_type(lower_orm_error(&error, operation), type_id),
    }
}

struct FieldRoute {
    field: OwnsFactId,
    variable: String,
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct RoleRouteKey {
    role: RoleId,
    player_type: TypeId,
}

struct RoleRoute {
    key: RoleRouteKey,
    variable: String,
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum ReferenceRouteKey {
    Iid(RoleId, TypeId),
    Key(RoleId, TypeId, OwnsFactId),
}

struct ReferenceRoute {
    key: ReferenceRouteKey,
    candidate_types: Vec<TypeId>,
    key_variable: Option<String>,
}

struct RoleReference<'a> {
    owner_ordinal: usize,
    reference_ordinal: usize,
    role: RoleId,
    reference: &'a ProjectedReference,
}

struct BatchPlan<'a> {
    installed: &'a InstalledRuntimeProjection,
    authority: Arc<crate::plan_builders::authority::PlanAuthority>,
    model: &'a ModelProjection,
    operation: ProjectedBatchOperation,
    rows: Vec<(usize, &'a ProjectedBatchRow)>,
    field_routes: Vec<FieldRoute>,
    role_references: Vec<RoleReference<'a>>,
    reference_routes: Vec<ReferenceRoute>,
    return_deleted: bool,
    row_count: usize,
    single_input: bool,
    statement_count: u32,
    preflight_bytes: u64,
    capture_role_snapshots: bool,
    write_program: Option<(
        crate::plan_builders::bulk_write::WriteProgram,
        ExecutionLedger,
    )>,
}

impl<'a> BatchPlan<'a> {
    fn compile(
        installed: &'a InstalledRuntimeProjection,
        prepared: &PreparedProjectedBatchInvocation<'a>,
        identity: &DatabaseExecutionIdentity,
        return_deleted: bool,
        query_limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> std::result::Result<Self, SdkExecutionDiagnostic> {
        let batch = prepared.batch();
        if return_deleted && batch.operation() != ProjectedBatchOperation::Delete {
            return Err(diagnostic_at_type(
                ErrorCode::DELETE_RETURNING_OPERATION,
                "Deletion snapshots require a delete batch",
                batch.model(),
            ));
        }
        let model = installed
            .projection()
            .models()
            .get(batch.model())
            .ok_or_else(|| {
                stored_value_at_type(
                    ErrorCode::RUNTIME_PROJECTION_MISMATCH,
                    "The projected batch model disappeared from the installed projection",
                    batch.model(),
                )
            })?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(batch.len())
            .map_err(|_| allocation_failure())?;
        for index in 0..batch.len() {
            rows.push(batch.row_at(index).expect("normalized batch row exists"));
        }
        validate_reference_origins(&rows, identity)?;
        validate_provider_write_inputs(&rows)?;

        let field_routes = compile_field_routes(installed, model)?;
        let (role_routes, role_references) = compile_role_routes(installed, model, &rows)?;
        let reference_routes = compile_reference_routes(installed, model, &role_references)?;
        preflight_route_shape(
            prepared,
            model,
            batch.operation(),
            &rows,
            &field_routes,
            &role_routes,
            &reference_routes,
            &role_references,
        )?;
        let authority = installed
            .plan_authority_with_query_limits(query_limits)
            .map_err(|error| {
                lower_orm_error(
                    &crate::plan_builders::manager::diagnostic(error),
                    SdkProviderOperation::Write,
                )
            })?;
        if batch.operation() != ProjectedBatchOperation::Delete {
            let capture_role_snapshots = batch.operation() == ProjectedBatchOperation::Update
                && role_references.iter().any(|reference| {
                    reference.reference.iid().is_none()
                        && is_same_or_subtype(installed, model.id(), reference.reference.type_id())
                });
            let mut plan = Self {
                installed,
                authority,
                model,
                operation: batch.operation(),
                rows,
                field_routes,
                role_references,
                reference_routes,
                return_deleted,
                row_count: batch.len(),
                single_input: batch.is_single_write(),
                statement_count: batch.resource_measure().statements(),
                preflight_bytes: 0,
                capture_role_snapshots,
                write_program: None,
            };
            let program = plan
                .complete_write_plans()?
                .prepare_static()
                .map_err(|error| {
                    lower_orm_error(
                        &crate::plan_builders::manager::diagnostic(error),
                        SdkProviderOperation::Write,
                    )
                })?;
            let statements =
                u32::try_from(program.statement_count()).map_err(|_| complexity_overflow())?;
            let mut ledger = ExecutionLedger::new(
                prepared
                    .limits()
                    .for_adapter_statements(program.statement_count()),
                batch.resource_measure().bytes(),
            );
            ledger.charge_preflight(0, statements)?;
            plan.statement_count = statements;
            plan.write_program = Some((program, ledger));
            return Ok(plan);
        }
        let attach = batch.operation() != ProjectedBatchOperation::Delete;
        let statement_count = batch.resource_measure().statements();
        let preflight_bytes = {
            preflight_transport_bytes(
                prepared,
                model,
                &rows,
                &field_routes,
                &role_routes,
                &role_references,
                attach,
            )?
        };
        let (statement_count, preflight_bytes) = if return_deleted {
            let rows = preflight_mutation_rows(batch.operation(), &rows, model)?;
            let bytes = given_rows_bytes(&rows)?;
            (
                statement_count + 1,
                checked_add_u64(preflight_bytes, bytes)?,
            )
        } else {
            (statement_count, preflight_bytes)
        };
        Ok(Self {
            installed,
            authority,
            model,
            operation: batch.operation(),
            rows,
            field_routes,
            role_references,
            reference_routes,
            return_deleted,
            row_count: batch.len(),
            single_input: batch.is_single_write(),
            statement_count,
            preflight_bytes,
            capture_role_snapshots: false,
            write_program: None,
        })
    }

    fn delete_rows(&self) -> std::result::Result<GivenRowsSpec, SdkExecutionDiagnostic> {
        let mut rows = Vec::new();
        rows.try_reserve_exact(self.row_count)
            .map_err(|_| allocation_failure())?;
        for (ordinal, row) in &self.rows {
            rows.push(vec![
                ordinal_value(*ordinal)?,
                GivenValue::String(
                    row_iid(row)
                        .expect("normalized delete IID")
                        .to_ascii_lowercase(),
                ),
            ]);
        }
        Ok(GivenRowsSpec {
            variables: vec!["ordinal".to_owned(), "target-iid".to_owned()],
            rows,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn preflight_route_shape(
    prepared: &PreparedProjectedBatchInvocation<'_>,
    model: &ModelProjection,
    operation: ProjectedBatchOperation,
    rows: &[(usize, &ProjectedBatchRow)],
    fields: &[FieldRoute],
    roles: &[RoleRoute],
    reference_routes: &[ReferenceRoute],
    references: &[RoleReference<'_>],
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    let put_columns = if operation == ProjectedBatchOperation::Put {
        model.reference_read().key_fields().len()
    } else {
        0
    };
    let reference_key_columns = reference_routes
        .iter()
        .filter(|route| route.key_variable.is_some())
        .count();
    let prerequisite_columns = 5_usize
        .checked_add(put_columns)
        .and_then(|value| value.checked_add(reference_key_columns))
        .ok_or_else(complexity_overflow)?;
    let reference_branches = reference_routes
        .iter()
        .try_fold(0_usize, |total, route| {
            total.checked_add(route.candidate_types.len())
        })
        .ok_or_else(complexity_overflow)?;
    let attach_columns = 2_usize
        .checked_add(fields.len())
        .and_then(|value| value.checked_add(roles.len()))
        .ok_or_else(complexity_overflow)?;
    for (dimension, actual) in [
        ("given_columns", prerequisite_columns.max(attach_columns)),
        (
            "branches",
            reference_branches
                .saturating_add(usize::from(operation == ProjectedBatchOperation::Put)),
        ),
    ] {
        let actual = u64::try_from(actual).unwrap_or(u64::MAX);
        if actual > COMPILER_CARDINALITY_MAX {
            return Err(resource_limit(
                ErrorCode::PROJECTED_BATCH_COMPILATION_COMPLEXITY_LIMIT,
                "Projected batch schema routing exceeds the provider compiler cardinality",
                dimension,
                actual,
                COMPILER_CARDINALITY_MAX,
            ));
        }
    }

    let prerequisite_rows = references
        .len()
        .checked_add(if operation == ProjectedBatchOperation::Put {
            rows.len()
        } else {
            0
        })
        .ok_or_else(complexity_overflow)?;
    let mutation_columns = match operation {
        ProjectedBatchOperation::Insert => 1,
        ProjectedBatchOperation::Update | ProjectedBatchOperation::Delete => 2,
        ProjectedBatchOperation::Put => 1_usize
            .checked_add(model.reference_read().key_fields().len())
            .ok_or_else(complexity_overflow)?,
    };
    let attach_rows = if operation == ProjectedBatchOperation::Delete {
        0
    } else {
        rows.iter()
            .try_fold(0_usize, |total, (_, row)| {
                let create = row_create(row).expect("non-delete batch row has create");
                let events = create
                    .fields()
                    .values()
                    .try_fold(0_usize, |count, values| count.checked_add(values.len()))?
                    .checked_add(
                        create
                            .roles()
                            .values()
                            .try_fold(0_usize, |count, values| count.checked_add(values.len()))?,
                    )?
                    .max(1);
                total.checked_add(events)
            })
            .ok_or_else(complexity_overflow)?
    };
    let matrix_bytes = [
        (prerequisite_rows, prerequisite_columns),
        (rows.len(), mutation_columns),
        (attach_rows, attach_columns),
    ]
    .into_iter()
    .try_fold(0_usize, |total, (row_count, column_count)| {
        total.checked_add(dense_matrix_allocation_bytes(row_count, column_count)?)
    })
    .ok_or_else(complexity_overflow)?;
    let iid_string_count = attach_rows
        .checked_add(references.len())
        .and_then(|value| value.checked_add(references.len()))
        .and_then(|value| {
            value.checked_add(
                if matches!(
                    operation,
                    ProjectedBatchOperation::Update | ProjectedBatchOperation::Delete
                ) {
                    rows.len()
                } else {
                    0
                },
            )
        })
        .ok_or_else(complexity_overflow)?;
    let iid_heap_bytes = iid_string_count
        .checked_mul(MAX_PROVIDER_IID_BYTES as usize)
        .ok_or_else(complexity_overflow)?;
    let output_reservation_bytes = rows
        .len()
        .checked_mul(
            std::mem::size_of::<Option<String>>()
                + std::mem::size_of::<String>()
                + std::mem::size_of::<Option<ProjectedThing>>()
                + std::mem::size_of::<ProjectedThing>(),
        )
        .ok_or_else(complexity_overflow)?;
    // Scalar strings/temporals are cloned into the synthetic sizing rows and
    // later into the one retained provider matrix. Charging two additional
    // input-sized regions is conservative and keeps preparation beneath the
    // same captured allocation ceiling even at hard staged shapes.
    let scalar_clone_bytes = usize::try_from(prepared.batch().resource_measure().bytes())
        .unwrap_or(usize::MAX)
        .checked_mul(2)
        .ok_or_else(complexity_overflow)?;
    let allocation_bytes = matrix_bytes
        .checked_add(iid_heap_bytes)
        .and_then(|value| value.checked_add(output_reservation_bytes))
        .and_then(|value| value.checked_add(scalar_clone_bytes))
        .ok_or_else(complexity_overflow)?;
    let actual = u64::try_from(allocation_bytes).unwrap_or(u64::MAX);
    let ceiling = prepared
        .limits()
        .bytes
        .saturating_sub(prepared.batch().resource_measure().bytes());
    if actual > ceiling {
        return Err(resource_limit(
            ErrorCode::PROJECTED_BATCH_PREPARATION_ALLOCATION_LIMIT,
            "Projected batch GivenRows preparation exceeds the captured byte ceiling",
            "bytes",
            actual,
            ceiling,
        ));
    }
    Ok(())
}

fn dense_matrix_allocation_bytes(rows: usize, columns: usize) -> Option<usize> {
    let cells = rows.checked_mul(columns)?;
    cells
        .checked_mul(std::mem::size_of::<GivenValue>())?
        .checked_add(rows.checked_mul(std::mem::size_of::<Vec<GivenValue>>())?)
}

fn empty_event(
    width: usize,
    ordinal: usize,
    iid: Option<&str>,
) -> std::result::Result<Vec<GivenValue>, SdkExecutionDiagnostic> {
    let mut event = Vec::new();
    event
        .try_reserve_exact(width)
        .map_err(|_| allocation_failure())?;
    event.push(ordinal_value(ordinal)?);
    let target_iid = match iid {
        Some(iid) => GivenValue::String(iid.to_owned()),
        None => {
            let mut value = String::new();
            value
                .try_reserve_exact(MAX_PROVIDER_IID_BYTES as usize)
                .map_err(|_| allocation_failure())?;
            GivenValue::String(value)
        }
    };
    event.push(target_iid);
    event.resize(width, GivenValue::Empty);
    Ok(event)
}

fn compile_field_routes(
    installed: &InstalledRuntimeProjection,
    model: &ModelProjection,
) -> std::result::Result<Vec<FieldRoute>, SdkExecutionDiagnostic> {
    let mut routes = Vec::new();
    routes
        .try_reserve_exact(model.create().fields().len())
        .map_err(|_| allocation_failure())?;
    for (index, field) in model
        .create()
        .fields()
        .iter()
        .filter(|field| field.multiplicity().collection_mode().is_unordered())
        .enumerate()
    {
        field_typeql_type(installed, field.token())?;
        routes.push(FieldRoute {
            field: field.token().clone(),
            variable: format!("field-{index}"),
        });
    }
    Ok(routes)
}

fn compile_role_routes<'a>(
    installed: &InstalledRuntimeProjection,
    model: &ModelProjection,
    rows: &[(usize, &'a ProjectedBatchRow)],
) -> std::result::Result<(Vec<RoleRoute>, Vec<RoleReference<'a>>), SdkExecutionDiagnostic> {
    let mut keys = BTreeSet::new();
    let mut references = Vec::new();
    for (owner_ordinal, row) in rows {
        let Some(create) = row_create(row) else {
            continue;
        };
        for (role, players) in create.roles() {
            for player in players {
                let reference_ordinal = references.len();
                for candidate in concrete_role_candidates(installed, model, role, player.type_id())?
                {
                    keys.insert(RoleRouteKey {
                        role: role.clone(),
                        player_type: candidate,
                    });
                }
                references.push(RoleReference {
                    owner_ordinal: *owner_ordinal,
                    reference_ordinal,
                    role: role.clone(),
                    reference: player,
                });
            }
        }
    }
    let mut routes = Vec::new();
    routes
        .try_reserve_exact(keys.len())
        .map_err(|_| allocation_failure())?;
    for (index, key) in keys.into_iter().enumerate() {
        validate_provider_role_descriptor(installed, model, &key.role)?;
        routes.push(RoleRoute {
            key,
            variable: format!("player-iid-{index}"),
        });
    }
    Ok((routes, references))
}

fn concrete_role_candidates(
    installed: &InstalledRuntimeProjection,
    relation: &ModelProjection,
    role: &RoleId,
    referenced_type: &TypeId,
) -> std::result::Result<Vec<TypeId>, SdkExecutionDiagnostic> {
    let projected_role = relation
        .create()
        .roles()
        .get(role)
        .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
    let token = relation
        .query_tokens()
        .roles()
        .get(role)
        .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
    let mut candidates = installed
        .projection()
        .models()
        .values()
        .filter(|candidate| {
            matches!(candidate.id().kind(), TypeKind::Entity | TypeKind::Relation)
                && !candidate.declaration().is_abstract()
                && candidate.declaration().is_constructible()
                && is_same_or_subtype(installed, candidate.id(), referenced_type)
                && projected_role
                    .players()
                    .iter()
                    .any(|allowed| is_same_or_subtype(installed, candidate.id(), allowed.id()))
                && token
                    .accepted_players()
                    .iter()
                    .any(|allowed| is_same_or_subtype(installed, candidate.id(), allowed))
        })
        .map(|candidate| candidate.id().clone())
        .collect::<Vec<_>>();
    candidates.sort();
    if candidates.is_empty() {
        return Err(stored_value_at_reference(
            ErrorCode::PROJECTED_ROLE_CANDIDATE_MISSING,
            "A validated projected role reference has no concrete provider candidate",
            relation.id(),
            role,
            0,
            0,
            referenced_type,
        ));
    }
    Ok(candidates)
}

fn validate_provider_role_descriptor(
    installed: &InstalledRuntimeProjection,
    model: &ModelProjection,
    role: &RoleId,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    let descriptor = installed
        .relation_descriptor(model.id())
        .map_err(|error| runtime_projection_error(error, model.id()))?;
    let token = model
        .query_tokens()
        .roles()
        .get(role)
        .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
    let mut matches = descriptor
        .roles
        .iter()
        .filter(|candidate| candidate.role_name == token.role().label().as_str());
    let Some(found) = matches.next() else {
        return Err(stored_value_at_role(
            ErrorCode::PROJECTED_ROLE_DESCRIPTOR_MISMATCH,
            "The projected role has no exact provider descriptor",
            model.id(),
            role,
        ));
    };
    if matches.next().is_some()
        || found.player_type_names.len() != token.accepted_players().len()
        || !token.accepted_players().iter().all(|player| {
            found
                .player_type_names
                .iter()
                .filter(|label| label.as_str() == player.label().as_str())
                .count()
                == 1
        })
    {
        return Err(stored_value_at_role(
            ErrorCode::PROJECTED_ROLE_DESCRIPTOR_MISMATCH,
            "The projected role does not match one exact provider descriptor",
            model.id(),
            role,
        ));
    }
    Ok(())
}

fn compile_reference_routes(
    installed: &InstalledRuntimeProjection,
    model: &ModelProjection,
    references: &[RoleReference<'_>],
) -> std::result::Result<Vec<ReferenceRoute>, SdkExecutionDiagnostic> {
    let mut keys = BTreeMap::<ReferenceRouteKey, BTreeSet<TypeId>>::new();
    for reference in references {
        let key = match reference.reference.iid() {
            Some(_) => ReferenceRouteKey::Iid(
                reference.role.clone(),
                reference.reference.type_id().clone(),
            ),
            None => {
                let Some((field, _)) = reference.reference.keys().first_key_value() else {
                    return Err(SdkExecutionDiagnostic::internal_failure());
                };
                ReferenceRouteKey::Key(
                    reference.role.clone(),
                    reference.reference.type_id().clone(),
                    field.clone(),
                )
            }
        };
        keys.entry(key)
            .or_default()
            .extend(concrete_role_candidates(
                installed,
                model,
                &reference.role,
                reference.reference.type_id(),
            )?);
    }
    let mut routes = Vec::new();
    routes
        .try_reserve_exact(keys.len())
        .map_err(|_| allocation_failure())?;
    for (index, (key, candidate_types)) in keys.into_iter().enumerate() {
        let key_variable = match &key {
            ReferenceRouteKey::Iid(_, _) => None,
            ReferenceRouteKey::Key(_, _, field) => {
                field_typeql_type(installed, field)?;
                Some(format!("reference-key-{index}"))
            }
        };
        routes.push(ReferenceRoute {
            key,
            candidate_types: candidate_types.into_iter().collect(),
            key_variable,
        });
    }
    Ok(routes)
}

struct DeleteIdentityConsumer {
    slots: Vec<Option<String>>,
    deferred: Option<SdkExecutionDiagnostic>,
}

impl DeleteIdentityConsumer {
    fn new(row_count: usize) -> std::result::Result<Self, SdkExecutionDiagnostic> {
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(row_count)
            .map_err(|_| allocation_failure())?;
        slots.resize(row_count, None);
        Ok(Self {
            slots,
            deferred: None,
        })
    }

    fn finish(&self, plan: &BatchPlan<'_>) -> std::result::Result<(), SdkExecutionDiagnostic> {
        if let Some(error) = &self.deferred {
            return Err(error.clone());
        }
        for (ordinal, value) in self.slots.iter().enumerate() {
            if let Some(returned) = value.as_deref().filter(|iid| !iid.is_empty()) {
                let expected = row_iid(plan.rows[ordinal].1)
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                if !is_canonical_thing_iid(returned) || !returned.eq_ignore_ascii_case(expected) {
                    return Err(stored_value_at_row(
                        ErrorCode::PROJECTED_BATCH_DELETE_IDENTITY_CHANGED,
                        "A projected delete returned a different or malformed target IID",
                        plan.model.id(),
                        ordinal,
                    ));
                }
            }
        }
        Ok(())
    }

    fn take_deferred(&mut self) -> Option<SdkExecutionDiagnostic> {
        self.deferred.take()
    }
}

impl AnswerConsumer for DeleteIdentityConsumer {
    fn accept(&mut self, item: AnswerItem) -> crate::Result<AnswerControl> {
        if self.deferred.is_some() {
            return Ok(AnswerControl::Continue);
        }
        let result = (|| {
            let AnswerItem::Document(document) = item else {
                return Err(stored_value_diagnostic(
                    ErrorCode::PROJECTED_BATCH_ANSWER_KIND_INVALID,
                    "A projected batch mutation returned rows instead of documents",
                ));
            };
            let ordinal = document_index(&document, "ordinal", self.slots.len())?;
            let iid = document.as_object().and_then(|object| object.get("iid"));
            let mut value = match iid {
                None => String::new(),
                Some(value) => unwrap_scalar(value)
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        stored_value_diagnostic(
                            ErrorCode::PROJECTED_BATCH_MUTATION_IDENTITY_INVALID,
                            "A projected batch mutation returned a malformed IID field",
                        )
                    })?,
            };
            value.make_ascii_lowercase();
            if self.slots[ordinal].replace(value).is_some() {
                return Err(stored_value_diagnostic(
                    ErrorCode::PROJECTED_BATCH_MUTATION_RESULT_DUPLICATE,
                    "A projected batch mutation repeated one input ordinal",
                ));
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.deferred = Some(error);
        }
        Ok(AnswerControl::Continue)
    }
}

#[allow(clippy::too_many_arguments)]
struct LocallyBoundedConsumer<'a> {
    inner: &'a mut dyn AnswerConsumer,
    reader: BoundedAnswerReader,
}

impl<'a> LocallyBoundedConsumer<'a> {
    fn new(inner: &'a mut dyn AnswerConsumer, limits: BoundedAnswerLimits) -> Self {
        Self {
            inner,
            reader: BoundedAnswerReader::new(limits),
        }
    }

    const fn stats(&self) -> BoundedAnswerStats {
        self.reader.stats()
    }
}

impl AnswerConsumer for LocallyBoundedConsumer<'_> {
    fn accept(&mut self, item: AnswerItem) -> crate::Result<AnswerControl> {
        self.reader.accept(item, self.inner)
    }
}

pub(crate) struct ExecutionLedger {
    limits: QueryExecutionResourceLimits,
    bytes: u64,
    items: u64,
    statements: u32,
}

impl ExecutionLedger {
    pub(crate) const fn new(limits: QueryExecutionResourceLimits, input_bytes: u64) -> Self {
        Self {
            limits,
            bytes: input_bytes,
            items: 0,
            statements: 0,
        }
    }

    /// One inline proxy mutation and its optional unconditional diagnostic.
    pub(crate) fn for_inline_proxy_mutation(
        limits: QueryExecutionResourceLimits,
        input_bytes: u64,
        has_diagnostic: bool,
    ) -> std::result::Result<Self, SdkExecutionDiagnostic> {
        let mut ledger = Self::new(limits, input_bytes);
        ledger.charge_preflight(0, 1 + u32::from(has_diagnostic))?;
        Ok(ledger)
    }

    /// Admit conditional statements once the mutation has established the actual work.
    pub(crate) fn admit_additional_statements(
        &mut self,
        count: usize,
        policy: QueryExecutionResourceLimits,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        let total = self
            .statements
            .checked_add(u32::try_from(count).map_err(|_| complexity_overflow())?)
            .ok_or_else(complexity_overflow)?;
        self.limits = policy.for_adapter_statements(total as usize);
        self.charge_preflight(0, total)
    }

    pub(crate) fn proof_answer_limits(
        &mut self,
        query: &crate::session::staged::StagedQuery,
        limits: AnswerLimits,
    ) -> std::result::Result<AnswerLimits, SdkExecutionDiagnostic> {
        self.charge_preflight(native_request_bytes(query)?, self.statements)?;
        Ok(self.remaining_answer_limits(limits))
    }

    fn remaining_answer_limits(&self, mut limits: AnswerLimits) -> AnswerLimits {
        limits.answer.max_items = self.remaining_items();
        limits.answer.max_bytes = self.remaining_bytes();
        limits
    }

    pub(crate) fn charge_preflight(
        &mut self,
        request_bytes: u64,
        statements: u32,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        if statements > self.limits.statement_limit() {
            return Err(resource_limit(
                type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
                "Raise the provider statement count ceiling to admit this batch",
                "statements",
                u64::from(statements),
                u64::from(self.limits.statement_limit()),
            ));
        }
        let total = self.bytes.checked_add(request_bytes).ok_or_else(|| {
            resource_limit(
                type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT,
                "Projected batch transport byte accounting overflowed",
                "bytes",
                u64::MAX,
                self.limits.bytes,
            )
        })?;
        if total > self.limits.bytes {
            return Err(resource_limit(
                type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT,
                "Projected batch request transport exceeds the byte ceiling",
                "bytes",
                total,
                self.limits.bytes,
            ));
        }
        self.bytes = total;
        self.statements = statements;
        Ok(())
    }

    pub(crate) fn record_reply(
        &mut self,
        stats: BoundedAnswerStats,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        let items = self.items.saturating_add(stats.processed_items);
        if items > self.limits.items {
            return Err(resource_limit(
                type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT,
                "Projected batch cumulative provider answers exceed the item ceiling",
                "items",
                items,
                self.limits.items,
            ));
        }
        self.items = items;
        self.charge_bytes(
            stats.response_bytes,
            type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT,
        )
    }

    pub(crate) fn statement_limit(&self) -> u32 {
        self.limits.statement_limit()
    }

    pub(crate) fn remaining_bytes(&self) -> u64 {
        self.limits.bytes.saturating_sub(self.bytes)
    }

    pub(crate) fn remaining_items(&self) -> u64 {
        self.limits.items.saturating_sub(self.items)
    }

    pub(crate) fn charge_projected(
        &mut self,
        things: &[ProjectedThing],
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        let mut bytes = 0_u64;
        let mut graph_nodes = 0_u64;
        let mut attributes = 0_u64;
        let mut members = 0_u64;
        let mut role_players = 0_u64;
        for thing in things {
            bytes = checked_add_u64(
                bytes,
                u64::try_from(thing.resource_measure().bytes()).unwrap_or(u64::MAX),
            )?;
            graph_nodes = checked_add_u64(graph_nodes, 1)?;
            for values in thing.fields().values() {
                let count = u64::try_from(values.len()).unwrap_or(u64::MAX);
                attributes = checked_add_u64(attributes, count)?;
                members = checked_add_u64(members, count)?;
            }
            for players in thing.roles().values() {
                let count = u64::try_from(players.len()).unwrap_or(u64::MAX);
                graph_nodes = checked_add_u64(graph_nodes, count)?;
                role_players = checked_add_u64(role_players, count)?;
                members = checked_add_u64(members, count)?;
                for player in players {
                    for values in player.fields().values() {
                        let count = u64::try_from(values.len()).unwrap_or(u64::MAX);
                        attributes = checked_add_u64(attributes, count)?;
                        members = checked_add_u64(members, count)?;
                    }
                    if player.fields().is_empty() {
                        let count = u64::try_from(player.keys().len()).unwrap_or(u64::MAX);
                        attributes = checked_add_u64(attributes, count)?;
                        members = checked_add_u64(members, count)?;
                    }
                }
            }
        }
        for (name, actual, ceiling) in [
            ("graph_nodes", graph_nodes, self.limits.graph_nodes),
            ("attribute_values", attributes, self.limits.attribute_values),
            (
                "collection_members",
                members,
                self.limits.collection_members,
            ),
            ("role_players", role_players, self.limits.role_players),
        ] {
            if actual > ceiling {
                return Err(resource_limit(
                    ErrorCode::PROJECTED_BATCH_OUTPUT_RESOURCE_LIMIT,
                    "Projected batch output exceeds a captured resource ceiling",
                    name,
                    actual,
                    ceiling,
                ));
            }
        }
        self.charge_bytes(bytes, ErrorCode::PROJECTED_BATCH_OUTPUT_BYTE_LIMIT)
    }

    fn charge_bytes(
        &mut self,
        amount: u64,
        code_value: ErrorCode,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        let actual = self.bytes.saturating_add(amount);
        if actual > self.limits.bytes {
            return Err(resource_limit(
                code_value,
                "Projected batch cumulative bytes exceed the captured ceiling",
                "bytes",
                actual,
                self.limits.bytes,
            ));
        }
        self.bytes = actual;
        Ok(())
    }
}

struct HydrationConsumer<'executor, 'projection, 'plan> {
    executor: &'executor ProjectedBatchExecutor<'projection>,
    plan: &'plan BatchPlan<'plan>,
    identity: &'plan DatabaseExecutionIdentity,
    targets: Vec<String>,
    resolved_references: Option<Box<crate::plan_builders::bulk_write::ReferenceSnapshots>>,
    slots: Vec<Option<ProjectedThing>>,
    ordered: crate::BatchWriteResult<ProjectedThing>,
    additional: Option<BTreeMap<usize, Vec<ProjectedThing>>>,
    single_documents: Vec<Value>,
    deferred: Option<SdkExecutionDiagnostic>,
}

impl<'executor, 'projection, 'plan> HydrationConsumer<'executor, 'projection, 'plan> {
    fn new(
        executor: &'executor ProjectedBatchExecutor<'projection>,
        plan: &'plan BatchPlan<'plan>,
        identity: &'plan DatabaseExecutionIdentity,
    ) -> std::result::Result<Self, SdkExecutionDiagnostic> {
        let mut targets = Vec::new();
        targets
            .try_reserve_exact(plan.row_count)
            .map_err(|_| allocation_failure())?;
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(plan.row_count)
            .map_err(|_| allocation_failure())?;
        slots.resize_with(plan.row_count, || None);
        let ordered = crate::BatchWriteResult::try_with_capacity(plan.row_count)
            .map_err(|_| allocation_failure())?;
        Ok(Self {
            executor,
            plan,
            identity,
            targets,
            resolved_references: None,
            slots,
            ordered,
            additional: None,
            single_documents: Vec::new(),
            deferred: None,
        })
    }

    fn accept_document(
        &mut self,
        mut document: Value,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        #[cfg(test)]
        if self.executor.fail_hydration_allocation {
            return Err(allocation_failure());
        }
        let ordinal = document_index(&document, "ordinal", self.plan.row_count)?;
        if self.plan.single_input {
            if self.plan.model.id().kind() == TypeKind::Relation {
                let descriptor = self
                    .executor
                    .installed
                    .relation_descriptor(self.plan.model.id())
                    .map_err(|error| runtime_projection_error(error, self.plan.model.id()))?;
                normalize_scoped_role_labels(self.plan.model, descriptor, &mut document)?;
            }
            self.capture_reference_snapshot(&document, ordinal)?;
            self.single_documents
                .try_reserve(1)
                .map_err(|_| allocation_failure())?;
            self.single_documents.push(document);
            return Ok(());
        }
        let returned_iid = document
            .get("_iid")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                stored_value_at_row(
                    ErrorCode::PROJECTED_BATCH_HYDRATION_TARGET_MISSING,
                    "Provider hydration omitted its mutation identity",
                    self.plan.model.id(),
                    ordinal,
                )
            })?
            .to_owned();
        if self.slots[ordinal]
            .as_ref()
            .is_some_and(|thing| thing.iid().eq_ignore_ascii_case(&returned_iid))
            || self
                .additional
                .as_ref()
                .and_then(|rows| rows.get(&ordinal))
                .is_some_and(|rows| {
                    rows.iter()
                        .any(|thing| thing.iid().eq_ignore_ascii_case(&returned_iid))
                })
        {
            return Err(stored_value_at_row(
                ErrorCode::PROJECTED_BATCH_HYDRATION_DUPLICATE,
                "Provider hydration repeated one root within its input row",
                self.plan.model.id(),
                ordinal,
            ));
        }
        let expected = if self.plan.operation == ProjectedBatchOperation::Update {
            self.targets
                .get(ordinal)
                .map(String::as_str)
                .ok_or_else(|| {
                    stored_value_at_row(
                        ErrorCode::PROJECTED_BATCH_HYDRATION_TARGET_MISSING,
                        "Provider hydration arrived before its mutation identity",
                        self.plan.model.id(),
                        ordinal,
                    )
                })?
        } else {
            returned_iid.as_str()
        };
        if self.plan.operation == ProjectedBatchOperation::Update
            && !returned_iid.eq_ignore_ascii_case(expected)
        {
            return Err(stored_value_at_row(
                ErrorCode::PROJECTED_BATCH_UPDATE_IDENTITY_CHANGED,
                "A projected update returned a different exact target IID",
                self.plan.model.id(),
                ordinal,
            ));
        }
        let thing = match self.plan.model.id().kind() {
            TypeKind::Entity => {
                let descriptor = self
                    .executor
                    .installed
                    .entity_descriptor(self.plan.model.id())
                    .map_err(|error| runtime_projection_error(error, self.plan.model.id()))?;
                let row = hydrate_dynamic_entity(descriptor, &document).map_err(|error| {
                    at_type(
                        lower_orm_error(&error, SdkProviderOperation::Read),
                        self.plan.model.id(),
                    )
                })?;
                self.executor
                    .project_entity(row, self.plan.model.id(), expected, self.identity)?
            }
            TypeKind::Relation => {
                let descriptor = self
                    .executor
                    .installed
                    .relation_descriptor(self.plan.model.id())
                    .map_err(|error| runtime_projection_error(error, self.plan.model.id()))?;
                normalize_scoped_role_labels(self.plan.model, descriptor, &mut document)?;
                let row = hydrate_dynamic_relation(descriptor, &document).map_err(|error| {
                    at_type(
                        lower_orm_error(&error, SdkProviderOperation::Read),
                        self.plan.model.id(),
                    )
                })?;
                self.executor.project_relation(
                    row,
                    self.plan.model.id(),
                    expected,
                    self.identity,
                )?
            }
            _ => return Err(SdkExecutionDiagnostic::internal_failure()),
        };
        self.capture_reference_snapshot(&document, ordinal)?;
        if self.slots[ordinal].is_none() {
            self.slots[ordinal] = Some(thing);
        } else {
            let additional = self
                .additional
                .get_or_insert_default()
                .entry(ordinal)
                .or_default();
            additional
                .try_reserve(1)
                .map_err(|_| allocation_failure())?;
            additional.push(thing);
        }
        Ok(())
    }

    fn capture_reference_snapshot(
        &mut self,
        document: &Value,
        ordinal: usize,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        if self.plan.capture_role_snapshots
            && !self
                .resolved_references
                .as_ref()
                .is_some_and(|references| references.contains_key(&ordinal))
        {
            let captured = document_reference_snapshots(
                self.executor.installed,
                self.plan,
                document,
                ordinal,
            )?;
            self.resolved_references
                .get_or_insert_default()
                .insert(ordinal, captured);
        }
        Ok(())
    }

    fn take_deferred(&mut self) -> Option<SdkExecutionDiagnostic> {
        self.deferred.take()
    }

    fn finish(
        mut self,
    ) -> std::result::Result<crate::BatchWriteResult<ProjectedThing>, SdkExecutionDiagnostic> {
        if let Some(error) = self.deferred {
            return Err(error);
        }
        if self.plan.single_input {
            let executor = crate::ProjectedCrudExecutor::new(self.executor.installed);
            let type_id = self.plan.model.id();
            let mode = crate::projected_crud::ExecutionMode::default();
            let result = match type_id.kind() {
                TypeKind::Entity => executor.hydrate_entity_documents(
                    self.identity,
                    type_id,
                    self.executor
                        .installed
                        .entity_descriptor(type_id)
                        .map_err(|error| runtime_projection_error(error, type_id))?,
                    &self.single_documents,
                    mode,
                ),
                TypeKind::Relation => executor.hydrate_relation_documents(
                    self.identity,
                    type_id,
                    self.executor
                        .installed
                        .relation_descriptor(type_id)
                        .map_err(|error| runtime_projection_error(error, type_id))?,
                    &self.single_documents,
                    mode,
                ),
                _ => return Err(SdkExecutionDiagnostic::internal_failure()),
            }?;
            if self.plan.operation == ProjectedBatchOperation::Update {
                let expected = self
                    .targets
                    .first()
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                for thing in result.items() {
                    if !thing.iid().eq_ignore_ascii_case(expected) {
                        return Err(stored_value_at_row(
                            ErrorCode::PROJECTED_BATCH_UPDATE_IDENTITY_CHANGED,
                            "A projected update returned a different exact target IID",
                            type_id,
                            0,
                        ));
                    }
                }
            }
            return crate::BatchWriteResult::try_from_input(result.into_items(), 0);
        }
        for (ordinal, value) in self.slots.into_iter().enumerate() {
            if let Some(thing) = value {
                self.ordered
                    .try_push(ordinal, thing)
                    .map_err(|_| allocation_failure())?;
            }
            if let Some(additional) = self
                .additional
                .as_mut()
                .and_then(|rows| rows.remove(&ordinal))
            {
                for thing in additional {
                    self.ordered
                        .try_push(ordinal, thing)
                        .map_err(|_| allocation_failure())?;
                }
            }
        }
        Ok(self.ordered)
    }
}

fn document_reference_snapshots(
    installed: &InstalledRuntimeProjection,
    plan: &BatchPlan<'_>,
    document: &Value,
    ordinal: usize,
) -> std::result::Result<BTreeMap<RoleId, Vec<String>>, SdkExecutionDiagnostic> {
    let mut snapshots = BTreeMap::new();
    for (index, role) in plan.model.complete_read().roles().keys().enumerate() {
        if !plan.role_references.iter().any(|reference| {
            &reference.role == role
                && reference.reference.iid().is_none()
                && is_same_or_subtype(installed, plan.model.id(), reference.reference.type_id())
        }) {
            continue;
        }
        let prefix = format!("reference_{index}_");
        let mut iids = Vec::new();
        for (key, value) in document
            .as_object()
            .ok_or_else(SdkExecutionDiagnostic::internal_failure)?
        {
            if !key.starts_with(&prefix) || value.is_null() {
                continue;
            }
            let iid = value
                .as_str()
                .filter(|iid| type_bridge_contract::id::is_canonical_thing_iid(iid))
                .ok_or_else(|| {
                    stored_value_at_row(
                        ErrorCode::PROVIDER_IDENTITY_MISMATCH,
                        "Reference snapshot did not carry a canonical IID",
                        plan.model.id(),
                        ordinal,
                    )
                })?;
            iids.push(iid.to_ascii_lowercase());
        }
        iids.sort_unstable();
        snapshots.insert(role.clone(), iids);
    }
    Ok(snapshots)
}

fn validate_written_role_identities(
    installed: &InstalledRuntimeProjection,
    plan: &BatchPlan<'_>,
    thing: &ProjectedThing,
    ordinal: usize,
    snapshots: Option<&BTreeMap<RoleId, Vec<String>>>,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    let create =
        row_create(plan.rows[ordinal].1).ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
    for (role, read_role) in plan.model.complete_read().roles() {
        if !read_role.multiplicity().collection_mode().is_unordered() {
            continue;
        }
        let requested = create
            .roles()
            .get(role)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let returned = thing
            .roles()
            .get(role)
            .map(Vec::as_slice)
            .unwrap_or_default();
        // A keyless put may match an instance with more players than given.
        let keyless_put = plan.operation == ProjectedBatchOperation::Put
            && plan.model.reference_read().key_fields().is_empty();
        if !plan.single_input && !keyless_put && requested.len() != returned.len() {
            return Err(stored_value_at_row(
                ErrorCode::PROVIDER_IDENTITY_MISMATCH,
                "Returned role players differ from the write input",
                plan.model.id(),
                ordinal,
            ));
        }
        let resolved = snapshots.and_then(|snapshots| snapshots.get(role));
        if let Some(resolved) = resolved {
            let mut returned_iids = returned
                .iter()
                .map(|player| player.iid().to_ascii_lowercase())
                .collect::<Vec<_>>();
            returned_iids.sort_unstable();
            let matches = if plan.single_input {
                returned_iids.dedup();
                let mut expected_iids = resolved.clone();
                expected_iids.sort_unstable();
                expected_iids.dedup();
                expected_iids == returned_iids
            } else {
                resolved == &returned_iids
            };
            if !matches {
                return Err(stored_value_at_row(
                    ErrorCode::PROVIDER_IDENTITY_MISMATCH,
                    "Returned role players differ from the invocation reference IIDs",
                    plan.model.id(),
                    ordinal,
                ));
            }
        }
        for expected in requested {
            // An IID remains authoritative when this update changes that
            // same target's keys; those hydrated keys are post-write values.
            let updated_iid = !expected.keys().is_empty()
                && plan.operation == ProjectedBatchOperation::Update
                && is_same_or_subtype(installed, plan.model.id(), expected.type_id())
                && expected.iid().is_some_and(|iid| {
                    plan.rows.iter().any(|(_, row)| {
                        row_iid(row).is_some_and(|target| target.eq_ignore_ascii_case(iid))
                    })
                });
            let found = returned.iter().any(|player| {
                is_same_or_subtype(installed, player.type_id(), expected.type_id())
                    && expected
                        .iid()
                        .is_none_or(|iid| iid.eq_ignore_ascii_case(player.iid()))
                    && (resolved.is_some()
                        || updated_iid
                        || expected.keys().iter().all(|(field, value)| {
                            player.keys().iter().any(|(actual, supplied)| {
                                actual.attribute() == field.attribute()
                                    && supplied.value() == value.value()
                            })
                        }))
            });
            if !found {
                return Err(stored_value_at_row(
                    ErrorCode::PROVIDER_IDENTITY_MISMATCH,
                    "Returned role player contradicts its requested IID or key",
                    plan.model.id(),
                    ordinal,
                ));
            }
        }
    }
    Ok(())
}

impl AnswerConsumer for HydrationConsumer<'_, '_, '_> {
    fn accept(&mut self, item: AnswerItem) -> crate::Result<AnswerControl> {
        if self.deferred.is_some() {
            return Ok(AnswerControl::Continue);
        }
        let result = match item {
            AnswerItem::Document(document) => self.accept_document(document),
            AnswerItem::Row(_) => Err(stored_value_at_type(
                ErrorCode::PROJECTED_BATCH_ANSWER_KIND_INVALID,
                "Projected batch hydration returned rows instead of documents",
                self.plan.model.id(),
            )),
        };
        if let Err(error) = result {
            self.deferred = Some(error);
        }
        Ok(AnswerControl::Continue)
    }
}

impl ProjectedBatchExecutor<'_> {
    fn project_entity(
        &self,
        row: DynamicEntityRow,
        type_id: &TypeId,
        expected_iid: &str,
        identity: &DatabaseExecutionIdentity,
    ) -> std::result::Result<ProjectedThing, SdkExecutionDiagnostic> {
        let iid = exact_row_identity(row.iid, row.type_name, type_id, expected_iid)?;
        let fields = self.project_fields(type_id, &row.attributes)?;
        ProjectedThing::try_new_for_database(
            self.installed,
            type_id.clone(),
            iid,
            fields,
            Vec::new(),
            identity.clone(),
        )
        .map_err(provider_integrity)
    }

    fn project_relation(
        &self,
        row: DynamicRelationRow,
        type_id: &TypeId,
        expected_iid: &str,
        identity: &DatabaseExecutionIdentity,
    ) -> std::result::Result<ProjectedThing, SdkExecutionDiagnostic> {
        let iid = exact_row_identity(row.iid, row.type_name, type_id, expected_iid)?;
        let fields = self.project_fields(type_id, &row.attributes)?;
        let roles = self.project_roles(type_id, &row.role_players, identity)?;
        ProjectedThing::try_new_for_database(
            self.installed,
            type_id.clone(),
            iid,
            fields,
            roles,
            identity.clone(),
        )
        .map_err(provider_integrity)
    }

    fn project_fields(
        &self,
        type_id: &TypeId,
        attributes: &DynamicAttributeMap,
    ) -> std::result::Result<Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>, SdkExecutionDiagnostic>
    {
        let model = self.model_integrity(type_id)?;
        let mut by_label = BTreeMap::<&str, Vec<&OwnsFactId>>::new();
        for field in model.complete_read().fields() {
            by_label
                .entry(field.token().attribute().label().as_str())
                .or_default()
                .push(field.token());
        }
        let mut evidence = BTreeMap::<OwnsFactId, Vec<&AttributeValue>>::new();
        for (label, value) in attributes {
            let candidates = by_label
                .get(label.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let [field] = candidates else {
                return Err(stored_value_at_type(
                    if candidates.is_empty() {
                        ErrorCode::UNEXPECTED_PROVIDER_ATTRIBUTE
                    } else {
                        ErrorCode::AMBIGUOUS_PROVIDER_ATTRIBUTE
                    },
                    if candidates.is_empty() {
                        "The provider row contains an unprojected ownership"
                    } else {
                        "The provider ownership maps to more than one projected field"
                    },
                    type_id,
                ));
            };
            evidence.entry((*field).clone()).or_default().push(value);
        }
        let mut fields = Vec::new();
        fields
            .try_reserve_exact(model.complete_read().fields().len())
            .map_err(|_| allocation_failure())?;
        for read in model.complete_read().fields() {
            let field = read.token().clone();
            let attribute_type = attribute_type(&field);
            let values = evidence.remove(&field).unwrap_or_default();
            let mut projected = Vec::new();
            projected
                .try_reserve_exact(values.len())
                .map_err(|_| allocation_failure())?;
            for value in values {
                projected.push(
                    ProjectedAttributeValue::try_from_hydrated_attribute_value(
                        self.installed,
                        attribute_type.clone(),
                        value,
                    )
                    .map_err(provider_integrity)?,
                );
            }
            fields.push((field, projected));
        }
        Ok(fields)
    }

    fn project_roles(
        &self,
        relation_type: &TypeId,
        players: &[DynamicRolePlayer],
        identity: &DatabaseExecutionIdentity,
    ) -> std::result::Result<Vec<(RoleId, Vec<ProjectedRolePlayer>)>, SdkExecutionDiagnostic> {
        let model = self.model_integrity(relation_type)?;
        let mut by_label = BTreeMap::<&str, Vec<&RoleId>>::new();
        for role in model.complete_read().roles().keys() {
            let token = model
                .query_tokens()
                .roles()
                .get(role)
                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
            by_label
                .entry(token.role().label().as_str())
                .or_default()
                .push(role);
        }
        let mut evidence = BTreeMap::<RoleId, Vec<&DynamicRolePlayer>>::new();
        for player in players {
            let candidates = by_label
                .get(player.role_name.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let [role] = candidates else {
                return Err(stored_value_at_type(
                    if candidates.is_empty() {
                        ErrorCode::UNEXPECTED_PROVIDER_ROLE
                    } else {
                        ErrorCode::AMBIGUOUS_PROVIDER_ROLE
                    },
                    if candidates.is_empty() {
                        "The provider row contains an unprojected active role"
                    } else {
                        "The provider role maps to more than one projected role"
                    },
                    relation_type,
                ));
            };
            evidence.entry((*role).clone()).or_default().push(player);
        }
        let mut roles = Vec::new();
        roles
            .try_reserve_exact(model.complete_read().roles().len())
            .map_err(|_| allocation_failure())?;
        for (role, read_role) in model.complete_read().roles() {
            let token = model
                .query_tokens()
                .roles()
                .get(role)
                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
            let players = evidence.remove(role).unwrap_or_default();
            if token
                .annotations()
                .keys()
                .any(|annotation| annotation.kind() == &AnnotationKindId::Distinct)
                && let Some((first, duplicate)) = first_player_duplicate(&players)
            {
                return Err(stored_value_at_role_with_indices(
                    ErrorCode::ORDERED_DISTINCT_DUPLICATE,
                    "The provider repeated a player in a distinct projected role",
                    relation_type,
                    role,
                    first,
                    duplicate,
                ));
            }
            let mut projected = Vec::new();
            projected
                .try_reserve_exact(players.len())
                .map_err(|_| allocation_failure())?;
            for (index, player) in players.into_iter().enumerate() {
                projected.push(self.project_role_player(
                    relation_type,
                    role,
                    index,
                    read_role,
                    token.accepted_players(),
                    player,
                    identity,
                )?);
            }
            roles.push((role.clone(), projected));
        }
        Ok(roles)
    }

    #[allow(clippy::too_many_arguments)]
    fn project_role_player(
        &self,
        relation_type: &TypeId,
        role: &RoleId,
        index: usize,
        read_role: &ReadRoleProjection,
        token_players: &BTreeSet<TypeId>,
        player: &DynamicRolePlayer,
        identity: &DatabaseExecutionIdentity,
    ) -> std::result::Result<ProjectedRolePlayer, SdkExecutionDiagnostic> {
        let iid = player.player_iid.as_deref().ok_or_else(|| {
            stored_value_at_role(
                ErrorCode::HYDRATED_PLAYER_IID_MISSING,
                "A provider role player omitted its canonical IID",
                relation_type,
                role,
            )
        })?;
        if !is_canonical_thing_iid(iid) {
            return Err(stored_value_at_role(
                ErrorCode::HYDRATED_PLAYER_IID_INVALID,
                "A provider role player returned a noncanonical IID",
                relation_type,
                role,
            ));
        }
        let label = player.player_type_name.as_deref().ok_or_else(|| {
            stored_value_at_role(
                ErrorCode::HYDRATED_PLAYER_TYPE_MISSING,
                "A provider role player omitted its exact concrete type",
                relation_type,
                role,
            )
        })?;
        let candidates = self
            .installed
            .projection()
            .models()
            .values()
            .filter(|candidate| {
                candidate.id().label().as_str() == label
                    && matches!(candidate.id().kind(), TypeKind::Entity | TypeKind::Relation)
                    && !candidate.declaration().is_abstract()
                    && candidate.declaration().is_constructible()
                    && read_role.players().iter().any(|allowed| {
                        is_same_or_subtype(self.installed, candidate.id(), allowed.id())
                    })
                    && token_players
                        .iter()
                        .any(|allowed| is_same_or_subtype(self.installed, candidate.id(), allowed))
            })
            .map(ModelProjection::id)
            .collect::<Vec<_>>();
        let [player_type] = candidates.as_slice() else {
            return Err(stored_value_at_role(
                if candidates.is_empty() {
                    ErrorCode::HYDRATED_ROLE_PLAYER_NOT_ACCEPTED
                } else {
                    ErrorCode::PROJECTED_PLAYER_TYPE_AMBIGUOUS
                },
                if candidates.is_empty() {
                    "The provider role player type is outside the projected role domain"
                } else {
                    "The provider role player label does not select one projected type"
                },
                relation_type,
                role,
            ));
        };
        let form = ProjectedRolePlayer::form_for_read_role(self.installed, read_role, player_type)
            .map_err(provider_integrity)?;
        let attributes = self
            .installed
            .role_player_attributes(player_type, &player.attributes)
            .map_err(|error| {
                let diagnostic = at_type(
                    lower_orm_error(&error, SdkProviderOperation::Read),
                    relation_type,
                );
                append_path(
                    diagnostic,
                    [
                        SdkDiagnosticPathSegment::Role(role.clone()),
                        SdkDiagnosticPathSegment::Index(u64::try_from(index).unwrap_or(u64::MAX)),
                        SdkDiagnosticPathSegment::Type((*player_type).clone()),
                    ],
                )
            })?;
        let player_model = self.model_integrity(player_type)?;
        let fields = if form == ProjectedModelForm::Complete {
            self.project_fields(player_type, &attributes)?
        } else {
            Vec::new()
        };
        let keys = if form == ProjectedModelForm::Complete {
            fields
                .iter()
                .flat_map(|(field, values)| {
                    values
                        .iter()
                        .cloned()
                        .map(move |value| (field.clone(), value))
                })
                .filter(|(field, _)| player_model.reference_read().key_fields().contains(field))
                .collect()
        } else {
            self.project_reference_keys(player_type, player_model, &attributes)?
        };
        let reference = ProjectedReference::try_new_for_database(
            self.installed,
            (*player_type).clone(),
            Some(iid.to_ascii_lowercase()),
            keys,
            identity.clone(),
        )
        .map_err(provider_integrity)?;
        match form {
            ProjectedModelForm::Complete => ProjectedRolePlayer::try_new_complete_for_hydration(
                self.installed,
                read_role,
                reference,
                fields,
            ),
            ProjectedModelForm::Reference => ProjectedRolePlayer::try_new_reference_for_hydration(
                self.installed,
                read_role,
                reference,
            ),
        }
        .map_err(provider_integrity)
    }

    fn project_reference_keys(
        &self,
        player_type: &TypeId,
        model: &ModelProjection,
        attributes: &DynamicAttributeMap,
    ) -> std::result::Result<Vec<(OwnsFactId, ProjectedAttributeValue)>, SdkExecutionDiagnostic>
    {
        let mut keys = Vec::new();
        keys.try_reserve_exact(model.reference_read().key_fields().len())
            .map_err(|_| allocation_failure())?;
        for field in model.reference_read().key_fields() {
            let values = attributes
                .iter()
                .filter(|(label, _)| label == field.attribute().label().as_str())
                .map(|(_, value)| value)
                .collect::<Vec<_>>();
            match values.as_slice() {
                [value] => keys.push((
                    field.clone(),
                    ProjectedAttributeValue::try_from_hydrated_attribute_value(
                        self.installed,
                        attribute_type(field),
                        value,
                    )
                    .map_err(provider_integrity)?,
                )),
                [] => {
                    return Err(stored_value_at_field(
                        ErrorCode::HYDRATED_REFERENCE_KEY_MISMATCH,
                        "The provider role player omitted a projected reference key",
                        player_type,
                        field,
                    ));
                }
                _ => {
                    return Err(stored_value_at_field(
                        ErrorCode::DUPLICATE_REFERENCE_KEY,
                        "The provider role player repeated a projected reference key",
                        player_type,
                        field,
                    ));
                }
            }
        }
        Ok(keys)
    }

    fn model_integrity(
        &self,
        type_id: &TypeId,
    ) -> std::result::Result<&ModelProjection, SdkExecutionDiagnostic> {
        self.installed
            .projection()
            .models()
            .get(type_id)
            .ok_or_else(|| {
                stored_value_at_type(
                    ErrorCode::RUNTIME_PROJECTION_MISMATCH,
                    "Provider hydration refers to a model outside the installed projection",
                    type_id,
                )
            })
    }
}

fn preflight_statement_complexity(source: &str) -> std::result::Result<(), SdkExecutionDiagnostic> {
    // These are intentionally conservative source-level upper bounds. Every
    // emitted variable occurrence, block and pipeline keyword is counted, so
    // generated delete/distinct/try/reduce stages and nested hydration can
    // never be omitted by a hand-maintained schema formula.
    let variables =
        u64::try_from(source.bytes().filter(|byte| *byte == b'$').count()).unwrap_or(u64::MAX);
    let branches =
        u64::try_from(source.bytes().filter(|byte| *byte == b'{').count()).unwrap_or(u64::MAX);
    let stages = u64::try_from(
        source
            .split(|character: char| !character.is_ascii_alphabetic())
            .filter(|token| {
                matches!(
                    *token,
                    "given"
                        | "match"
                        | "try"
                        | "insert"
                        | "put"
                        | "delete"
                        | "select"
                        | "distinct"
                        | "reduce"
                        | "fetch"
                )
            })
            .count(),
    )
    .unwrap_or(u64::MAX);
    for (dimension, actual) in [
        ("variables", variables),
        ("branches", branches),
        ("stages", stages),
    ] {
        if actual > COMPILER_CARDINALITY_MAX {
            return Err(resource_limit(
                ErrorCode::PROJECTED_BATCH_COMPILATION_COMPLEXITY_LIMIT,
                "Projected batch schema routing exceeds the provider compiler cardinality",
                dimension,
                actual,
                COMPILER_CARDINALITY_MAX,
            ));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn preflight_transport_bytes(
    prepared: &PreparedProjectedBatchInvocation<'_>,
    model: &ModelProjection,
    rows: &[(usize, &ProjectedBatchRow)],
    fields: &[FieldRoute],
    roles: &[RoleRoute],
    references: &[RoleReference<'_>],
    attach: bool,
) -> std::result::Result<u64, SdkExecutionDiagnostic> {
    let mut total = 0_u64;
    let mutation_rows = preflight_mutation_rows(prepared.batch().operation(), rows, model)?;
    total = checked_add_u64(total, given_rows_bytes(&mutation_rows)?)?;
    if attach {
        let attach_rows = preflight_attach_rows(rows, fields, roles, references)?;
        total = checked_add_u64(total, given_rows_bytes(&attach_rows)?)?;
    }
    Ok(total)
}

fn preflight_mutation_rows(
    operation: ProjectedBatchOperation,
    rows: &[(usize, &ProjectedBatchRow)],
    model: &ModelProjection,
) -> std::result::Result<GivenRowsSpec, SdkExecutionDiagnostic> {
    let key_fields = if operation == ProjectedBatchOperation::Put {
        model.reference_read().key_fields()
    } else {
        &[]
    };
    let mut variables = vec!["ordinal".to_owned()];
    match operation {
        ProjectedBatchOperation::Update | ProjectedBatchOperation::Delete => {
            variables.push("target-iid".to_owned())
        }
        ProjectedBatchOperation::Put => {
            variables.extend((0..key_fields.len()).map(|index| format!("put-key-{index}")));
        }
        ProjectedBatchOperation::Insert => {}
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(rows.len())
        .map_err(|_| allocation_failure())?;
    for (ordinal, row) in rows {
        let mut values = vec![ordinal_value(*ordinal)?];
        match operation {
            ProjectedBatchOperation::Update | ProjectedBatchOperation::Delete => values.push(
                GivenValue::String(row_iid(row).expect("identity row").to_ascii_lowercase()),
            ),
            ProjectedBatchOperation::Put => {
                let create = row_create(row).expect("put create");
                for field in key_fields {
                    values.push(given_from_canonical(
                        create.fields()[field][0].value().clone(),
                    )?);
                }
            }
            ProjectedBatchOperation::Insert => {}
        }
        output.push(values);
    }
    Ok(GivenRowsSpec {
        variables,
        rows: output,
    })
}

fn preflight_attach_rows(
    rows: &[(usize, &ProjectedBatchRow)],
    fields: &[FieldRoute],
    roles: &[RoleRoute],
    references: &[RoleReference<'_>],
) -> std::result::Result<GivenRowsSpec, SdkExecutionDiagnostic> {
    let mut variables = vec!["ordinal".to_owned(), "target-iid".to_owned()];
    variables.extend(fields.iter().map(|route| route.variable.clone()));
    variables.extend(roles.iter().map(|route| route.variable.clone()));
    let width = variables.len();
    let max_iid = format!("0x{}", "0".repeat(MAX_PROVIDER_IID_BYTES as usize - 2));
    let field_columns = fields
        .iter()
        .enumerate()
        .map(|(index, route)| (route.field.clone(), index + 2))
        .collect::<BTreeMap<_, _>>();
    let mut output = Vec::new();
    let mut reference_index = 0_usize;
    for (ordinal, row) in rows {
        let create = row_create(row).expect("non-delete attach row");
        let mut emitted = false;
        for (field, values) in create
            .fields()
            .iter()
            .filter(|(_, values)| !values.is_empty())
        {
            let column = *field_columns
                .get(field)
                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
            for value in values {
                let mut event = empty_event(width, *ordinal, Some(&max_iid))?;
                event[column] = given_from_canonical(value.value().clone())?;
                output.push(event);
                emitted = true;
            }
        }
        for players in create.roles().values() {
            for _ in players {
                let prepared_reference = references
                    .get(reference_index)
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                let column = roles
                    .iter()
                    .position(|route| route.key.role == prepared_reference.role)
                    .map(|index| index + 2 + fields.len())
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                let mut event = empty_event(width, *ordinal, Some(&max_iid))?;
                event[column] = GivenValue::String(max_iid.clone());
                output.push(event);
                reference_index += 1;
                emitted = true;
            }
        }
        if !emitted {
            output.push(empty_event(width, *ordinal, Some(&max_iid))?);
        }
    }
    Ok(GivenRowsSpec {
        variables,
        rows: output,
    })
}

fn source_bytes(source: &str) -> std::result::Result<u64, SdkExecutionDiagnostic> {
    u64::try_from(source.len()).map_err(|_| complexity_overflow())
}

pub(crate) fn native_request_bytes(
    query: &crate::session::staged::StagedQuery,
) -> std::result::Result<u64, SdkExecutionDiagnostic> {
    let rows = query
        .rows
        .as_ref()
        .map(|rows| given_rows_bytes(&rows.rows))
        .transpose()?
        .unwrap_or(0);
    checked_add_u64(source_bytes(&query.typeql)?, rows)
}

pub(crate) fn given_rows_bytes(
    rows: &impl serde::Serialize,
) -> std::result::Result<u64, SdkExecutionDiagnostic> {
    #[derive(Default)]
    struct CountingWriter(u64);

    impl std::io::Write for CountingWriter {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(u64::try_from(buffer.len()).unwrap_or(u64::MAX))
                .ok_or_else(|| std::io::Error::other("encoded GivenRows length overflow"))?;
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut writer = CountingWriter::default();
    serde_json::to_writer(&mut writer, rows)
        .map_err(|_| SdkExecutionDiagnostic::internal_failure())?;
    Ok(writer.0)
}

fn field_typeql_type(
    installed: &InstalledRuntimeProjection,
    field: &OwnsFactId,
) -> std::result::Result<&'static str, SdkExecutionDiagnostic> {
    let attribute = attribute_type(field);
    let tag = installed
        .projection()
        .models()
        .get(&attribute)
        .and_then(|model| model.declaration().value_type())
        .ok_or_else(|| {
            stored_value_at_field(
                ErrorCode::PROJECTED_ATTRIBUTE_DOMAIN_MISSING,
                "A projected ownership has no canonical scalar domain",
                field.owner(),
                field,
            )
        })?;
    Ok(match tag {
        ValueTypeTag::String => "string",
        ValueTypeTag::Long => "integer",
        ValueTypeTag::Double => "double",
        ValueTypeTag::Boolean => "boolean",
        ValueTypeTag::Date => "date",
        ValueTypeTag::DateTime => "datetime",
        ValueTypeTag::DateTimeTz => "datetime-tz",
        ValueTypeTag::Decimal => "decimal",
        ValueTypeTag::Duration => "duration",
    })
}

fn given_from_canonical(
    value: CanonicalValue,
) -> std::result::Result<GivenValue, SdkExecutionDiagnostic> {
    use type_bridge_contract::temporal::TimeZoneDesignator;
    if let Err(error) = type_bridge_schema::validate_provider_temporal_value(&value) {
        return Err(SdkExecutionDiagnostic::new(
            error.code(),
            message("Projected temporal scalar is outside the exact provider transport domain"),
        ));
    }
    Ok(match value {
        CanonicalValue::String(value) => GivenValue::String(value.as_str().to_owned()),
        CanonicalValue::Long(value) => GivenValue::Integer(value),
        CanonicalValue::Double(value) => GivenValue::Double(value.get()),
        CanonicalValue::Boolean(value) => GivenValue::Boolean(value),
        CanonicalValue::Date(value) => GivenValue::Date(value.to_string()),
        CanonicalValue::DateTime(value) => GivenValue::Datetime(value.to_string()),
        CanonicalValue::DateTimeTz(value) => GivenValue::DatetimeTzExact {
            local: value.local().to_string(),
            named_zone: match value.zone() {
                TimeZoneDesignator::Named(name) => Some(name.clone()),
                TimeZoneDesignator::Utc | TimeZoneDesignator::OffsetSeconds(_) => None,
            },
            effective_offset_seconds: value.effective_offset_seconds(),
        },
        CanonicalValue::Decimal(value) => GivenValue::Decimal(value.as_str().to_owned()),
        CanonicalValue::Duration(value) => {
            let (negative, months, days, seconds, nanosecond) = value.components();
            debug_assert!(
                !negative,
                "provider temporal preflight rejects negative duration"
            );
            let months = u32::try_from(months).map_err(|_| {
                SdkExecutionDiagnostic::new(
                    ErrorCode::PROVIDER_DURATION_OUT_OF_RANGE,
                    message(
                        "Projected temporal scalar is outside the exact provider transport domain",
                    ),
                )
            })?;
            let days = u32::try_from(days).map_err(|_| {
                SdkExecutionDiagnostic::new(
                    ErrorCode::PROVIDER_DURATION_OUT_OF_RANGE,
                    message(
                        "Projected temporal scalar is outside the exact provider transport domain",
                    ),
                )
            })?;
            let nanos = seconds
                .checked_mul(1_000_000_000)
                .and_then(|seconds| seconds.checked_add(u64::from(nanosecond)))
                .ok_or_else(|| {
                    SdkExecutionDiagnostic::new(
                        ErrorCode::PROVIDER_DURATION_OUT_OF_RANGE,
                        message("Projected temporal scalar is outside the exact provider transport domain"),
                    )
                })?;
            GivenValue::Duration {
                months,
                days,
                nanos,
            }
        }
    })
}

fn validate_reference_origins(
    rows: &[(usize, &ProjectedBatchRow)],
    expected: &DatabaseExecutionIdentity,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    for (ordinal, row) in rows {
        let Some(create) = row_create(row) else {
            continue;
        };
        for (role, references) in create.roles() {
            for (index, reference) in references.iter().enumerate() {
                if reference
                    .database_identity()
                    .is_some_and(|identity| identity != expected)
                {
                    return Err(append_path(
                        SdkExecutionDiagnostic::new(
                            ErrorCode::REFERENCE_DATABASE_MISMATCH,
                            message(
                                "The projected reference belongs to a different database execution identity",
                            ),
                        ),
                        [
                            SdkDiagnosticPathSegment::Argument(name("rows")),
                            SdkDiagnosticPathSegment::Index(
                                u64::try_from(*ordinal).unwrap_or(u64::MAX),
                            ),
                            SdkDiagnosticPathSegment::Role(role.clone()),
                            SdkDiagnosticPathSegment::Index(
                                u64::try_from(index).unwrap_or(u64::MAX),
                            ),
                            SdkDiagnosticPathSegment::Type(reference.type_id().clone()),
                        ],
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_provider_write_inputs(
    rows: &[(usize, &ProjectedBatchRow)],
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    for (ordinal, row) in rows {
        let Some(create) = row_create(row) else {
            continue;
        };
        validate_provider_create_input(create, *ordinal)?;
    }
    Ok(())
}

pub(crate) fn validate_provider_create_input(
    create: &ProjectedCreate,
    ordinal: usize,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    create.validate_native_write()?;
    for (field, values) in create.fields() {
        for value in values {
            if let Err(error) = type_bridge_schema::validate_provider_temporal_value(value.value())
            {
                return Err(append_path(
                    SdkExecutionDiagnostic::new(
                        error.code(),
                        message(
                            "Projected temporal scalar is outside the exact provider transport domain",
                        ),
                    ),
                    [
                        SdkDiagnosticPathSegment::Argument(name("rows")),
                        SdkDiagnosticPathSegment::Index(u64::try_from(ordinal).unwrap_or(u64::MAX)),
                        SdkDiagnosticPathSegment::Field(field.clone()),
                    ],
                ));
            }
        }
    }
    for (role, references) in create.roles() {
        for (reference_index, reference) in references.iter().enumerate() {
            for (field, value) in reference.keys() {
                if let Err(error) =
                    type_bridge_schema::validate_provider_temporal_value(value.value())
                {
                    return Err(append_path(
                        SdkExecutionDiagnostic::new(
                            error.code(),
                            message(
                                "Projected temporal scalar is outside the exact provider transport domain",
                            ),
                        ),
                        [
                            SdkDiagnosticPathSegment::Argument(name("rows")),
                            SdkDiagnosticPathSegment::Index(
                                u64::try_from(ordinal).unwrap_or(u64::MAX),
                            ),
                            SdkDiagnosticPathSegment::Role(role.clone()),
                            SdkDiagnosticPathSegment::Index(
                                u64::try_from(reference_index).unwrap_or(u64::MAX),
                            ),
                            SdkDiagnosticPathSegment::Type(reference.type_id().clone()),
                            SdkDiagnosticPathSegment::Field(field.clone()),
                        ],
                    ));
                }
            }
        }
    }
    Ok(())
}

fn row_create(row: &ProjectedBatchRow) -> Option<&ProjectedCreate> {
    match row {
        ProjectedBatchRow::Create(create) => Some(create),
        ProjectedBatchRow::Update { replacement, .. } => Some(replacement),
        ProjectedBatchRow::Delete { .. } => None,
    }
}

fn row_iid(row: &ProjectedBatchRow) -> Option<&str> {
    match row {
        ProjectedBatchRow::Update { iid, .. } | ProjectedBatchRow::Delete { iid } => Some(iid),
        ProjectedBatchRow::Create(_) => None,
    }
}

fn ordinal_value(ordinal: usize) -> std::result::Result<GivenValue, SdkExecutionDiagnostic> {
    i64::try_from(ordinal)
        .map(GivenValue::Integer)
        .map_err(|_| complexity_overflow())
}

fn unwrap_scalar(value: &Value) -> &Value {
    value.get("value").unwrap_or(value)
}

fn document_integer(
    document: &Value,
    key: &str,
) -> std::result::Result<i64, SdkExecutionDiagnostic> {
    document
        .as_object()
        .and_then(|object| object.get(key))
        .map(unwrap_scalar)
        .and_then(Value::as_i64)
        .ok_or_else(|| {
            stored_value_diagnostic(
                ErrorCode::PROJECTED_BATCH_ORDINAL_INVALID,
                "Provider evidence omitted a required integer correlation value",
            )
        })
}

fn document_index(
    document: &Value,
    key: &str,
    ceiling: usize,
) -> std::result::Result<usize, SdkExecutionDiagnostic> {
    let value = document_integer(document, key)?;
    let value = usize::try_from(value).map_err(|_| {
        stored_value_diagnostic(
            ErrorCode::PROJECTED_BATCH_ORDINAL_INVALID,
            "Provider evidence returned an out-of-range correlation ordinal",
        )
    })?;
    if value >= ceiling {
        return Err(stored_value_diagnostic(
            ErrorCode::PROJECTED_BATCH_ORDINAL_INVALID,
            "Provider evidence returned an out-of-range correlation ordinal",
        ));
    }
    Ok(value)
}

fn document_string(
    document: &Value,
    key: &str,
) -> std::result::Result<String, SdkExecutionDiagnostic> {
    document
        .as_object()
        .and_then(|object| object.get(key))
        .map(unwrap_scalar)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            stored_value_diagnostic(
                ErrorCode::PROJECTED_BATCH_PROVIDER_VALUE_INVALID,
                "Provider evidence omitted a required scalar string",
            )
        })
}

fn exact_row_identity(
    iid: Option<String>,
    concrete_type: Option<String>,
    type_id: &TypeId,
    requested_iid: &str,
) -> std::result::Result<String, SdkExecutionDiagnostic> {
    let mut iid = iid.ok_or_else(|| {
        stored_value_at_type(
            ErrorCode::HYDRATED_IID_MISSING,
            "The provider row omitted its canonical IID",
            type_id,
        )
    })?;
    if !iid.eq_ignore_ascii_case(requested_iid) || !is_canonical_thing_iid(&iid) {
        return Err(stored_value_at_type(
            ErrorCode::HYDRATED_IID_MISMATCH,
            "The provider row returned a different or noncanonical IID",
            type_id,
        ));
    }
    if concrete_type.as_deref() != Some(type_id.label().as_str()) {
        return Err(stored_value_at_type(
            ErrorCode::HYDRATED_TYPE_MISMATCH,
            "The provider row returned a different exact concrete type",
            type_id,
        ));
    }
    iid.make_ascii_lowercase();
    Ok(iid)
}

fn normalize_scoped_role_labels(
    model: &ModelProjection,
    descriptor: &crate::_descriptor::RelationDescriptor,
    document: &mut Value,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    let Some(players) = document
        .as_object_mut()
        .and_then(|object| object.get_mut("role_players"))
        .and_then(Value::as_array_mut)
    else {
        return Ok(());
    };
    for player in players {
        let Some(role) = player
            .as_object_mut()
            .and_then(|object| {
                if object.contains_key("role") {
                    object.get_mut("role")
                } else {
                    object.get_mut("role_name")
                }
            })
            .and_then(role_label_string_mut)
        else {
            continue;
        };
        let Some((scope, local)) = role.rsplit_once(':') else {
            continue;
        };
        let projected_matches = model
            .query_tokens()
            .roles()
            .keys()
            .filter(|candidate| {
                candidate.declaring_relation().as_str() == scope
                    && candidate.label().as_str() == local
            })
            .count();
        let descriptor_matches = descriptor
            .roles
            .iter()
            .filter(|candidate| candidate.role_name == local)
            .count();
        if projected_matches != 1 || descriptor_matches != 1 {
            return Err(stored_value_at_type(
                ErrorCode::PROVIDER_HYDRATION_FAILED,
                "Provider relation evidence returned an unknown scoped role",
                model.id(),
            ));
        }
        role.drain(..=scope.len());
    }
    Ok(())
}

fn role_label_string_mut(value: &mut Value) -> Option<&mut String> {
    match value {
        Value::String(value) => Some(value),
        Value::Object(object) => object.get_mut("value").and_then(role_label_string_mut),
        _ => None,
    }
}

fn first_player_duplicate(players: &[&DynamicRolePlayer]) -> Option<(usize, usize)> {
    let mut earliest = None;
    for (index, player) in players.iter().enumerate() {
        let (Some(type_name), Some(iid)) = (
            player.player_type_name.as_deref(),
            player.player_iid.as_deref(),
        ) else {
            continue;
        };
        if let Some(first) = players[..index].iter().position(|candidate| {
            candidate.player_type_name.as_deref() == Some(type_name)
                && candidate
                    .player_iid
                    .as_deref()
                    .is_some_and(|candidate_iid| candidate_iid.eq_ignore_ascii_case(iid))
        }) {
            let candidate = (first.min(index), first.max(index));
            if earliest.is_none_or(|current: (usize, usize)| {
                (candidate.1, candidate.0) < (current.1, current.0)
            }) {
                earliest = Some(candidate);
            }
        }
    }
    earliest
}

fn is_same_or_subtype(
    installed: &InstalledRuntimeProjection,
    candidate: &TypeId,
    ancestor: &TypeId,
) -> bool {
    let mut current = Some(candidate);
    let mut visited = BTreeSet::new();
    while let Some(type_id) = current {
        if type_id == ancestor {
            return true;
        }
        if !visited.insert(type_id) {
            return false;
        }
        current = installed
            .projection()
            .models()
            .get(type_id)
            .and_then(|model| model.declaration().parent());
    }
    false
}

fn attribute_type(field: &OwnsFactId) -> TypeId {
    TypeId::new(TypeKind::Attribute, field.attribute().label().as_str())
        .expect("validated ownership contains a canonical attribute label")
}

fn runtime_projection_error(error: OrmError, type_id: &TypeId) -> SdkExecutionDiagnostic {
    at_type(lower_orm_error(&error, SdkProviderOperation::Read), type_id)
}

fn provider_integrity(diagnostic: SdkExecutionDiagnostic) -> SdkExecutionDiagnostic {
    diagnostic.stored_value()
}

fn message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("executor diagnostic message is canonical")
}

fn name(value: impl Into<String>) -> SdkDiagnosticName {
    SdkDiagnosticName::new(value).expect("executor diagnostic name is canonical")
}

fn append_path(
    mut diagnostic: SdkExecutionDiagnostic,
    path: impl IntoIterator<Item = SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    for segment in path {
        diagnostic = diagnostic
            .try_at(segment)
            .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure());
    }
    diagnostic
}

fn at_type(diagnostic: SdkExecutionDiagnostic, type_id: &TypeId) -> SdkExecutionDiagnostic {
    append_path(
        diagnostic,
        [SdkDiagnosticPathSegment::Type(type_id.clone())],
    )
}

pub(crate) fn diagnostic_at_type(
    code_value: ErrorCode,
    message_value: &'static str,
    type_id: &TypeId,
) -> SdkExecutionDiagnostic {
    at_type(
        SdkExecutionDiagnostic::new(code_value, message(message_value)),
        type_id,
    )
}

fn stored_value_diagnostic(
    code_value: ErrorCode,
    message_value: &'static str,
) -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(code_value, message(message_value)).stored_value()
}

fn stored_value_at_type(
    code_value: ErrorCode,
    message_value: &'static str,
    type_id: &TypeId,
) -> SdkExecutionDiagnostic {
    at_type(stored_value_diagnostic(code_value, message_value), type_id)
}

fn stored_value_at_field(
    code_value: ErrorCode,
    message_value: &'static str,
    type_id: &TypeId,
    field: &OwnsFactId,
) -> SdkExecutionDiagnostic {
    append_path(
        stored_value_diagnostic(code_value, message_value),
        [
            SdkDiagnosticPathSegment::Type(type_id.clone()),
            SdkDiagnosticPathSegment::Field(field.clone()),
        ],
    )
}

fn stored_value_at_role(
    code_value: ErrorCode,
    message_value: &'static str,
    type_id: &TypeId,
    role: &RoleId,
) -> SdkExecutionDiagnostic {
    append_path(
        stored_value_diagnostic(code_value, message_value),
        [
            SdkDiagnosticPathSegment::Type(type_id.clone()),
            SdkDiagnosticPathSegment::Role(role.clone()),
        ],
    )
}

fn stored_value_at_role_with_indices(
    code_value: ErrorCode,
    message_value: &'static str,
    type_id: &TypeId,
    role: &RoleId,
    first: usize,
    duplicate: usize,
) -> SdkExecutionDiagnostic {
    append_path(
        stored_value_at_role(code_value, message_value, type_id, role),
        [SdkDiagnosticPathSegment::Index(
            u64::try_from(duplicate).unwrap_or(u64::MAX),
        )],
    )
    .try_with_detail(
        name("first_conflicting_index"),
        SdkDiagnosticDetailValue::Count(u64::try_from(first).unwrap_or(u64::MAX)),
    )
    .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
}

pub(crate) fn stored_value_at_row(
    code_value: ErrorCode,
    message_value: &'static str,
    type_id: &TypeId,
    ordinal: usize,
) -> SdkExecutionDiagnostic {
    append_path(
        stored_value_diagnostic(code_value, message_value),
        [
            SdkDiagnosticPathSegment::Argument(name("rows")),
            SdkDiagnosticPathSegment::Index(u64::try_from(ordinal).unwrap_or(u64::MAX)),
            SdkDiagnosticPathSegment::Type(type_id.clone()),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn stored_value_at_reference(
    code_value: ErrorCode,
    message_value: &'static str,
    relation_type: &TypeId,
    role: &RoleId,
    owner_ordinal: usize,
    reference_ordinal: usize,
    player_type: &TypeId,
) -> SdkExecutionDiagnostic {
    append_path(
        stored_value_diagnostic(code_value, message_value),
        [
            SdkDiagnosticPathSegment::Argument(name("rows")),
            SdkDiagnosticPathSegment::Index(u64::try_from(owner_ordinal).unwrap_or(u64::MAX)),
            SdkDiagnosticPathSegment::Type(relation_type.clone()),
            SdkDiagnosticPathSegment::Role(role.clone()),
            SdkDiagnosticPathSegment::Index(u64::try_from(reference_ordinal).unwrap_or(u64::MAX)),
            SdkDiagnosticPathSegment::Type(player_type.clone()),
        ],
    )
}

pub(crate) fn resource_limit(
    code_value: ErrorCode,
    message_value: &'static str,
    dimension: &'static str,
    actual: u64,
    maximum: u64,
) -> SdkExecutionDiagnostic {
    let diagnostic = append_path(
        SdkExecutionDiagnostic::new(code_value, message(message_value)),
        [
            SdkDiagnosticPathSegment::Argument(name("limits")),
            SdkDiagnosticPathSegment::Argument(name(dimension)),
        ],
    );
    if type_bridge_contract::execution_limits::message(diagnostic.code().as_str()).is_some() {
        return type_bridge_contract::execution_limits::with_measurement(
            diagnostic,
            type_bridge_contract::execution_limits::scope::BATCH_EXECUTION,
            actual,
            maximum,
        );
    }
    if code_value == type_bridge_contract::error_code::ErrorCode::STATEMENT_SIZE_LIMIT {
        let value = if dimension == "plan_bytes" {
            SdkDiagnosticDetailValue::ByteCount
        } else {
            SdkDiagnosticDetailValue::Count
        };
        return diagnostic
            .try_with_detail(
                name("scope"),
                SdkDiagnosticDetailValue::QueryIdentity(
                    type_bridge_contract::sdk_diagnostic::SdkQueryDiagnosticIdentity::new(
                        type_bridge_contract::execution_limits::scope::STATEMENT_SPLIT,
                    )
                    .expect("static scope"),
                ),
            )
            .and_then(|d| d.try_with_detail(name("actual"), value(actual)))
            .and_then(|d| d.try_with_detail(name("maximum"), value(maximum)))
            .expect("bounded statement split measurement");
    }
    if dimension == "bytes" {
        diagnostic
            .try_with_detail(
                name("actual_bytes"),
                SdkDiagnosticDetailValue::ByteCount(actual),
            )
            .and_then(|diagnostic| {
                diagnostic.try_with_detail(
                    name("maximum_bytes"),
                    SdkDiagnosticDetailValue::ByteCount(maximum),
                )
            })
            .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
    } else {
        diagnostic
            .try_with_detail(name("actual"), SdkDiagnosticDetailValue::Count(actual))
            .and_then(|diagnostic| {
                diagnostic
                    .try_with_detail(name("maximum"), SdkDiagnosticDetailValue::Count(maximum))
            })
            .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
    }
}

fn allocation_failure() -> SdkExecutionDiagnostic {
    resource_limit(
        ErrorCode::PROJECTED_BATCH_ALLOCATION_FAILED,
        "Projected batch executor could not reserve bounded owned storage",
        "bytes",
        u64::MAX,
        u64::MAX,
    )
}

fn complexity_overflow() -> SdkExecutionDiagnostic {
    resource_limit(
        ErrorCode::PROJECTED_BATCH_COMPILATION_COMPLEXITY_LIMIT,
        "Projected batch compiler complexity accounting overflowed",
        "variables",
        u64::MAX,
        COMPILER_CARDINALITY_MAX,
    )
}

fn checked_add_u64(left: u64, right: u64) -> std::result::Result<u64, SdkExecutionDiagnostic> {
    left.checked_add(right).ok_or_else(complexity_overflow)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use type_bridge_contract::error_code::ErrorCategory;

    use serde_json::json;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::AttributeId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::schema::DocumentId;
    use type_bridge_contract::value::CanonicalString;
    use type_bridge_core_lib::version::Version;
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

    use super::*;
    use crate::session::backend::{
        AnswerCancellation, BoxFuture, DriverBackend, QueryResult, TransactionOps,
    };

    #[derive(Default)]
    struct AllocationState {
        echo_failure: bool,
        opens: usize,
        answers: VecDeque<Vec<Value>>,
        statements: Vec<String>,
        calls: usize,
        commits: usize,
        rollbacks: usize,
    }

    struct AllocationBackend {
        state: Arc<Mutex<AllocationState>>,
    }

    impl DriverBackend for AllocationBackend {
        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            Box::pin(async move {
                self.state.lock().unwrap().opens += 1;
                Ok(Box::new(AllocationTransaction {
                    state: Arc::clone(&self.state),
                }) as Box<dyn TransactionOps>)
            })
        }

        fn is_open(&self) -> bool {
            true
        }

        fn server_version(&self) -> Option<Version> {
            Some(Version::new(3, 13, 6))
        }

        fn supports_given_rows(&self) -> bool {
            true
        }
    }

    #[test]
    fn conditional_proof_requests_and_replies_share_one_byte_ceiling() {
        let mut query = crate::session::staged::StagedQuery::new("proof", false);
        let rows = vec![vec![GivenValue::Integer(7)]];
        let row_bytes = serde_json::to_vec(&rows).unwrap().len() as u64;
        query.rows = Some(GivenRowsSpec {
            variables: vec!["key".into()],
            rows,
        });
        let limits = QueryExecutionResourceLimits {
            bytes: 21 + 2 * row_bytes,
            ..Default::default()
        };
        let mut ledger = ExecutionLedger::new(limits, 4);
        ledger.admit_additional_statements(2, limits).unwrap();
        let first = ledger
            .proof_answer_limits(&query, Default::default())
            .unwrap();
        assert_eq!(first.answer.max_bytes, 12 + row_bytes);
        ledger
            .record_reply(BoundedAnswerStats {
                response_bytes: 7,
                processed_items: 1,
                ..Default::default()
            })
            .unwrap();
        let second = ledger
            .proof_answer_limits(&query, Default::default())
            .unwrap();
        assert_eq!(second.answer.max_bytes, 0);
        assert_eq!(second.answer.max_items, limits.items - 1);
        assert_eq!(
            ledger
                .record_reply(BoundedAnswerStats {
                    response_bytes: 1,
                    ..Default::default()
                })
                .unwrap_err()
                .code()
                .as_str(),
            type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT.as_str()
        );
        assert_eq!(
            ledger
                .proof_answer_limits(&query, Default::default())
                .unwrap_err()
                .code()
                .as_str(),
            type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT.as_str()
        );
    }

    pub(super) fn allocation_database(name: &str) -> Database {
        Database::with_backend(
            Box::new(AllocationBackend {
                state: Arc::new(Mutex::new(AllocationState::default())),
            }),
            name,
        )
    }

    struct AllocationTransaction {
        state: Arc<Mutex<AllocationState>>,
    }

    impl AllocationTransaction {
        fn fixture_answer(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            let answer = {
                let mut state = self.state.lock().unwrap();
                state.calls += 1;
                state.statements.push(typeql.to_owned());
                if state.echo_failure {
                    let message = format!("private-provider-marker {typeql} 0x20 0x10");
                    return Box::pin(async move { Err(OrmError::QueryExecution(message)) });
                }
                state.answers.pop_front().expect("unexpected provider call")
            };
            let items = answer
                .into_iter()
                .map(|document| crate::native_batch_fixture::item(typeql, document))
                .collect::<Vec<_>>();
            let fetched = typeql.contains("fetch");
            Box::pin(async move {
                Ok(if fetched {
                    QueryResult::Documents(
                        items
                            .into_iter()
                            .map(|item| {
                                if let crate::session::backend::AnswerItem::Document(value) = item {
                                    value
                                } else {
                                    panic!("document")
                                }
                            })
                            .collect(),
                    )
                } else {
                    QueryResult::Rows(
                        items
                            .into_iter()
                            .map(|item| {
                                if let crate::session::backend::AnswerItem::Row(value) = item {
                                    value
                                } else {
                                    panic!("row")
                                }
                            })
                            .collect(),
                    )
                })
            })
        }
    }

    impl TransactionOps for AllocationTransaction {
        fn supports_given_rows(&self) -> bool {
            true
        }

        fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            assert!(typeql.contains(" iid 0x"), "unexpected row-free statement");
            self.fixture_answer(typeql)
        }

        fn query_with_rows(
            &mut self,
            typeql: &str,
            _rows: GivenRowsSpec,
        ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            self.fixture_answer(typeql)
        }

        fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            self.state.lock().unwrap().commits += 1;
            Box::pin(async { Ok(()) })
        }

        fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            self.state.lock().unwrap().rollbacks += 1;
            Box::pin(async { Ok(()) })
        }

        fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }
    }

    pub(super) fn allocation_installed() -> InstalledRuntimeProjection {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("batch-executor-allocation.yaml").unwrap(),
            r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
relations:
  membership:
    owns:
      identifier: { key: true }
    relates:
      member: { card: { min: 0, max: 4 } }
plays:
  person:
    membership: [member]
"#,
        )])
        .unwrap();
        let resolved = resolve(
            &normalize_documents(&documents).unwrap(),
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Python,
                &ProjectionConfig::python(),
                &[ProjectionHandler::python_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap()
    }

    pub(super) fn allocation_value(
        installed: &InstalledRuntimeProjection,
        value: &str,
    ) -> ProjectedAttributeValue {
        ProjectedAttributeValue::try_new(
            installed,
            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
            CanonicalValue::String(CanonicalString::new(value).unwrap()),
        )
        .unwrap()
    }

    pub(super) fn allocation_create(
        installed: &InstalledRuntimeProjection,
        kind: TypeKind,
    ) -> ProjectedCreate {
        let type_id = TypeId::new(
            kind,
            if kind == TypeKind::Entity {
                "person"
            } else {
                "membership"
            },
        )
        .unwrap();
        let fields = vec![(
            OwnsFactId::new(type_id.clone(), AttributeId::new("identifier").unwrap()).unwrap(),
            vec![allocation_value(installed, "key")],
        )];
        let roles = if kind == TypeKind::Relation {
            vec![(
                RoleId::new("membership", "member").unwrap(),
                vec![
                    ProjectedReference::try_new(
                        installed,
                        TypeId::new(TypeKind::Entity, "person").unwrap(),
                        Some("0x10".to_owned()),
                        vec![],
                    )
                    .unwrap(),
                ],
            )]
        } else {
            vec![]
        };
        ProjectedCreate::try_new(installed, type_id, fields, roles).unwrap()
    }

    fn allocation_answers(kind: TypeKind) -> VecDeque<Vec<Value>> {
        let mut answers = VecDeque::new();
        answers.push_back(vec![json!({
            "ordinal": 0,
            "_iid": if kind == TypeKind::Entity { "0x20" } else { "0x30" },
            "_type": if kind == TypeKind::Entity { "person" } else { "membership" },
            "attributes": {"identifier": "key"},
            "role_players": []
        })]);
        answers
    }

    #[test]
    fn single_write_hydration_keeps_all_unique_roots_in_provider_order() {
        let installed = allocation_installed();
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for count in 0..=2 {
                let mut input = allocation_create(&installed, kind);
                if kind == TypeKind::Relation {
                    let role = RoleId::new("membership", "member").unwrap();
                    let players = input.roles().get(&role).unwrap();
                    input = ProjectedCreate::try_new(
                        &installed,
                        input.type_id().clone(),
                        input
                            .fields()
                            .iter()
                            .map(|(field, values)| (field.clone(), values.clone()))
                            .collect(),
                        vec![(role, vec![players[0].clone(), players[0].clone()])],
                    )
                    .unwrap();
                }
                let model = input.type_id().clone();
                let control = ProjectedBatchInvocationControl::capture(
                    QueryExecutionResourceLimits::default(),
                    AnswerCancellation::default(),
                );
                let batch = crate::ProjectedCrudExecutor::new(&installed)
                    .single_controlled_write_batch(
                        &model,
                        ProjectedBatchOperation::Insert,
                        ProjectedBatchRow::Create(input),
                        &control,
                    )
                    .unwrap();
                let prepared =
                    PreparedProjectedBatchInvocation::try_new(&installed, &batch, control).unwrap();
                let identity = DatabaseExecutionIdentity::isolated("single-hydration");
                let plan =
                    BatchPlan::compile(&installed, &prepared, &identity, false, None).unwrap();
                assert!(plan.single_input);
                let executor = ProjectedBatchExecutor::new(&installed);
                let mut consumer = HydrationConsumer::new(&executor, &plan, &identity).unwrap();
                consumer.targets.push(String::new());
                let expected = ["0x22", "0x20"];
                for iid in expected.iter().take(count) {
                    let mut document = json!({
                        "ordinal": 0,
                        "_iid": iid,
                        "_type": model.label().as_str(),
                        "attributes": {"identifier": "key"},
                        "_role_0_iid": "0x10",
                        "_role_0_type": "person",
                        "_role_0_attributes": {"identifier": "key"}
                    });
                    if kind == TypeKind::Entity {
                        document
                            .as_object_mut()
                            .unwrap()
                            .retain(|key, _| !key.starts_with("_role_"));
                    }
                    consumer.accept_document(document.clone()).unwrap();
                    consumer.accept_document(document).unwrap();
                }
                let roots = consumer.finish().unwrap();
                assert_eq!(
                    roots
                        .items()
                        .iter()
                        .map(ProjectedThing::iid)
                        .collect::<Vec<_>>(),
                    expected[..count]
                );
                for thing in roots.items() {
                    validate_written_role_identities(&installed, &plan, thing, 0, None).unwrap();
                }
            }
        }
    }

    #[test]
    fn public_batch_explanation_never_opens_the_provider() {
        let installed = allocation_installed();
        let create = allocation_create(&installed, TypeKind::Entity);
        let batch = ProjectedBatch::try_new(
            &installed,
            create.type_id().clone(),
            ProjectedBatchOperation::Insert,
            vec![ProjectedBatchRow::Create(create)],
        )
        .unwrap();
        let state = Arc::new(Mutex::new(AllocationState::default()));
        let database = Database::with_backend(
            Box::new(AllocationBackend {
                state: Arc::clone(&state),
            }),
            "explain-no-io",
        );
        let explanation = ProjectedBatchExecutor::new(&installed)
            .explain_on_target(
                crate::QueryTarget::Database(&database),
                &batch,
                ProjectedBatchInvocationControl::capture(Default::default(), Default::default()),
            )
            .unwrap();
        assert!(!explanation.steps.is_empty());
        let state = state.lock().unwrap();
        assert_eq!(
            (state.opens, state.calls, state.commits, state.rollbacks),
            (0, 0, 0, 0)
        );
    }

    fn explained_successful_statements(
        steps: &[crate::execution_program::ExplainedStep],
    ) -> Vec<String> {
        use crate::execution_program::ExplainedStep;
        steps
            .iter()
            .flat_map(|step| match step {
                ExplainedStep::Bound { plan, .. }
                | ExplainedStep::ProviderStatement { plan, .. } => plan.statements.clone(),
                ExplainedStep::Scope { steps } => explained_successful_statements(steps),
                ExplainedStep::Guard { step, .. } => {
                    explained_successful_statements(std::slice::from_ref(step.as_ref()))
                }
                ExplainedStep::Conditional {
                    condition,
                    when_false,
                    ..
                } if condition["kind"] == "missing_update_output_ordinals"
                    || condition["kind"] == "empty_mutation_documents" =>
                {
                    explained_successful_statements(when_false)
                }
                step => panic!("expected a statically bound CRUD body: {step:?}"),
            })
            .collect()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn native_crud_explanations_equal_recorded_provider_statements() {
        let installed = allocation_installed();
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for operation in [
                ProjectedBatchOperation::Insert,
                ProjectedBatchOperation::Put,
                ProjectedBatchOperation::Update,
                ProjectedBatchOperation::Delete,
            ] {
                let input = allocation_create(&installed, kind);
                let model = input.type_id().clone();
                let row = match operation {
                    ProjectedBatchOperation::Insert | ProjectedBatchOperation::Put => {
                        ProjectedBatchRow::Create(input)
                    }
                    ProjectedBatchOperation::Update => ProjectedBatchRow::Update {
                        iid: "0x20".into(),
                        replacement: input,
                    },
                    ProjectedBatchOperation::Delete => {
                        ProjectedBatchRow::Delete { iid: "0x20".into() }
                    }
                };
                let batch =
                    ProjectedBatch::try_new(&installed, model.clone(), operation, vec![row])
                        .unwrap();
                let mut document = json!({"ordinal":0,"_iid":"0x20","_type":model.label().as_str(),"attributes":{"identifier":"key"}});
                if kind == TypeKind::Relation {
                    document["_role_0_players"] =
                        json!([{"_iid":"0x10","_type":"person","attributes":{"identifier":"key"}}]);
                }
                let state = Arc::new(Mutex::new(AllocationState {
                    answers: VecDeque::from([vec![document]]),
                    ..Default::default()
                }));
                let database = Database::with_backend(
                    Box::new(AllocationBackend {
                        state: Arc::clone(&state),
                    }),
                    "crud-explain-recording",
                );
                let executor = ProjectedBatchExecutor::new(&installed);
                let control = || {
                    ProjectedBatchInvocationControl::capture(Default::default(), Default::default())
                };
                let (events, dispatch) = crate::debug::capture_events();
                let explanation = tracing::dispatcher::with_default(&dispatch, || {
                    executor
                        .explain_on_target(
                            crate::QueryTarget::Database(&database),
                            &batch,
                            control(),
                        )
                        .unwrap()
                });
                assert!(
                    events.lock().unwrap().is_empty(),
                    "inspection must be silent"
                );
                assert_eq!(state.lock().unwrap().opens, 0);
                let expected = explained_successful_statements(&explanation.steps);
                let prepared =
                    PreparedProjectedBatchInvocation::try_new(&installed, &batch, control())
                        .unwrap();
                let compiled = BatchPlan::compile(
                    &installed,
                    &prepared,
                    &database.execution_identity(),
                    false,
                    None,
                )
                .unwrap();
                let plans = if let Some((program, _)) = &compiled.write_program {
                    program
                        .staged_entries(&compiled.authority)
                        .unwrap()
                        .unwrap()
                        .iter()
                        .map(|entry| entry.bound_plan(compiled.authority.declared()).unwrap())
                        .collect::<Vec<_>>()
                } else {
                    vec![
                        compiled
                            .native_delete(compiled.delete_rows().unwrap())
                            .unwrap()
                            .local()
                            .clone(),
                    ]
                };
                let queries = plans
                    .iter()
                    .map(|plan| {
                        crate::query_plan_exec::prepare_statement(
                            plan,
                            database.lower_options(),
                            false,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>();
                let wire = queries
                    .iter()
                    .map(|query| query.typeql.clone())
                    .collect::<Vec<_>>();
                let redacted = queries
                    .iter()
                    .map(|query| {
                        query
                            .redacted_typeql
                            .clone()
                            .expect("prepared statement display")
                    })
                    .collect::<Vec<_>>();
                assert_eq!(expected, redacted);
                use tracing::instrument::WithSubscriber;
                executor
                    .execute(&database, &batch, control())
                    .with_subscriber(dispatch)
                    .await
                    .unwrap_or_else(|error| panic!("{kind:?}/{operation:?}: {error:?}"));
                let failed = Database::with_backend(
                    Box::new(AllocationBackend {
                        state: Arc::new(Mutex::new(AllocationState {
                            echo_failure: true,
                            ..Default::default()
                        })),
                    }),
                    "crud-error-inspection",
                );
                let (failed_events, failure_dispatch) = crate::debug::capture_events();
                let error = executor
                    .execute(&failed, &batch, control())
                    .with_subscriber(failure_dispatch)
                    .await
                    .unwrap_err();
                let events_text = format!("{:?}", failed_events.lock().unwrap());
                assert!(events_text.contains("type_bridge.io.provider.statement"));
                let failure = format!("{error:?} {error}");
                for marker in ["0x20", "0x10", "private-provider-marker"] {
                    assert!(
                        !failure.contains(marker) && !events_text.contains(marker),
                        "{kind:?}/{operation:?} leaked {marker}"
                    );
                }
                let state = state.lock().unwrap();
                assert_eq!(wire, state.statements, "{kind:?}/{operation:?}");
                let events = events.lock().unwrap();
                let statements = events
                    .iter()
                    .filter(|event| event.name == "type_bridge.io.provider.statement")
                    .map(|event| event.fields["statement"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>();
                assert_eq!(expected, statements, "{kind:?}/{operation:?}");
                let programs = events
                    .iter()
                    .filter(|event| event.name == "type_bridge.plan.program")
                    .collect::<Vec<_>>();
                assert_eq!(programs.len(), 1, "{kind:?}/{operation:?}");
                assert_eq!(
                    programs[0].fields["program"],
                    String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap()
                );
                assert_eq!((state.opens, state.commits, state.rollbacks), (1, 1, 0));
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn native_single_write_explanations_equal_recorded_provider_statements() {
        let installed = allocation_installed();
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for operation in [
                ProjectedBatchOperation::Insert,
                ProjectedBatchOperation::Put,
                ProjectedBatchOperation::Update,
            ] {
                let input = allocation_create(&installed, kind);
                let model = input.type_id().clone();
                let row = match operation {
                    ProjectedBatchOperation::Insert | ProjectedBatchOperation::Put => {
                        ProjectedBatchRow::Create(input)
                    }
                    ProjectedBatchOperation::Update => ProjectedBatchRow::Update {
                        iid: "0x20".into(),
                        replacement: input,
                    },
                    ProjectedBatchOperation::Delete => {
                        ProjectedBatchRow::Delete { iid: "0x20".into() }
                    }
                };
                let crud = crate::ProjectedCrudExecutor::new(&installed);
                let batch = crud
                    .single_controlled_write_batch(
                        &model,
                        operation,
                        row,
                        &ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .unwrap();
                let mut document = json!({"_iid":"0x20","_type":model.label().as_str(),"attributes":{"identifier":"key"}});
                if kind == TypeKind::Relation {
                    document["_role_0_iid"] = json!("0x10");
                    document["_role_0_type"] = json!("person");
                    document["_role_0_attributes"] = json!({"identifier":"key"});
                }
                let state = Arc::new(Mutex::new(AllocationState {
                    answers: VecDeque::from([vec![document]]),
                    ..Default::default()
                }));
                let database = Database::with_backend(
                    Box::new(AllocationBackend {
                        state: Arc::clone(&state),
                    }),
                    "crud-explain-recording",
                );
                let executor = crate::ProjectedCrudExecutor::new(&installed);
                let control = || {
                    ProjectedBatchInvocationControl::capture(Default::default(), Default::default())
                };
                let explanation = executor
                    .explain_single_write_on_target(
                        crate::QueryTarget::Database(&database),
                        &batch,
                        control(),
                    )
                    .unwrap();
                assert_eq!(state.lock().unwrap().opens, 0);
                let expected = explained_successful_statements(&explanation.steps);
                let single = executor
                    .prepare_controlled_write(&batch, &database.execution_identity(), None)
                    .unwrap()
                    .unwrap();
                let query = crate::query_plan_exec::prepare_statement(
                    single.plan.local(),
                    database.lower_options(),
                    false,
                )
                .unwrap();
                let wire = vec![query.typeql.clone()];
                let redacted = vec![query.redacted_typeql.expect("prepared statement display")];
                assert_eq!(expected, redacted);
                let (traced, dispatch) = crate::debug::capture_statements();
                use tracing::instrument::WithSubscriber;
                executor
                    .execute_single_write_on_target(
                        crate::QueryTarget::Database(&database),
                        &batch,
                        control(),
                        Ok,
                    )
                    .with_subscriber(dispatch)
                    .await
                    .unwrap_or_else(|error| panic!("{kind:?}/{operation:?}: {error:?}"));
                let state = state.lock().unwrap();
                assert_eq!(wire, state.statements, "{kind:?}/{operation:?}");
                assert_eq!(expected, *traced.lock().unwrap(), "{kind:?}/{operation:?}");
                assert_eq!((state.opens, state.commits, state.rollbacks), (1, 1, 0));
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn batch_writes_keep_zero_and_plural_input_roots_and_commit_once() {
        let installed = allocation_installed();
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for operation in [
                ProjectedBatchOperation::Insert,
                ProjectedBatchOperation::Put,
            ] {
                for borrowed in [false, true] {
                    let template = allocation_create(&installed, kind);
                    let model = template.type_id().clone();
                    let rows = ["absent", "present"].map(|key| {
                        ProjectedBatchRow::Create(
                            ProjectedCreate::try_new(
                                &installed,
                                model.clone(),
                                vec![(
                                    OwnsFactId::new(
                                        model.clone(),
                                        AttributeId::new("identifier").unwrap(),
                                    )
                                    .unwrap(),
                                    vec![allocation_value(&installed, key)],
                                )],
                                template
                                    .roles()
                                    .iter()
                                    .map(|(role, players)| (role.clone(), players.clone()))
                                    .collect(),
                            )
                            .unwrap(),
                        )
                    });
                    let batch =
                        ProjectedBatch::try_new(&installed, model.clone(), operation, rows.into())
                            .unwrap();
                    let documents = ["0x22", "0x21"].map(|iid| {
                        let mut document = json!({
                            "ordinal":1, "_iid":iid, "_type":model.label().as_str(),
                            "attributes":{"identifier":"present"},
                        });
                        if kind == TypeKind::Relation {
                            document["_role_0_players"] = json!([{
                                "_iid":"0x10", "_type":"person", "attributes":{"identifier":"player"}
                            }]);
                        }
                        document
                    });
                    let state = Arc::new(Mutex::new(AllocationState {
                        answers: VecDeque::from([documents.into()]),
                        ..AllocationState::default()
                    }));
                    let database = Database::with_backend(
                        Box::new(AllocationBackend {
                            state: Arc::clone(&state),
                        }),
                        "batch-zero-plural",
                    );
                    let executor = ProjectedBatchExecutor::new(&installed);
                    let control = ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    );
                    let transaction = if borrowed {
                        Some(database.transaction_context(TxType::Write).await.unwrap())
                    } else {
                        None
                    };
                    let result = match &transaction {
                        Some(transaction) => {
                            executor
                                .execute_in_transaction(transaction, &batch, control)
                                .await
                        }
                        None => executor.execute(&database, &batch, control).await,
                    }
                    .unwrap_or_else(|error| panic!("{kind:?}/{operation:?}/{borrowed}: {error:?}"));
                    let ProjectedBatchResult::Things(result) = result else {
                        panic!("expected roots")
                    };
                    assert_eq!(result.count(), 2);
                    assert_eq!(result.items().len(), result.input_indexes().len());
                    assert_eq!(result.input_indexes(), &[1, 1]);
                    assert_eq!(
                        result
                            .items()
                            .iter()
                            .map(ProjectedThing::iid)
                            .collect::<Vec<_>>(),
                        ["0x22", "0x21"]
                    );
                    if let Some(transaction) = transaction {
                        assert_eq!(state.lock().unwrap().commits, 0);
                        transaction.commit_sdk().await.unwrap();
                    }
                    let state = state.lock().unwrap();
                    assert_eq!(state.calls, 1);
                    assert_eq!((state.commits, state.rollbacks), (1, 0));
                    assert!(state.answers.is_empty());
                }
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn single_write_native_execution_classifies_guarded_empty_updates() {
        let installed = allocation_installed();
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for operation in [
                ProjectedBatchOperation::Insert,
                ProjectedBatchOperation::Update,
            ] {
                let input = allocation_create(&installed, kind);
                let model = input.type_id().clone();
                let row = if operation == ProjectedBatchOperation::Update {
                    ProjectedBatchRow::Update {
                        iid: "0x20".into(),
                        replacement: input,
                    }
                } else {
                    ProjectedBatchRow::Create(input)
                };
                let control = ProjectedBatchInvocationControl::capture(
                    QueryExecutionResourceLimits::default(),
                    AnswerCancellation::default(),
                );
                let batch = crate::ProjectedCrudExecutor::new(&installed)
                    .single_controlled_write_batch(&model, operation, row, &control)
                    .unwrap();
                let state = Arc::new(Mutex::new(AllocationState {
                    answers: if operation == ProjectedBatchOperation::Update {
                        VecDeque::from([vec![], vec![json!({"ordinal":0})]])
                    } else {
                        VecDeque::from([vec![]])
                    },
                    ..AllocationState::default()
                }));
                let database = Database::with_backend(
                    Box::new(AllocationBackend {
                        state: Arc::clone(&state),
                    }),
                    "single-zero",
                );
                let result = ProjectedBatchExecutor::new(&installed)
                    .execute(&database, &batch, control)
                    .await
                    .unwrap();
                let ProjectedBatchResult::Things(things) = result else {
                    panic!("expected things")
                };
                assert_eq!(things.count(), 0);
                assert!(things.input_indexes().is_empty());
                let state = state.lock().unwrap();
                assert_eq!(
                    state.calls,
                    if operation == ProjectedBatchOperation::Update {
                        2
                    } else {
                        1
                    }
                );
                assert_eq!((state.commits, state.rollbacks), (1, 0));
                assert!(state.answers.is_empty());
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn returning_delete_captures_existing_rows_before_mutation() {
        let installed = allocation_installed();
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            let label = if kind == TypeKind::Entity {
                "person"
            } else {
                "membership"
            };
            let batch = ProjectedBatch::try_new(
                &installed,
                TypeId::new(kind, label).unwrap(),
                ProjectedBatchOperation::Delete,
                ["0x20", "0x21", "0x22"]
                    .into_iter()
                    .map(|iid| ProjectedBatchRow::Delete { iid: iid.into() })
                    .collect(),
            )
            .unwrap();
            let state = Arc::new(Mutex::new(AllocationState {
                answers: VecDeque::from([
                    vec![
                        json!({"ordinal":2,"_iid":"0x22","_type":label,"attributes":{"identifier":"last"},"role_players":[]}),
                        json!({"ordinal":0,"_iid":"0x20","_type":label,"attributes":{"identifier":"first"},"role_players":[]}),
                    ],
                    vec![
                        json!({"ordinal":0}),
                        json!({"ordinal":1}),
                        json!({"ordinal":2}),
                    ],
                ]),
                ..AllocationState::default()
            }));
            let database = Database::with_backend(
                Box::new(AllocationBackend {
                    state: Arc::clone(&state),
                }),
                "returning-delete",
            );
            let explanation = ProjectedBatchExecutor::new(&installed)
                .returning_deleted()
                .explain_on_target(
                    crate::QueryTarget::Database(&database),
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .unwrap();
            let expected = explained_successful_statements(&explanation.steps);
            let result = ProjectedBatchExecutor::new(&installed)
                .returning_deleted()
                .execute(
                    &database,
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        QueryExecutionResourceLimits::default(),
                        AnswerCancellation::default(),
                    ),
                )
                .await
                .unwrap();
            let ProjectedBatchResult::Things(things) = result else {
                panic!("expected snapshots")
            };
            assert!(things.items().iter().all(ProjectedThing::is_deleted));
            assert_eq!(things.input_indexes(), &[0, 2]);
            assert_eq!(things.count(), 2);
            assert_eq!(
                things.items()[0]
                    .try_to_reference(&installed)
                    .unwrap_err()
                    .code()
                    .as_str(),
                "thing_deleted"
            );
            assert_eq!(
                things
                    .items()
                    .iter()
                    .map(ProjectedThing::iid)
                    .collect::<Vec<_>>(),
                vec!["0x20", "0x22"]
            );
            let state = state.lock().unwrap();
            let bound = expected
                .iter()
                .map(|statement| {
                    statement.replace(
                        "$root0 iid {root_iids};",
                        "{ $root0 iid 0x20; } or { $root0 iid 0x21; } or { $root0 iid 0x22; };",
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(bound, state.statements);
            assert_eq!(state.calls, 2);
            assert!(!state.statements[0].contains("delete"));
            assert!(state.statements[1].contains("delete"));
            assert_eq!(state.commits, 1);
            assert_eq!(state.rollbacks, 0);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn returning_delete_refuses_limits_and_bad_evidence_before_mutation() {
        let installed = allocation_installed();
        let batch = ProjectedBatch::try_new(
            &installed,
            TypeId::new(TypeKind::Entity, "person").unwrap(),
            ProjectedBatchOperation::Delete,
            vec![ProjectedBatchRow::Delete { iid: "0x20".into() }],
        )
        .unwrap();
        for statement_limit in [1, 2] {
            let state = Arc::new(Mutex::new(AllocationState {
                answers: VecDeque::from([vec![json!({
                    "ordinal":0,"_iid":"0x20","_type":"person","attributes":{}
                })]]),
                ..AllocationState::default()
            }));
            let database = Database::with_backend(
                Box::new(AllocationBackend {
                    state: Arc::clone(&state),
                }),
                "refused-delete",
            );
            let limits = QueryExecutionResourceLimits {
                statements: Some(statement_limit),
                ..QueryExecutionResourceLimits::default()
            };
            assert!(
                ProjectedBatchExecutor::new(&installed)
                    .returning_deleted()
                    .execute(
                        &database,
                        &batch,
                        ProjectedBatchInvocationControl::capture(
                            limits,
                            AnswerCancellation::default()
                        ),
                    )
                    .await
                    .is_err()
            );
            let state = state.lock().unwrap();
            assert_eq!(state.calls, usize::from(statement_limit == 2));
            assert!(
                state
                    .statements
                    .iter()
                    .all(|source| !source.contains("delete"))
            );
            assert_eq!(state.commits, 0);
            assert_eq!(state.rollbacks, 1);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn hydration_allocation_failure_after_mutation_rolls_back_both_kinds() {
        let installed = allocation_installed();
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            let type_id = TypeId::new(
                kind,
                if kind == TypeKind::Entity {
                    "person"
                } else {
                    "membership"
                },
            )
            .unwrap();
            let batch = ProjectedBatch::try_new(
                &installed,
                type_id,
                ProjectedBatchOperation::Insert,
                vec![ProjectedBatchRow::Create(allocation_create(
                    &installed, kind,
                ))],
            )
            .unwrap();
            let state = Arc::new(Mutex::new(AllocationState {
                answers: allocation_answers(kind),
                ..AllocationState::default()
            }));
            let database = Database::with_backend(
                Box::new(AllocationBackend {
                    state: Arc::clone(&state),
                }),
                "allocation-probe",
            );
            let diagnostic = ProjectedBatchExecutor::new(&installed)
                .failing_hydration_allocation_for_test()
                .execute(
                    &database,
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        QueryExecutionResourceLimits::default(),
                        AnswerCancellation::default(),
                    ),
                )
                .await
                .unwrap_err();
            assert_eq!(
                diagnostic.code().as_str(),
                "projected_batch_allocation_failed"
            );
            let state = state.lock().unwrap();
            assert!(state.answers.is_empty());
            assert_eq!(state.calls, 1);
            assert_eq!(state.rollbacks, 1);
            assert_eq!(state.commits, 0);
        }
    }

    #[test]
    fn an_over_budget_keyless_batch_row_keeps_the_limit_error_not_pieces() {
        use crate::{ProjectedAttributeValue, ProjectedCreate, ProjectedReference};
        use type_bridge_contract::id::{RoleId, TypeId, TypeKind};
        use type_bridge_contract::schema::OwnsFactId;
        use type_bridge_contract::value::CanonicalValue;
        let source = "format: typebridge.schema/v2\nattributes:\n  score: { value: integer }\nentities:\n  counter:\n    owns:\n      score: { card: 1 }\nrelations:\n  event:\n    relates:\n      member: { card: 1 }\n    owns:\n      score: { card: 1 }\nplays:\n  counter:\n    event: [member]\n";
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(DocumentId::new("keyless-budget.yaml").unwrap(), source)])
                .unwrap(),
        )
        .unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Python,
                &ProjectionConfig::python(),
                &[ProjectionHandler::python_v2()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let model = TypeId::new(TypeKind::Relation, "event").unwrap();
        let input = ProjectedCreate::try_new(
            &installed,
            model.clone(),
            vec![(
                OwnsFactId::new(model.clone(), AttributeId::new("score").unwrap()).unwrap(),
                vec![
                    ProjectedAttributeValue::try_new(
                        &installed,
                        TypeId::new(TypeKind::Attribute, "score").unwrap(),
                        CanonicalValue::Long(11),
                    )
                    .unwrap(),
                ],
            )],
            vec![(
                RoleId::new("event", "member").unwrap(),
                vec![
                    ProjectedReference::try_new(
                        &installed,
                        TypeId::new(TypeKind::Entity, "counter").unwrap(),
                        Some("0x01".into()),
                        vec![],
                    )
                    .unwrap(),
                ],
            )],
        )
        .unwrap();
        // The relation and its player need two bindings; allow one.
        let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
        limits.structural.bindings = 1;
        limits.structural.selected_slots = 1;
        let limits = Arc::new(limits);
        let control = || {
            ProjectedBatchInvocationControl::capture(
                QueryExecutionResourceLimits::default(),
                AnswerCancellation::default(),
            )
        };
        let compile = |operation| {
            let batch = ProjectedBatch::try_new(
                &installed,
                model.clone(),
                operation,
                vec![
                    ProjectedBatchRow::Create(input.clone()),
                    ProjectedBatchRow::Create(input.clone()),
                ],
            )
            .unwrap();
            let prepared =
                PreparedProjectedBatchInvocation::try_new(&installed, &batch, control()).unwrap();
            BatchPlan::compile(
                &installed,
                &prepared,
                &DatabaseExecutionIdentity::isolated("keyless-budget"),
                false,
                Some(&limits),
            )
            .map(|plan| plan.statement_count)
        };
        // Each keyless put row stays one statement: refused with the plan
        // limit (a resource limit), never compiled into dependency pieces.
        let Err(error) = compile(ProjectedBatchOperation::Put) else {
            panic!("an over-budget keyless row must be refused");
        };
        assert_eq!(error.code().as_str(), "query_plan_binding_limit");
        assert_eq!(error.category(), ErrorCategory::ResourceLimit);
    }
}
