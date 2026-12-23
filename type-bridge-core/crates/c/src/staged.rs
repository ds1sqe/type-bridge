//! Deferred step transactions send work to the provider at commit.
//!
//! Every entry point validates like the 1.6 transaction entry points: output
//! slots may be unaligned; outputs that overlap each other, an input buffer,
//! a live input handle or bytes that handle retains are rejected with
//! `INVALID_ARGUMENT` before anything is written; otherwise every non-null
//! output is cleared before any other check, so it is initialized on every
//! path.

use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use tracing::Instrument as _;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::sdk_diagnostic::{SdkDiagnosticMessage, SdkExecutionDiagnostic};
use type_bridge_orm::session::staged::{
    PendingError, Transaction, TransactionKind, TransactionOptions,
};

use crate::abi::{TypeBridgeStatus, guarded};
use crate::execution_diagnostic::{TypeBridgeExecutionDiagnostics, return_execution_error};
use crate::generated_preflight::{DirectOutputPreflight, direct_output_preflight};
use crate::query::{StagedProxyGuard, TypeBridgeProxyConnection};
use crate::runtime::{
    StagedDatabaseGuard, TypeBridgeDatabase, check_database_borrowed_ranges,
    poisoned_transaction_diagnostic,
};

/// Opaque deferred transaction: a reusable logical transaction. Commit and
/// rollback keep it; only close releases it.
pub struct TypeBridgeStagedTransaction {
    transaction: Transaction,
    // Set while a commit runs and left set by a contained panic, so a
    // half-run commit admits only rollback and close.
    poisoned: bool,
    // Dropped after the transaction so the database stays busy until then.
    owner: StagedOwner,
    /// The owner's limits, which bound each staged statement's answer.
    limits: type_bridge_orm::QueryExecutionResourceLimits,
    /// The owner's cancellation, which interrupts the commit.
    cancellation: type_bridge_orm::AnswerCancellation,
}

/// What a staged transaction runs on: a direct database, or a proxy
/// connection's I/O runtime.
pub(crate) enum StagedOwner {
    Database(StagedDatabaseGuard),
    Proxy(StagedProxyGuard),
}

impl StagedOwner {
    fn package_state(&self) -> &Arc<crate::abi::SchemaPackageState> {
        match self {
            Self::Database(guard) => guard.package_state(),
            Self::Proxy(guard) => guard.package_state(),
        }
    }

    fn query_limits(&self) -> &crate::query::NamedQueryLimits {
        match self {
            Self::Database(guard) => guard.query_limits(),
            Self::Proxy(guard) => guard.query_limits(),
        }
    }

    fn projected_origin(&self) -> type_bridge_orm::ProjectedQueryOrigin {
        match self {
            Self::Database(guard) => guard.projected_origin(),
            Self::Proxy(_) => type_bridge_orm::ProjectedQueryOrigin::remote_unbound(),
        }
    }

    fn debug_dispatch(&self) -> Option<tracing::Dispatch> {
        match self {
            Self::Database(guard) => guard.debug_dispatch(),
            Self::Proxy(_) => None,
        }
    }
    pub(crate) fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        match self {
            Self::Database(guard) => guard.block_on(future),
            Self::Proxy(guard) => guard.block_on(future),
        }
    }

    pub(crate) fn check_borrowed_ranges(
        &self,
        preflight: &DirectOutputPreflight,
    ) -> Result<(), TypeBridgeStatus> {
        match self {
            Self::Database(guard) => guard.check_borrowed_ranges(preflight),
            Self::Proxy(guard) => guard.check_borrowed_ranges(preflight),
        }
    }
}

impl TypeBridgeStagedTransaction {
    pub(crate) fn package_state(&self) -> &Arc<crate::abi::SchemaPackageState> {
        self.owner.package_state()
    }
    /// Open a deferred transaction on a direct database.
    pub(crate) fn open_database(
        database: &TypeBridgeDatabase,
        options: TransactionOptions,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let (transaction, guard) = database.staged_transaction(options)?;
        Ok(Self {
            transaction,
            poisoned: false,
            owner: StagedOwner::Database(guard),
            limits: database.answer_ceiling(),
            cancellation: database.cancellation(),
        })
    }

