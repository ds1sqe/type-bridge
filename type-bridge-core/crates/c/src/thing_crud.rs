//! Shared generated-only exact thing CRUD over projected tokens and opaque values.

use crate::iid::TypeBridgeIid;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::Arc;

use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{Iid, TypeId, TypeKind};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticMessage, SdkExecutionDiagnostic, SdkProviderOperation,
};
use type_bridge_orm::projected_crud::ProjectedCrudInvocationControl;
use type_bridge_orm::{
    AnswerCancellation, ProjectedBatchInvocationControl, ProjectedCrudExecutor,
    ProjectedManagerFilter, ProjectedManagerFilterExecutor,
    ProjectedManagerFilterInvocationControl, ProjectedThing, QueryExecutionResourceLimits,
};

use crate::abi::{SchemaPackageState, TypeBridgeStatus, guarded};
use crate::allocation::{AllocationSite, ReservedBox, allocation_exhausted};
use crate::execution_diagnostic::{TypeBridgeExecutionDiagnostics, return_execution_error};
use crate::policy::parse_common_limits;
use crate::projected_batch::TypeBridgeProjectedBatchResult;
use crate::projected_model::{TypeBridgeProjectedCreate, TypeBridgeProjectedThing};
use crate::projected_token::{TypeBridgeProjectedTokenV1, resolve_model_token};
use crate::projected_value::{invalid_brand_diagnostic, same_package_brand};
use crate::query::TypeBridgeQueryExecutionLimitsV1;
use crate::runtime::{
    TypeBridgeCancellation, TypeBridgeDatabase, TypeBridgeReadTransaction,
    TypeBridgeWriteTransaction, poisoned_transaction_diagnostic,
};

#[cfg(test)]
std::thread_local! {
    static CONTROLLED_CRUD_CHECKPOINT_DELAY_MILLIS: std::cell::Cell<u64> = const {
        std::cell::Cell::new(0)
    };
}

#[cfg(test)]
std::thread_local! {
    static LAST_RESERVED_THING_STORAGE: std::cell::Cell<usize> = const {
        std::cell::Cell::new(0)
    };
}

#[cfg(test)]
pub(crate) fn delay_next_controlled_crud_checkpoint(millis: u64) {
    CONTROLLED_CRUD_CHECKPOINT_DELAY_MILLIS.with(|delay| delay.set(millis));
}

#[cfg(test)]
pub(crate) fn record_reserved_thing_storage(value: usize) {
    LAST_RESERVED_THING_STORAGE.with(|address| address.set(value));
}

#[cfg(test)]
pub(crate) fn last_reserved_thing_storage_address() -> usize {
    LAST_RESERVED_THING_STORAGE.with(std::cell::Cell::get)
}

#[cfg(test)]
fn delay_controlled_crud_checkpoint() {
    CONTROLLED_CRUD_CHECKPOINT_DELAY_MILLIS.with(|delay| {
        let millis = delay.replace(0);
        if millis != 0 {
            std::thread::sleep(std::time::Duration::from_millis(millis));
        }
    });
}

#[cfg(not(test))]
fn delay_controlled_crud_checkpoint() {}

#[derive(Clone, Copy)]
pub(crate) struct MemoryRange {
    start: usize,
    length: usize,
}

impl MemoryRange {
    pub(crate) fn of_object<T>(pointer: *const T) -> Option<Self> {
        (!pointer.is_null()).then_some(Self {
            start: pointer.addr(),
            length: size_of::<T>(),
        })
    }

    fn of_output<T>(pointer: *mut T) -> Option<Self> {
        Self::of_object(pointer.cast_const())
    }

    fn overlaps(self, other: Self) -> bool {
        let Some(left_end) = self.start.checked_add(self.length) else {
            return true;
        };
        let Some(right_end) = other.start.checked_add(other.length) else {
            return true;
        };
        self.start < right_end && other.start < left_end
    }
}

fn any_input_aliases_outputs(
    inputs: &[Option<MemoryRange>],
    outputs: &[Option<MemoryRange>],
) -> bool {
    inputs.iter().flatten().any(|input| {
        outputs
            .iter()
            .flatten()
            .any(|output| input.overlaps(*output))
    })
}

fn outputs_alias(outputs: &[Option<MemoryRange>]) -> bool {
    outputs.iter().enumerate().any(|(index, output)| {
        output.is_some_and(|output| {
            outputs[index + 1..]
                .iter()
                .flatten()
                .any(|other| output.overlaps(*other))
        })
    })
}

fn message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static C thing CRUD message is valid")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CrudKind {
    Entity,
    Relation,
}

impl CrudKind {
    const fn type_kind(self) -> TypeKind {
        match self {
            Self::Entity => TypeKind::Entity,
            Self::Relation => TypeKind::Relation,
        }
    }

    fn invalid_iid(self) -> SdkExecutionDiagnostic {
        match self {
            Self::Entity => SdkExecutionDiagnostic::new(
                ErrorCode::C_ENTITY_IID_INVALID,
                message("The entity IID is not canonical TypeDB identity text"),
            ),
            Self::Relation => SdkExecutionDiagnostic::new(
                ErrorCode::C_RELATION_IID_INVALID,
                message("The relation IID is not canonical TypeDB identity text"),
            ),
        }
    }

    fn invalid_model_kind(self) -> SdkExecutionDiagnostic {
        match self {
            Self::Entity => SdkExecutionDiagnostic::new(
                ErrorCode::C_ENTITY_MODEL_KIND_INVALID,
                message("The generated model token does not identify an entity"),
            ),
            Self::Relation => SdkExecutionDiagnostic::new(
                ErrorCode::C_RELATION_MODEL_KIND_INVALID,
                message("The generated model token does not identify a relation"),
            ),
        }
    }

    fn create_model_mismatch(self) -> SdkExecutionDiagnostic {
        match self {
            Self::Entity => SdkExecutionDiagnostic::new(
                ErrorCode::C_ENTITY_CREATE_MODEL_MISMATCH,
                message(
                    "The projected create value does not match the generated entity model token",
                ),
            ),
            Self::Relation => SdkExecutionDiagnostic::new(
                ErrorCode::C_RELATION_CREATE_MODEL_MISMATCH,
                message(
                    "The projected create value does not match the generated relation model token",
                ),
            ),
        }
    }

    fn inactive_transaction(self) -> SdkExecutionDiagnostic {
        match self {
            Self::Entity => SdkExecutionDiagnostic::new(
                ErrorCode::C_ENTITY_TRANSACTION_INACTIVE,
                message("The entity CRUD operation requires an active transaction handle"),
            ),
            Self::Relation => SdkExecutionDiagnostic::new(
                ErrorCode::C_RELATION_TRANSACTION_INACTIVE,
                message("The relation CRUD operation requires an active transaction handle"),
            ),
        }
    }
}

unsafe fn copied_iid(
    kind: CrudKind,
    iid: *const TypeBridgeIid,
) -> Result<String, SdkExecutionDiagnostic> {
    if iid.is_null() {
        return Err(kind.invalid_iid());
    }
    // SAFETY: the caller retains the validated IID; output preflight fenced it.
    Ok(unsafe { &*iid }.as_str().to_owned())
}

unsafe fn resolve_model(
    kind: CrudKind,
    package: &Arc<SchemaPackageState>,
    token: *const TypeBridgeProjectedTokenV1,
) -> Result<TypeId, SdkExecutionDiagnostic> {
    // SAFETY: generated token storage is caller-readable for this call; the
    // resolver snapshots and validates every stable word before using it.
    let type_id = unsafe { resolve_model_token(package, token) }?;
    if type_id.kind() != kind.type_kind() {
        return Err(kind.invalid_model_kind());
    }
    Ok(type_id)
}

fn validate_create(
    kind: CrudKind,
    package: &Arc<SchemaPackageState>,
    expected_model: &TypeId,
    create: &TypeBridgeProjectedCreate,
) -> Result<(), SdkExecutionDiagnostic> {
    if !same_package_brand(package, &create.package) {
        return Err(invalid_brand_diagnostic());
    }
    create.value.validate_for(&package.installed_projection)?;
    if create.value.type_id().kind() != kind.type_kind() {
        return Err(kind.invalid_model_kind());
    }
    if create.value.type_id() != expected_model {
        return Err(kind.create_model_mismatch());
    }
    Ok(())
}