    /// Open a deferred transaction on a proxy connection.
    pub(crate) fn open_proxy(
        proxy: &TypeBridgeProxyConnection,
        options: TransactionOptions,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let (transaction, guard) = proxy.staged_transaction(options)?;
        Ok(Self {
            transaction,
            poisoned: false,
            owner: StagedOwner::Proxy(guard),
            limits: proxy.answer_limits(),
            cancellation: proxy.cancellation(),
        })
    }

    /// The connection target this transaction's models come from.
    pub(crate) fn projected_origin(&self) -> type_bridge_orm::ProjectedQueryOrigin {
        self.owner.projected_origin()
    }

    /// The limits its statements' answers are held to.
    pub(crate) fn answer_limits(&self) -> type_bridge_orm::QueryExecutionResourceLimits {
        self.limits
    }

    /// The query limits the owner's connection named.
    pub(crate) fn query_limits(&self) -> &crate::query::NamedQueryLimits {
        self.owner.query_limits()
    }

    /// Commit every staged statement. A commit that panics leaves the
    /// transaction poisoned: only rollback and close admit it then.
    pub(crate) fn commit_now(
        &mut self,
        span: &tracing::Span,
    ) -> Result<(), SdkExecutionDiagnostic> {
        if self.poisoned {
            return Err(poisoned_transaction_diagnostic());
        }
        self.poisoned = true;
        let limits = type_bridge_orm::MatchExecutionLimits::from_policy(
            self.limits,
            self.cancellation.clone(),
        );
        let outcome = self.owner.block_on(
            self.transaction
                .commit_with_policy(
                    type_bridge_orm::QueryExecutionDeadline::from_timeout(
                        type_bridge_orm::QueryTimeout::NONE,
                    ),
                    &limits,
                )
                // The provider may poll on another thread; the span follows it.
                .instrument(span.clone()),
        );
        self.poisoned = false;
        outcome.map_err(|error| error.diagnostic())
    }

    /// Close (and roll back) the transaction.
    pub(crate) fn close(mut self) {
        let _ = self.transaction.close();
    }

    /// Stage a step program under this transaction's debug listener.
    pub(crate) fn stage_step(
        &mut self,
        program: &type_bridge_orm::step_program::StepProgram,
    ) -> Result<type_bridge_orm::step_program::StagedStep, SdkExecutionDiagnostic> {
        if self.poisoned {
            return Err(poisoned_transaction_diagnostic());
        }
        let limits = self.limits;
        match self.owner.debug_dispatch() {
            Some(dispatch) => tracing::dispatcher::with_default(&dispatch, || {
                program.stage(&mut self.transaction, limits)
            }),
            None => program.stage(&mut self.transaction, limits),
        }
        .map_err(|error| pending_diagnostic(&error))
    }
}
pub const TYPE_BRIDGE_TRANSACTION_READ: u32 = 1;
pub const TYPE_BRIDGE_TRANSACTION_WRITE: u32 = 2;

pub(crate) fn invalid(code: ErrorCode, message: &'static str) -> SdkExecutionDiagnostic {
    let message = SdkDiagnosticMessage::new(message).expect("static message is canonical");
    SdkExecutionDiagnostic::new(code, message)
}

pub(crate) fn contract_error(
    diagnostic: &Diagnostic,
    message: &'static str,
) -> SdkExecutionDiagnostic {
    type_bridge_orm::with_contract_details(invalid(diagnostic.code(), message), diagnostic)
}

pub(crate) fn pending_diagnostic(error: &PendingError) -> SdkExecutionDiagnostic {
    match error {
        PendingError::Failed { diagnostic, .. } | PendingError::Refused { diagnostic, .. } => {
            diagnostic.as_ref().clone()
        }
        PendingError::InvalidPlan(diagnostic) => {
            contract_error(diagnostic, "the plan cannot be staged")
        }
        PendingError::NotAllowedInKind(diagnostic) => contract_error(
            diagnostic,
            "the plan is not allowed in this transaction kind",
        ),
        PendingError::ReadOnly => invalid(
            ErrorCode::STAGED_READ_ONLY,
            "a read transaction cannot stage a write plan",
        ),
        PendingError::NotCommitted => invalid(
            ErrorCode::STAGED_NOT_COMMITTED,
            "the staged answer is read after commit",
        ),
        // What happened to the statement, as every binding reports it.
        PendingError::RolledBack => error
            .sdk_diagnostic()
            .unwrap_or_else(SdkExecutionDiagnostic::internal_failure),
        _ => invalid(
            ErrorCode::STAGED_TRANSACTION_LIFECYCLE,
            "the staged transaction is no longer usable",
        ),
    }
}

fn check_object<T>(
    preflight: &DirectOutputPreflight,
    pointer: *const T,
) -> Result<(), TypeBridgeStatus> {
    if pointer.is_null() {
        return Ok(());
    }
    preflight.check_bytes(pointer.cast(), size_of::<T>())
}

/// # Safety
/// A non-null `transaction` is a live handle.
pub(crate) unsafe fn check_transaction(
    preflight: &DirectOutputPreflight,
    transaction: *const TypeBridgeStagedTransaction,
) -> Result<(), TypeBridgeStatus> {
    check_object(preflight, transaction)?;
    if !transaction.is_null() {
        // SAFETY: the complete live handle was fenced above.
        unsafe { &*transaction }
            .owner
            .check_borrowed_ranges(preflight)?;
    }
    Ok(())
}