fn initialize_count_outputs(
    out_count: *mut u64,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<(), TypeBridgeStatus> {
    if !out_count.is_null() {
        // SAFETY: a non-null output is caller-writable by the ABI contract.
        unsafe { out_count.write_unaligned(0) };
    }
    if !out_diagnostics.is_null() {
        // SAFETY: a non-null output is caller-writable by the ABI contract.
        unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    }
    if out_count.is_null()
        || out_diagnostics.is_null()
        || outputs_alias(&[
            MemoryRange::of_output(out_count),
            MemoryRange::of_output(out_diagnostics),
        ])
    {
        Err(TypeBridgeStatus::InvalidArgument)
    } else {
        Ok(())
    }
}

fn initialize_diagnostics_output(
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<(), TypeBridgeStatus> {
    if out_diagnostics.is_null() {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    // SAFETY: the non-null output is caller-writable by the ABI contract.
    unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    Ok(())
}

pub(crate) struct PreparedThingOutputs<T = TypeBridgeProjectedThing> {
    thing: *mut *mut T,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
}

pub(crate) struct PreparedCountOutputs {
    count: *mut u64,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
}

pub(crate) struct PreparedDiagnosticsOutput {
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
}

pub(crate) unsafe fn prepare_thing_outputs<T>(
    inputs: &[Option<MemoryRange>],
    out_thing: *mut *mut T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<PreparedThingOutputs<T>, TypeBridgeStatus> {
    let outputs = [
        MemoryRange::of_output(out_thing),
        MemoryRange::of_output(out_diagnostics),
    ];
    if any_input_aliases_outputs(inputs, &outputs) {
        return Err(TypeBridgeStatus::InvalidArgument);
    }

    if !out_thing.is_null() {
        // SAFETY: input aliasing was rejected and the C slot is caller-writable.
        // Unaligned stores keep hostile partially-overlapping slots contained.
        unsafe { out_thing.write_unaligned(ptr::null_mut()) };
    }
    if !out_diagnostics.is_null() {
        // SAFETY: same as above; clearing overlapping slots is idempotent.
        unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    }
    if out_thing.is_null() || out_diagnostics.is_null() || outputs_alias(&outputs) {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    Ok(PreparedThingOutputs {
        thing: out_thing,
        diagnostics: out_diagnostics,
    })
}

pub(crate) fn prepare_count_outputs(
    inputs: &[Option<MemoryRange>],
    out_count: *mut u64,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<PreparedCountOutputs, TypeBridgeStatus> {
    let outputs = [
        MemoryRange::of_output(out_count),
        MemoryRange::of_output(out_diagnostics),
    ];
    if any_input_aliases_outputs(inputs, &outputs) {
        return Err(TypeBridgeStatus::InvalidArgument);
    }

    initialize_count_outputs(out_count, out_diagnostics)?;
    Ok(PreparedCountOutputs {
        count: out_count,
        diagnostics: out_diagnostics,
    })
}

pub(crate) fn prepare_diagnostics_output(
    inputs: &[Option<MemoryRange>],
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<PreparedDiagnosticsOutput, TypeBridgeStatus> {
    let outputs = [MemoryRange::of_output(out_diagnostics)];
    if any_input_aliases_outputs(inputs, &outputs) {
        return Err(TypeBridgeStatus::InvalidArgument);
    }

    initialize_diagnostics_output(out_diagnostics)?;
    Ok(PreparedDiagnosticsOutput {
        diagnostics: out_diagnostics,
    })
}

#[derive(Clone, Copy)]
enum ThingMutation<'iid> {
    Insert,
    Put,
    Update(&'iid str),
}

impl ThingMutation<'_> {
    fn operation(self) -> type_bridge_orm::ProjectedBatchOperation {
        match self {
            Self::Insert => type_bridge_orm::ProjectedBatchOperation::Insert,
            Self::Put => type_bridge_orm::ProjectedBatchOperation::Put,
            Self::Update(_) => type_bridge_orm::ProjectedBatchOperation::Update,
        }
    }
}

pub(crate) enum WriteTarget<'handle> {
    Database(&'handle TypeBridgeDatabase),
    Transaction(&'handle TypeBridgeWriteTransaction),
}

impl WriteTarget<'_> {
    fn package_state(&self) -> &Arc<SchemaPackageState> {
        match self {
            Self::Database(handle) => handle.package_state(),
            Self::Transaction(handle) => handle.package_state(),
        }
    }

    fn answer_ceiling(&self) -> QueryExecutionResourceLimits {
        match self {
            Self::Database(handle) => handle.answer_ceiling(),
            Self::Transaction(handle) => handle.answer_ceiling(),
        }
    }

    fn manager_target(
        &self,
        kind: CrudKind,
    ) -> Result<crate::manager_target::Target<'_>, CrudFailure> {
        match self {
            Self::Database(value) => Ok(crate::manager_target::Target::Database(value)),
            Self::Transaction(value) => {
                if value.is_poisoned() {
                    return Err(CrudFailure::Diagnostic(poisoned_transaction_diagnostic()));
                }
                if value.context().is_none() {
                    return Err(CrudFailure::Diagnostic(kind.inactive_transaction()));
                }
                Ok(crate::manager_target::Target::Write(value))
            }
        }
    }

    fn run_thing_mutation_controlled(
        &self,
        kind: CrudKind,
        operation: ThingMutation<'_>,
        create: &TypeBridgeProjectedCreate,
        control: ProjectedBatchInvocationControl,
    ) -> Result<TypeBridgeProjectedBatchResult, CrudFailure> {
        let target = self.manager_target(kind)?;
        let query_target = target.query_target().map_err(CrudFailure::Diagnostic)?;
        let installed = &self.package_state().installed_projection;
        let result_operation = operation.operation();
        let mapper = |result| {
            TypeBridgeProjectedBatchResult::from_write(
                Arc::clone(self.package_state()),
                create.value.type_id().clone(),
                result_operation,
                result,
            )
        };
        let executed = catch_unwind(AssertUnwindSafe(|| {
            if let ThingMutation::Update(iid) = operation {
                let iid = Iid::new(iid).map_err(|_| CrudFailure::Diagnostic(kind.invalid_iid()))?;
                let filter =
                    ProjectedManagerFilter::try_new(installed, create.value.type_id().clone())
                        .and_then(|filter| filter.try_and_iid(installed, &iid))
                        .map_err(CrudFailure::Diagnostic)?;
                let (limits, deadline, cancellation) = control.into_parts();
                let control = ProjectedManagerFilterInvocationControl::from_parts(
                    limits,
                    deadline,
                    cancellation,
                );
                let executor = ProjectedManagerFilterExecutor::new(installed);
                return target
                    .block_on(executor.update_on_target_mapped(
                        query_target,
                        &filter,
                        create.value.clone(),
                        control,
                        mapper,
                    ))
                    .map_err(|error| {
                        CrudFailure::Diagnostic(error.into_diagnostic(SdkProviderOperation::Write))
                    });
            }
            let executor = ProjectedCrudExecutor::new(installed);
            let batch = executor
                .single_controlled_write_batch(
                    create.value.type_id(),
                    result_operation,
                    type_bridge_orm::ProjectedBatchRow::Create(create.value.clone()),
                    &control,
                )
                .map_err(CrudFailure::Diagnostic)?;
            target
                .block_on(executor.execute_single_write_on_target(
                    query_target,
                    &batch,
                    control,
                    mapper,
                ))
                .map_err(|error| {
                    CrudFailure::Diagnostic(error.into_diagnostic(SdkProviderOperation::Write))
                })
        }));
        executed.map_err(|_| CrudFailure::Panic)?
    }

    fn preflight_thing_mutation(
        &self,
        kind: CrudKind,
        create: &TypeBridgeProjectedCreate,
    ) -> Result<(), CrudFailure> {
        match self {
            Self::Transaction(transaction) => {
                if transaction.is_poisoned() {
                    return Err(CrudFailure::Diagnostic(poisoned_transaction_diagnostic()));
                }
                if transaction.context().is_none() {
                    return Err(CrudFailure::Diagnostic(kind.inactive_transaction()));
                }
                create
                    .value
                    .validate_native_write()
                    .map_err(CrudFailure::Diagnostic)
            }
            Self::Database(_) if kind != CrudKind::Relation => create
                .value
                .validate_native_write()
                .map_err(CrudFailure::Diagnostic),
            Self::Database(database) => {
                let executor =
                    ProjectedCrudExecutor::new(&database.package_state().installed_projection);
                catch_unwind(AssertUnwindSafe(|| {
                    executor.preflight_relation_create_for_database_with_compatibility(
                        database.orm_database(),
                        &create.value,
                    )
                }))
                .map_err(|_| CrudFailure::Panic)?
                .map_err(|failure| CrudFailure::Diagnostic(failure.diagnostic().clone()))
            }
        }
    }

    fn run_delete_controlled(
        &self,
        kind: CrudKind,
        type_id: &TypeId,
        iid: &str,
        control: ProjectedBatchInvocationControl,
    ) -> Result<(), CrudFailure> {
        let target = self.manager_target(kind)?;
        let query_target = target.query_target().map_err(CrudFailure::Diagnostic)?;
        let installed = &self.package_state().installed_projection;
        let iid = Iid::new(iid).map_err(|_| CrudFailure::Diagnostic(kind.invalid_iid()))?;
        let filter = ProjectedManagerFilter::try_new(installed, type_id.clone())
            .and_then(|filter| filter.try_and_iid(installed, &iid))
            .map_err(CrudFailure::Diagnostic)?;
        let (limits, deadline, cancellation) = control.into_parts();
        let control =
            ProjectedManagerFilterInvocationControl::from_parts(limits, deadline, cancellation);
        let executor = ProjectedManagerFilterExecutor::new(installed);
        catch_unwind(AssertUnwindSafe(|| {
            target.block_on(executor.delete_on_target(query_target, &filter, control))
        }))
        .map_err(|_| CrudFailure::Panic)?
        .map_err(|error| {
            CrudFailure::Diagnostic(error.into_diagnostic(SdkProviderOperation::Write))
        })
    }
}

pub(crate) enum ReadTarget<'handle> {
    Database(&'handle TypeBridgeDatabase),
    ReadTransaction(&'handle TypeBridgeReadTransaction),
    WriteTransaction(&'handle TypeBridgeWriteTransaction),
}

impl ReadTarget<'_> {
    fn package_state(&self) -> &Arc<SchemaPackageState> {
        match self {
            Self::Database(handle) => handle.package_state(),
            Self::ReadTransaction(handle) => handle.package_state(),
            Self::WriteTransaction(handle) => handle.package_state(),
        }
    }

    fn answer_ceiling(&self) -> QueryExecutionResourceLimits {
        match self {
            Self::Database(handle) => handle.answer_ceiling(),
            Self::ReadTransaction(handle) => handle.answer_ceiling(),
            Self::WriteTransaction(handle) => handle.answer_ceiling(),
        }
    }

    fn preflight_get(&self, kind: CrudKind) -> Result<(), CrudFailure> {
        match self {
            Self::Database(_) => Ok(()),
            Self::ReadTransaction(transaction) => {
                if transaction.is_poisoned() {
                    return Err(CrudFailure::Diagnostic(poisoned_transaction_diagnostic()));
                }
                transaction
                    .context()
                    .map(|_| ())
                    .ok_or_else(|| CrudFailure::Diagnostic(kind.inactive_transaction()))
            }
            Self::WriteTransaction(transaction) => {
                if transaction.is_poisoned() {
                    return Err(CrudFailure::Diagnostic(poisoned_transaction_diagnostic()));
                }
                transaction
                    .context()
                    .map(|_| ())
                    .ok_or_else(|| CrudFailure::Diagnostic(kind.inactive_transaction()))
            }
        }
    }

    fn run_get_controlled(
        &self,
        kind: CrudKind,
        type_id: &TypeId,
        iid: &str,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Option<Arc<ProjectedThing>>, CrudFailure> {
        self.preflight_get(kind)?;
        let installed = &self.package_state().installed_projection;
        let iid = Iid::new(iid).map_err(|_| CrudFailure::Diagnostic(kind.invalid_iid()))?;
        let filter = ProjectedManagerFilter::try_new(installed, type_id.clone())
            .and_then(|filter| filter.try_and_iid(installed, &iid))
            .map_err(CrudFailure::Diagnostic)?;
        let target = match self {
            Self::Database(value) => crate::manager_target::Target::Database(value),
            Self::ReadTransaction(value) => crate::manager_target::Target::Read(value),
            Self::WriteTransaction(value) => crate::manager_target::Target::Write(value),
        };
        let query_target = target.query_target().map_err(CrudFailure::Diagnostic)?;
        let executor = ProjectedManagerFilterExecutor::new(installed);
        catch_unwind(AssertUnwindSafe(|| {
            target.block_on(executor.first_on_target(query_target, &filter, control))
        }))
        .map_err(|_| CrudFailure::Panic)?
        .map_err(|error| CrudFailure::Diagnostic(error.into_diagnostic(SdkProviderOperation::Read)))
    }

    fn run_count_controlled(
        &self,
        kind: CrudKind,
        type_id: &TypeId,
        control: ProjectedCrudInvocationControl,
    ) -> Result<u64, CrudFailure> {
        let executor = ProjectedCrudExecutor::new(&self.package_state().installed_projection);
        let executed = catch_unwind(AssertUnwindSafe(|| match self {
            Self::Database(database) => (match kind {
                CrudKind::Entity => {
                    database.block_on(executor.count_entities_controlled_with_control(
                        database.orm_database(),
                        type_id,
                        control,
                    ))
                }
                CrudKind::Relation => {
                    database.block_on(executor.count_relations_controlled_with_control(
                        database.orm_database(),
                        type_id,
                        control,
                    ))
                }
            })
            .map_err(CrudFailure::Diagnostic),
            Self::ReadTransaction(transaction) => {
                if transaction.is_poisoned() {
                    return Err(CrudFailure::Diagnostic(poisoned_transaction_diagnostic()));
                }
                let context = transaction
                    .context()
                    .ok_or_else(|| CrudFailure::Diagnostic(kind.inactive_transaction()))?;
                (match kind {
                    CrudKind::Entity => transaction.block_on(
                        executor.count_entities_in_transaction_controlled_with_control(
                            context, type_id, control,
                        ),
                    ),
                    CrudKind::Relation => transaction.block_on(
                        executor.count_relations_in_transaction_controlled_with_control(
                            context, type_id, control,
                        ),
                    ),
                })
                .map_err(CrudFailure::Diagnostic)
            }
            Self::WriteTransaction(transaction) => {
                if transaction.is_poisoned() {
                    return Err(CrudFailure::Diagnostic(poisoned_transaction_diagnostic()));
                }
                let context = transaction
                    .context()
                    .ok_or_else(|| CrudFailure::Diagnostic(kind.inactive_transaction()))?;
                (match kind {
                    CrudKind::Entity => transaction.block_on(
                        executor.count_entities_in_transaction_controlled_with_control(
                            context, type_id, control,
                        ),
                    ),
                    CrudKind::Relation => transaction.block_on(
                        executor.count_relations_in_transaction_controlled_with_control(
                            context, type_id, control,
                        ),
                    ),
                })
                .map_err(CrudFailure::Diagnostic)
            }
        }));
        match executed {
            Ok(result) => result,
            Err(_) => {
                match self {
                    Self::ReadTransaction(transaction) => transaction.mark_poisoned(),
                    Self::WriteTransaction(transaction) => transaction.mark_poisoned(),
                    Self::Database(_) => {}
                }
                Err(CrudFailure::Panic)
            }
        }
    }
}

enum CrudFailure {
    Diagnostic(SdkExecutionDiagnostic),
    Panic,
}

fn return_failure(
    failure: CrudFailure,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    match failure {
        CrudFailure::Diagnostic(diagnostic) => return_execution_error(diagnostic, out_diagnostics),
        CrudFailure::Panic => TypeBridgeStatus::Panic,
    }
}

fn store_thing(
    package: &Arc<SchemaPackageState>,
    thing: Arc<ProjectedThing>,
    reservation: ReservedBox<TypeBridgeProjectedThing>,
    out_thing: *mut *mut TypeBridgeProjectedThing,
) {
    // Core owns the immutable root allocation; retain it without copying.
    let thing = reservation.initialize(TypeBridgeProjectedThing::from_arc(
        Arc::clone(package),
        thing,
    ));
    // SAFETY: every exported caller initializes and retains this writable slot.
    unsafe { out_thing.write_unaligned(Box::into_raw(thing)) };
}

struct ControlledCrudCall {
    limits: QueryExecutionResourceLimits,
    cancellation: AnswerCancellation,
}

unsafe fn controlled_crud_call(
    ceiling: QueryExecutionResourceLimits,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
) -> Result<ControlledCrudCall, SdkExecutionDiagnostic> {
    let descriptor = if limits.is_null() {
        None
    } else {
        // SAFETY: the exported caller fenced this complete descriptor against
        // every output before delegating to the shared implementation.
        Some(unsafe { limits.read_unaligned() })
    };
    let limits = parse_common_limits(descriptor, type_bridge_orm::AnswerTransport::Direct)?
        .constrained_by(ceiling);
    let cancellation = if cancellation.is_null() {
        AnswerCancellation::default()
    } else {
        // SAFETY: the exported caller fenced this complete immutable handle.
        unsafe { &*cancellation }.answer_cancellation()
    };
    Ok(ControlledCrudCall {
        limits,
        cancellation,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn run_write_thing_call_controlled(
    kind: CrudKind,
    target: WriteTarget<'_>,
    prepared: PreparedThingOutputs<TypeBridgeProjectedBatchResult>,
    model: *const TypeBridgeProjectedTokenV1,
    create: *const TypeBridgeProjectedCreate,
    iid: Option<*const TypeBridgeIid>,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
) -> TypeBridgeStatus {
    let PreparedThingOutputs {
        thing: out_thing,
        diagnostics: out_diagnostics,
    } = prepared;
    guarded(|| {
        // SAFETY: policy CRUD preflight fenced both optional outer inputs.
        let control = match unsafe {
            controlled_crud_call(target.answer_ceiling(), limits, cancellation)
        } {
            Ok(call) => ProjectedBatchInvocationControl::capture(call.limits, call.cancellation),
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        // SAFETY: generated token storage is caller-readable for this call.
        let expected_model = match unsafe { resolve_model(kind, target.package_state(), model) } {
            Ok(value) => value,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        if create.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains the immutable create handle during this call.
        let create = unsafe { &*create };
        if let Err(diagnostic) =
            validate_create(kind, target.package_state(), &expected_model, create)
        {
            return return_execution_error(diagnostic, out_diagnostics);
        }
        let copied_iid = match iid {
            Some(iid) => {
                // SAFETY: the bounded byte view remains caller-readable until copied.
                match unsafe { copied_iid(kind, iid) } {
                    Ok(value) => Some(value),
                    Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
                }
            }
            None => None,
        };
        if let Err(failure) = target.preflight_thing_mutation(kind, create) {
            return return_failure(failure, out_diagnostics);
        }
        delay_controlled_crud_checkpoint();
        if let Err(diagnostic) = control.checkpoint() {
            return return_execution_error(diagnostic, out_diagnostics);
        }
        let reservation = match ReservedBox::try_new(AllocationSite::CrudWriteResultHandle) {
            Ok(value) => value,
            Err(_) => return return_execution_error(allocation_exhausted(), out_diagnostics),
        };
        let operation = copied_iid
            .as_deref()
            .map_or(ThingMutation::Insert, ThingMutation::Update);
        match target.run_thing_mutation_controlled(kind, operation, create, control) {
            Ok(thing) => {
                // SAFETY: preflight fenced the initialized result output.
                unsafe {
                    out_thing.write_unaligned(Box::into_raw(reservation.initialize(thing)));
                }
                TypeBridgeStatus::Ok
            }
            Err(failure) => return_failure(failure, out_diagnostics),
        }
    })
}

pub(crate) unsafe fn run_put_call_controlled(
    kind: CrudKind,
    target: WriteTarget<'_>,
    prepared: PreparedThingOutputs<TypeBridgeProjectedBatchResult>,
    model: *const TypeBridgeProjectedTokenV1,
    create: *const TypeBridgeProjectedCreate,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
) -> TypeBridgeStatus {
    let PreparedThingOutputs {
        thing: out_thing,
        diagnostics: out_diagnostics,
    } = prepared;
    guarded(|| {
        // SAFETY: policy CRUD preflight fenced both optional outer inputs.
        let control = match unsafe {
            controlled_crud_call(target.answer_ceiling(), limits, cancellation)
        } {
            Ok(call) => ProjectedBatchInvocationControl::capture(call.limits, call.cancellation),
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        // SAFETY: generated token storage is caller-readable for this call.
        let expected_model = match unsafe { resolve_model(kind, target.package_state(), model) } {
            Ok(value) => value,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        if create.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains the immutable create handle during this call.
        let create = unsafe { &*create };
        if let Err(diagnostic) =
            validate_create(kind, target.package_state(), &expected_model, create)
        {
            return return_execution_error(diagnostic, out_diagnostics);
        }
        if let Err(failure) = target.preflight_thing_mutation(kind, create) {
            return return_failure(failure, out_diagnostics);
        }
        delay_controlled_crud_checkpoint();
        if let Err(diagnostic) = control.checkpoint() {
            return return_execution_error(diagnostic, out_diagnostics);
        }
        let reservation = match ReservedBox::try_new(AllocationSite::CrudWriteResultHandle) {
            Ok(value) => value,
            Err(_) => return return_execution_error(allocation_exhausted(), out_diagnostics),
        };
        match target.run_thing_mutation_controlled(kind, ThingMutation::Put, create, control) {
            Ok(thing) => {
                // SAFETY: preflight fenced the initialized result output.
                unsafe {
                    out_thing.write_unaligned(Box::into_raw(reservation.initialize(thing)));
                }
                TypeBridgeStatus::Ok
            }
            Err(failure) => return_failure(failure, out_diagnostics),
        }
    })
}

pub(crate) unsafe fn run_get_call_controlled(
    kind: CrudKind,
    target: ReadTarget<'_>,
    prepared: PreparedThingOutputs,
    model: *const TypeBridgeProjectedTokenV1,
    iid: *const TypeBridgeIid,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
) -> TypeBridgeStatus {
    let PreparedThingOutputs {
        thing: out_thing,
        diagnostics: out_diagnostics,
    } = prepared;
    guarded(|| {
        // SAFETY: policy CRUD preflight fenced both optional outer inputs.
        let control =
            match unsafe { controlled_crud_call(target.answer_ceiling(), limits, cancellation) } {
                Ok(call) => {
                    ProjectedManagerFilterInvocationControl::capture(call.limits, call.cancellation)
                }
                Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
            };
        // SAFETY: generated token storage is caller-readable for this call.
        let type_id = match unsafe { resolve_model(kind, target.package_state(), model) } {
            Ok(value) => value,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        // SAFETY: the bounded byte view remains caller-readable until copied.
        let iid = match unsafe { copied_iid(kind, iid) } {
            Ok(value) => value,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        if let Err(failure) = target.preflight_get(kind) {
            return return_failure(failure, out_diagnostics);
        }
        delay_controlled_crud_checkpoint();
        if let Err(diagnostic) = control.checkpoint(&type_id) {
            return return_execution_error(diagnostic, out_diagnostics);
        }
        let reservation = match ReservedBox::try_new(AllocationSite::ProjectedThingHandle) {
            Ok(value) => value,
            Err(_) => return return_execution_error(allocation_exhausted(), out_diagnostics),
        };
        match target.run_get_controlled(kind, &type_id, &iid, control) {
            Ok(Some(thing)) => {
                store_thing(target.package_state(), thing, reservation, out_thing);
                TypeBridgeStatus::Ok
            }
            Ok(None) => TypeBridgeStatus::Ok,
            Err(failure) => return_failure(failure, out_diagnostics),
        }
    })
}

pub(crate) unsafe fn run_delete_call_controlled(
    kind: CrudKind,
    target: WriteTarget<'_>,
    prepared: PreparedDiagnosticsOutput,
    model: *const TypeBridgeProjectedTokenV1,
    iid: *const TypeBridgeIid,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
) -> TypeBridgeStatus {
    let out_diagnostics = prepared.diagnostics;
    guarded(|| {
        // SAFETY: policy CRUD preflight fenced both optional outer inputs.
        let control = match unsafe {
            controlled_crud_call(target.answer_ceiling(), limits, cancellation)
        } {
            Ok(call) => ProjectedBatchInvocationControl::capture(call.limits, call.cancellation),
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        // SAFETY: generated token storage is caller-readable for this call.
        let type_id = match unsafe { resolve_model(kind, target.package_state(), model) } {
            Ok(value) => value,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        // SAFETY: the bounded byte view remains caller-readable until copied.
        let iid = match unsafe { copied_iid(kind, iid) } {
            Ok(value) => value,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        delay_controlled_crud_checkpoint();
        if let Err(diagnostic) = control.checkpoint() {
            return return_execution_error(diagnostic, out_diagnostics);
        }
        match target.run_delete_controlled(kind, &type_id, &iid, control) {
            Ok(()) => TypeBridgeStatus::Ok,
            Err(failure) => return_failure(failure, out_diagnostics),
        }
    })
}

pub(crate) unsafe fn run_count_call_controlled(
    kind: CrudKind,
    target: ReadTarget<'_>,
    prepared: PreparedCountOutputs,
    model: *const TypeBridgeProjectedTokenV1,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
) -> TypeBridgeStatus {
    let PreparedCountOutputs {
        count: out_count,
        diagnostics: out_diagnostics,
    } = prepared;
    guarded(|| {
        // SAFETY: policy CRUD preflight fenced both optional outer inputs.
        let control =
            match unsafe { controlled_crud_call(target.answer_ceiling(), limits, cancellation) } {
                Ok(call) => ProjectedCrudInvocationControl::capture(call.limits, call.cancellation),
                Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
            };
        // SAFETY: generated token storage is caller-readable for this call.
        let type_id = match unsafe { resolve_model(kind, target.package_state(), model) } {
            Ok(value) => value,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        delay_controlled_crud_checkpoint();
        if let Err(diagnostic) = control.checkpoint(&type_id) {
            return return_execution_error(diagnostic, out_diagnostics);
        }
        match target.run_count_controlled(kind, &type_id, control) {
            Ok(count) => {
                // SAFETY: the output was initialized and remains caller-writable.
                unsafe { out_count.write(count) };
                TypeBridgeStatus::Ok
            }
            Err(failure) => return_failure(failure, out_diagnostics),
        }
    })
}