/// Fence one handle constructor's two outputs against each other and its
/// inputs, then clear both. Nothing is written when the fence fails.
///
/// # Safety
/// Each non-null output names one writable, possibly unaligned, pointer slot.
pub(crate) unsafe fn prepare_handle_outputs<T>(
    out_handle: *mut *mut T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    inputs: impl FnOnce(&DirectOutputPreflight) -> Result<(), TypeBridgeStatus>,
) -> Result<(), TypeBridgeStatus> {
    let outputs = direct_output_preflight(&[
        (out_handle.cast(), size_of::<*mut T>()),
        (
            out_diagnostics.cast(),
            size_of::<*mut TypeBridgeExecutionDiagnostics>(),
        ),
    ])?;
    inputs(&outputs)?;
    if !out_handle.is_null() {
        // SAFETY: the slot is writable and overlaps no input or other output.
        unsafe { out_handle.write_unaligned(ptr::null_mut()) };
    }
    if !out_diagnostics.is_null() {
        // SAFETY: as above.
        unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    }
    if out_handle.is_null() || out_diagnostics.is_null() {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    Ok(())
}

/// Fence a commit's diagnostics output against the live handle and the
/// bytes it retains, then clear it.
///
/// # Safety
/// A non-null `transaction` is a live handle; a non-null diagnostics slot is
/// writable and may be unaligned.
unsafe fn prepare_commit_outputs(
    transaction: *const TypeBridgeStagedTransaction,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<(), TypeBridgeStatus> {
    let outputs = direct_output_preflight(&[(
        out_diagnostics.cast(),
        size_of::<*mut TypeBridgeExecutionDiagnostics>(),
    )])?;
    // SAFETY: a non-null transaction names a live handle by contract.
    unsafe { check_transaction(&outputs, transaction) }?;
    if out_diagnostics.is_null() {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    // SAFETY: the slot is writable and overlaps no fenced input.
    unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    if transaction.is_null() {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    Ok(())
}

/// # Safety
/// A non-null slot is readable and writable (possibly unaligned) and holds
/// null or a handle this library allocated.
pub(crate) unsafe fn free_slot<T>(slot: *mut *mut T) {
    if slot.is_null() {
        return;
    }
    // SAFETY: the caller contract above.
    let value = unsafe { slot.read_unaligned() };
    if value.is_null() {
        return;
    }
    // SAFETY: as above; the slot is cleared before the handle drops.
    unsafe { slot.write_unaligned(ptr::null_mut()) };
    let _ = guarded(|| {
        // SAFETY: the slot owned this handle and no longer names it.
        drop(unsafe { Box::from_raw(value) });
        TypeBridgeStatus::Ok
    });
}

/// Open one deferred transaction. No provider transaction opens until commit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_database_transaction(
    database: *const TypeBridgeDatabase,
    kind: u32,
    out_transaction: *mut *mut TypeBridgeStagedTransaction,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        check_object(outputs, database)?;
        if !database.is_null() {
            // SAFETY: the complete database handle was fenced above.
            check_database_borrowed_ranges(outputs, unsafe { &*database })?;
        }
        Ok(())
    };
    // SAFETY: the outputs are fenced against the database and its retained
    // package and server-version bytes first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_transaction, out_diagnostics, inputs) }
    {
        return status;
    }
    guarded(|| {
        let kind = match kind {
            TYPE_BRIDGE_TRANSACTION_READ => TransactionKind::Read,
            TYPE_BRIDGE_TRANSACTION_WRITE => TransactionKind::Write,
            _ => return TypeBridgeStatus::InvalidArgument,
        };
        if database.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: a non-null database is a live handle by contract.
        let database = unsafe { &*database };
        let handle = match TypeBridgeStagedTransaction::open_database(
            database,
            TransactionOptions::default().with_kind(kind),
        ) {
            Ok(transaction) => Box::new(transaction),
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        // SAFETY: the output slot was fenced and initialized above.
        unsafe { out_transaction.write_unaligned(Box::into_raw(handle)) };
        TypeBridgeStatus::Ok
    })
}

/// Open one deferred transaction on a proxy connection. The server's staged
/// advertisement is fetched now and must name the connection's executor and
/// reply key; nothing else is sent until commit, which is one signed
/// exchange carrying every staged plan. The transaction may outlive the
/// connection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_transaction(
    proxy: *const TypeBridgeProxyConnection,
    kind: u32,
    out_transaction: *mut *mut TypeBridgeStagedTransaction,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        check_object(outputs, proxy)?;
        if !proxy.is_null() {
            // SAFETY: the complete connection handle was fenced above.
            unsafe { &*proxy }.check_borrowed_ranges(outputs)?;
        }
        Ok(())
    };
    // SAFETY: the outputs are fenced against the connection and its retained
    // package bytes first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_transaction, out_diagnostics, inputs) }
    {
        return status;
    }
    guarded(|| {
        let kind = match kind {
            TYPE_BRIDGE_TRANSACTION_READ => TransactionKind::Read,
            TYPE_BRIDGE_TRANSACTION_WRITE => TransactionKind::Write,
            _ => return TypeBridgeStatus::InvalidArgument,
        };
        if proxy.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: a non-null connection is a live handle by contract.
        let proxy = unsafe { &*proxy };
        let handle = match TypeBridgeStagedTransaction::open_proxy(
            proxy,
            TransactionOptions::default().with_kind(kind),
        ) {
            Ok(transaction) => Box::new(transaction),
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        // SAFETY: the output slot was fenced and initialized above.
        unsafe { out_transaction.write_unaligned(Box::into_raw(handle)) };
        TypeBridgeStatus::Ok
    })
}

/// Commit every staged plan in one provider transaction. The handle stays
/// usable for new work on every outcome; after an unknown outcome (such as a
/// lost proxy reply) the caller reads the database to learn whether it
/// applied. Nothing staged is a no-op success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_transaction_commit(
    transaction: *mut TypeBridgeStagedTransaction,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe { finish_commit(transaction, out_diagnostics) }
}

unsafe fn finish_commit(
    transaction: *mut TypeBridgeStagedTransaction,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let entry = crate::perf_stages::entry();
    let _entered = entry.enter();
    // SAFETY: forwarded handle and diagnostics slot contract.
    if let Err(status) = unsafe { prepare_commit_outputs(transaction, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        // SAFETY: a non-null handle is live and not shared across threads by contract.
        let handle = unsafe { &mut *transaction };
        match handle.commit_now(&entry) {
            Ok(()) => TypeBridgeStatus::Ok,
            Err(diagnostic) => return_execution_error(diagnostic, out_diagnostics),
        }
    })
}

/// Discard every staged plan; the handle stays
/// usable and a poisoned handle recovers. A null handle is `INVALID_ARGUMENT`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_transaction_rollback(
    transaction: *mut TypeBridgeStagedTransaction,
) -> TypeBridgeStatus {
    if transaction.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: a non-null handle is live and not shared across threads by contract.
        let handle = unsafe { &mut *transaction };
        // Deferred: nothing reached the provider. Only a closed transaction
        // refuses, and close also frees the handle.
        match handle.transaction.rollback() {
            Ok(()) => {
                handle.poisoned = false;
                TypeBridgeStatus::Ok
            }
            Err(_) => TypeBridgeStatus::ExecutionFailed,
        }
    })
}

/// Close (and roll back) a staged transaction. A null slot is a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_transaction_close(
    transaction: *mut *mut TypeBridgeStagedTransaction,
) {
    if transaction.is_null() {
        return;
    }
    // SAFETY: the owner slot is readable by contract.
    let value = unsafe { transaction.read_unaligned() };
    if value.is_null() {
        return;
    }
    // SAFETY: the owner slot is writable; it is cleared before the drop.
    unsafe { transaction.write_unaligned(ptr::null_mut()) };
    let _ = guarded(|| {
        // SAFETY: the slot owned this live handle.
        let mut handle = unsafe { Box::from_raw(value) };
        let _ = handle.transaction.close();
        TypeBridgeStatus::Ok
    });
}

pub(crate) fn answer_status(error: &PendingError) -> TypeBridgeStatus {
    match error {
        PendingError::NotCommitted => TypeBridgeStatus::InUse,
        // The commit already reported the typed failure; rollback and close
        // discarded the answer for good.
        _ => TypeBridgeStatus::ExecutionFailed,
    }
}

/// # Safety
/// Both output slots must already be fenced and initialized.
pub(crate) unsafe fn publish_canonical_bytes(
    bytes: Result<Vec<u8>, SdkExecutionDiagnostic>,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(error) => return return_execution_error(error, out_diagnostics),
    };
    let handle = match crate::allocation::try_box(
        crate::allocation::AllocationSite::CanonicalBytesHandle,
        crate::canonical_archive::TypeBridgeCanonicalBytes { bytes },
    ) {
        Ok(handle) => handle,
        Err(_) => {
            return return_execution_error(
                crate::allocation::allocation_exhausted(),
                out_diagnostics,
            );
        }
    };
    // SAFETY: the output slot was fenced and initialized by the caller.
    unsafe { out_bytes.write_unaligned(Box::into_raw(handle)) };
    TypeBridgeStatus::Ok
}

#[cfg(test)]
mod tests {
    mod step_tests;
    /// Category, path count and detail keys as an ABI 1.6 consumer reads them.
    fn c_shape(handle: *const TypeBridgeExecutionDiagnostics) -> (u32, usize, Vec<String>) {
        let mut view = empty_diagnostic_view();
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_get_v1(handle, 0, &mut view) },
            TypeBridgeStatus::Ok
        );
        let keys = (0..view.detail_count)
            .map(|index| {
                let mut detail = empty_detail_view();
                assert_eq!(
                    unsafe {
                        type_bridge_execution_diagnostics_detail_get_v1(
                            handle,
                            0,
                            index,
                            &mut detail,
                        )
                    },
                    TypeBridgeStatus::Ok
                );
                let key = unsafe { std::slice::from_raw_parts(detail.key.data, detail.key.length) };
                String::from_utf8(key.to_vec()).unwrap()
            })
            .collect();
        (view.category as u32, view.path_count, keys)
    }

    use std::sync::Mutex;

    use type_bridge_contract::capability::CapabilityId;
    use type_bridge_contract::query_plan::query_plan_capability_vocabulary;
    use type_bridge_contract::query_remote::{
        CAP_QUERY_REMOTE_ANSWER_DIMENSIONS, CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_WRITE,
    };
    use type_bridge_contract::query_remote::{
        RemoteCapabilities, RemoteExecutorBinding, RemoteSigningPublicKey,
    };
    use type_bridge_contract::sdk_diagnostic::{SdkCommitFailureOutcome, SdkProviderOperation};
    use type_bridge_orm::session::backend::QueryResult;
    use type_bridge_orm::{ClassifiedCommitError, CommitFailureCertainty, TxType};

    use super::*;
    use crate::TypeBridgeByteView;
    use crate::execution_diagnostic::{
        empty_detail_view, empty_diagnostic_view, execution_diagnostics_handle,
        type_bridge_execution_diagnostics_close, type_bridge_execution_diagnostics_detail_get_v1,
        type_bridge_execution_diagnostics_get_v1,
    };
    use crate::runtime::type_bridge_database_close;
    use crate::test_support::{
        COMMIT_CONFLICT, COMMIT_CONFLICT_MESSAGE, COMMIT_PANIC, COMMIT_SUCCESS, COMMIT_UNKNOWN,
        Fixture, Response, close_diagnostics, diagnostic, fixture,
    };

    const HEADER: &str = include_str!("../include/typebridge/type_bridge.h");
    type Diagnostics = *mut TypeBridgeExecutionDiagnostics;
    fn open(fixture: &Fixture, kind: u32) -> *mut TypeBridgeStagedTransaction {
        let mut transaction = ptr::dangling_mut();
        let mut diagnostics = ptr::dangling_mut();
        let status = unsafe {
            type_bridge_database_transaction(
                &*fixture.database,
                kind,
                &mut transaction,
                &mut diagnostics,
            )
        };
        assert_eq!(status, TypeBridgeStatus::Ok);
        assert!(diagnostics.is_null());
        transaction
    }

    fn rows(count: usize) -> Response {
        Response::Result(QueryResult::Rows(
            (0..count)
                .map(|row| serde_json::json!({ "row": row, "account": {"kind":"thing", "iid":format!("0x{:02x}", row + 1), "type_id":{"kind":"entity", "label":"account"}} }))
                .collect(),
        ))
    }

    fn commit(transaction: *mut TypeBridgeStagedTransaction) -> (TypeBridgeStatus, Diagnostics) {
        let mut diagnostics = ptr::dangling_mut();
        let status =
            unsafe { type_bridge_staged_transaction_commit(transaction, &mut diagnostics) };
        (status, diagnostics)
    }

    fn close_database(database: &mut *mut TypeBridgeDatabase) -> TypeBridgeStatus {
        let mut diagnostics = ptr::dangling_mut();
        let status = unsafe { type_bridge_database_close(database, &mut diagnostics) };
        if !diagnostics.is_null() {
            close_diagnostics(&mut diagnostics);
        }
        status
    }

    #[test]
    fn kind_values_match_the_header() {
        for (name, value) in [
            (
                "TYPE_BRIDGE_TRANSACTION_READ 1u",
                TYPE_BRIDGE_TRANSACTION_READ,
            ),
            (
                "TYPE_BRIDGE_TRANSACTION_WRITE 2u",
                TYPE_BRIDGE_TRANSACTION_WRITE,
            ),
        ] {
            assert!(HEADER.contains(&format!("#define {name}")), "{name}");
            assert!(name.ends_with(&format!(" {value}u")));
        }
    }

    #[test]
    fn proxy_transaction_refuses_a_null_connection_and_clears_its_outputs() {
        let mut transaction = ptr::dangling_mut::<TypeBridgeStagedTransaction>();
        let mut diagnostics = ptr::dangling_mut::<TypeBridgeExecutionDiagnostics>();
        for kind in [TYPE_BRIDGE_TRANSACTION_WRITE, 0] {
            // SAFETY: both output slots are live locals.
            let status = unsafe {
                type_bridge_proxy_connection_transaction(
                    ptr::null(),
                    kind,
                    &mut transaction,
                    &mut diagnostics,
                )
            };
            assert_eq!(status, TypeBridgeStatus::InvalidArgument);
            assert!(transaction.is_null() && diagnostics.is_null());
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
        let surfaced = pending_diagnostic(&error);
        assert!(
            !serde_json::to_string(&surfaced.host_json())
                .unwrap()
                .contains("signed-server-secret")
        );
        assert_eq!(surfaced.code().as_str(), "commit_outcome_unknown");
    }
}
