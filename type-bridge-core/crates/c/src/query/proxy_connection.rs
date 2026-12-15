//! Built-in proxy connection: terminals run against a TypeBridge server
//! through the same execute call shape as a database or read transaction.

use std::path::PathBuf;
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_orm::{ProxyEndpoint, ProxyQueryConnection, QueryTarget, TlsPolicy};

use super::*;
use crate::policy::parse_common_limits;
use crate::policy::{TLS_CUSTOM_ROOT_CA, TLS_DISABLED, TLS_NATIVE_ROOTS};

const PROXY_CONNECTION_OPTIONS_VERSION: u32 = 1;
const PROXY_ENDPOINT_BYTES_MAX: usize = 4096;
const PROXY_CUSTOM_ROOT_PATH_BYTES_MAX: usize = 4096;
const PROXY_HEADER_COUNT_MAX: usize = 64;
const PROXY_HEADER_BYTES_MAX: usize = 8192;

/// One request header sent with every proxy request.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TypeBridgeProxyHeaderV1 {
    /// Header name bytes.
    pub name: TypeBridgeByteView,
    /// Header value bytes.
    pub value: TypeBridgeByteView,
}

/// Version-1 proxy connection options; every view is copied during open.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TypeBridgeProxyConnectionOptionsV1 {
    /// Exact `size_of` this structure.
    pub struct_size: u32,
    /// Exact options version.
    pub version: u32,
    /// Server base URL such as `http://localhost:8080`.
    pub endpoint: TypeBridgeByteView,
    /// One of the `TYPE_BRIDGE_TLS_*` modes.
    pub tls_mode: u32,
    /// Must be zero.
    pub reserved0: u32,
    /// Custom-root PEM path; empty outside custom-root mode.
    pub custom_root_ca_path: TypeBridgeByteView,
    /// Request headers, or null when `header_count` is zero.
    pub headers: *const TypeBridgeProxyHeaderV1,
    /// Number of request headers.
    pub header_count: usize,
    /// Pinned advertisement; empty fetches it from the server.
    pub pinned_advertisement: TypeBridgeByteView,
    /// Limits bounding the open itself; null selects defaults.
    pub connection_limits: *const TypeBridgeQueryExecutionLimitsV1,
    /// Ceiling for every terminal on the connection; null selects defaults.
    pub answer_limits: *const TypeBridgeQueryExecutionLimitsV1,
    /// Finite delivery window; zero selects 60000 ms. Does not limit execution.
    pub admission_window_milliseconds: u64,
    /// Must be zero.
    pub reserved: [u64; 4],
}

/// Opaque connection to a TypeBridge server bound to one schema package.
pub struct TypeBridgeProxyConnection {
    package: Arc<SchemaPackageState>,
    // Shared with the handles derived by `type_bridge_proxy_connection_with_limits`.
    connection: Arc<ProxyQueryConnection>,
    // Shared with the staged transactions opened on this connection, which
    // may outlive it.
    runtime: Arc<tokio::runtime::Runtime>,
    /// Limits tighter than the connection's, on a derived handle.
    limits: Option<type_bridge_orm::QueryExecutionResourceLimits>,
    /// Set by `type_bridge_proxy_connection_with_cancellation`: interrupts
    /// this handle's step statements and transactions.
    cancellation: Option<type_bridge_orm::AnswerCancellation>,
}

/// What a staged transaction opened on a proxy connection keeps: the I/O
/// runtime its commit runs on and the package whose bytes it retains.
pub(crate) struct StagedProxyGuard {
    runtime: Arc<tokio::runtime::Runtime>,
    package: Arc<SchemaPackageState>,
}

impl StagedProxyGuard {
    pub(crate) fn package_state(&self) -> &Arc<SchemaPackageState> {
        &self.package
    }
    pub(crate) fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    pub(crate) fn check_borrowed_ranges(
        &self,
        preflight: &DirectOutputPreflight,
    ) -> Result<(), TypeBridgeStatus> {
        preflight.check_package_borrowed_ranges(&self.package)
    }
}

impl TypeBridgeProxyConnection {
    pub(crate) fn package_state(&self) -> &Arc<SchemaPackageState> {
        &self.package
    }
    pub(crate) fn manager_target(&self) -> type_bridge_orm::QueryTarget<'_> {
        type_bridge_orm::QueryTarget::Proxy(&self.connection)
    }
    pub(crate) fn manager_block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    pub(super) fn new(
        package: Arc<SchemaPackageState>,
        connection: ProxyQueryConnection,
        runtime: Arc<tokio::runtime::Runtime>,
    ) -> Self {
        Self {
            package,
            connection: Arc::new(connection),
            runtime,
            limits: None,
            cancellation: None,
        }
    }

    /// The token this handle's step statements and transactions answer to.
    pub(crate) fn cancellation(&self) -> type_bridge_orm::AnswerCancellation {
        self.cancellation.clone().unwrap_or_default()
    }

    /// The limits this handle's statements run under: the connection's, or
    /// the tighter ones of a derived handle.
    pub(crate) fn answer_limits(&self) -> type_bridge_orm::QueryExecutionResourceLimits {
        self.limits
            .unwrap_or_else(|| self.connection.answer_limits())
    }

    pub(crate) fn check_borrowed_ranges(
        &self,
        preflight: &DirectOutputPreflight,
    ) -> Result<(), TypeBridgeStatus> {
        preflight.check_package_borrowed_ranges(&self.package)
    }

    pub(crate) fn raw_transaction(
        &self,
        kind: type_bridge_orm::TxType,
    ) -> Result<
        (
            type_bridge_orm::session::raw::RawTransaction,
            StagedProxyGuard,
        ),
        type_bridge_orm::session::raw::RawQueryError,
    > {
        Ok((
            self.connection.raw_transaction(kind)?,
            StagedProxyGuard {
                runtime: Arc::clone(&self.runtime),
                package: Arc::clone(&self.package),
            },
        ))
    }

    /// Open a staged transaction whose commit is one signed exchange with
    /// the server; the staged advertisement is fetched now.
    pub(crate) fn staged_transaction(
        &self,
        options: type_bridge_orm::session::staged::TransactionOptions,
    ) -> Result<
        (
            type_bridge_orm::session::staged::Transaction,
            StagedProxyGuard,
        ),
        SdkExecutionDiagnostic,
    > {
        let mut options = options;
        if let Some(limits) = self.limits {
            // The connection tightens these again when it stages them.
            options.collect_phase_timestamps |= limits.collect_phase_timestamps;
            options.timeout = Some(
                options
                    .timeout
                    .unwrap_or(limits.timeout_milliseconds)
                    .constrained_by(limits.timeout_milliseconds),
            );
        }
        let cancellation = self.cancellation();
        options.answer_limits.answer.cancellation = cancellation.clone();
        let transaction = self
            .runtime
            .block_on(self.connection.staged_transaction(options, &cancellation))?;
        Ok((
            transaction,
            StagedProxyGuard {
                runtime: Arc::clone(&self.runtime),
                package: Arc::clone(&self.package),
            },
        ))
    }
}

struct CopiedOptions {
    endpoint: ProxyEndpoint,
    advertisement: Option<Vec<u8>>,
    connection_limits: QueryExecutionResourceLimits,
    answer_limits: QueryExecutionResourceLimits,
    admission_window_milliseconds: std::num::NonZeroU64,
    caller_item_limit: Option<u64>,
}

unsafe fn copied_text(
    view: TypeBridgeByteView,
    max: usize,
    code_text: ErrorCode,
    text: &'static str,
) -> Result<String, SdkExecutionDiagnostic> {
    if view.length > max || (view.length != 0 && view.data.is_null()) {
        return Err(SdkExecutionDiagnostic::new(code_text, message(text)));
    }
    // SAFETY: preflighted caller range, retained immutable for the call.
    let bytes = unsafe { copy_query_bytes(view, AllocationSite::ProxyConnectionBytes) }
        .map_err(|_| allocation_exhausted())?;
    String::from_utf8(bytes).map_err(|_| SdkExecutionDiagnostic::new(code_text, message(text)))
}

unsafe fn read_limits(
    limits: *const TypeBridgeQueryExecutionLimitsV1,
) -> Result<QueryExecutionResourceLimits, SdkExecutionDiagnostic> {
    let snapshot = if limits.is_null() {
        None
    } else {
        // SAFETY: the complete descriptor was preflighted; unaligned read.
        Some(unsafe { limits.read_unaligned() })
    };
    // A proxy connection opened without limits runs at the proxy (wire)
    // defaults.
    parse_common_limits(snapshot, type_bridge_orm::AnswerTransport::Proxy)
}

/// Validate and copy every option before any I/O.
unsafe fn copy_options(
    options: &TypeBridgeProxyConnectionOptionsV1,
) -> Result<CopiedOptions, SdkExecutionDiagnostic> {
    if options.struct_size as usize != size_of::<TypeBridgeProxyConnectionOptionsV1>()
        || options.version != PROXY_CONNECTION_OPTIONS_VERSION
        || options.reserved0 != 0
        || options.reserved != [0; 4]
    {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::C_PROXY_OPTIONS_LAYOUT_INVALID,
            message("The proxy connection options layout is invalid"),
        ));
    }
    // SAFETY: limits descriptors were preflighted.
    let connection_limits = unsafe { read_limits(options.connection_limits) }?;
    // SAFETY: limits descriptors were preflighted.
    let answer_limits = unsafe { read_limits(options.answer_limits) }?;
    // SAFETY: preflighted caller range.
    let url = unsafe {
        copied_text(
            options.endpoint,
            PROXY_ENDPOINT_BYTES_MAX,
            ErrorCode::C_PROXY_ENDPOINT_INVALID,
            "The proxy endpoint must be bounded UTF-8",
        )
    }?;
    if url.is_empty() {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::C_PROXY_ENDPOINT_INVALID,
            message("The proxy endpoint must be bounded UTF-8"),
        ));
    }
    let path_view = options.custom_root_ca_path;
    let tls = match options.tls_mode {
        TLS_DISABLED | TLS_NATIVE_ROOTS if path_view.length != 0 || !path_view.data.is_null() => {
            return Err(SdkExecutionDiagnostic::new(
                ErrorCode::C_PROXY_CUSTOM_ROOT_MUST_BE_EMPTY,
                message("The custom-root path must be empty outside custom-root TLS mode"),
            ));
        }
        TLS_DISABLED => TlsPolicy::disabled(),
        TLS_NATIVE_ROOTS => TlsPolicy::native_roots(),
        TLS_CUSTOM_ROOT_CA => {
            // SAFETY: preflighted caller range.
            let path = unsafe {
                copied_text(
                    path_view,
                    PROXY_CUSTOM_ROOT_PATH_BYTES_MAX,
                    ErrorCode::C_PROXY_CUSTOM_ROOT_PATH_INVALID,
                    "The custom-root path must be bounded UTF-8",
                )
            }?;
            TlsPolicy::custom_root(PathBuf::from(path))?
        }
        _ => {
            return Err(SdkExecutionDiagnostic::new(
                ErrorCode::C_PROXY_TLS_MODE_INVALID,
                message("The proxy TLS mode is invalid"),
            ));
        }
    };
    let mut endpoint = ProxyEndpoint::new(url).tls(tls);
    if options.header_count > PROXY_HEADER_COUNT_MAX
        || (options.header_count != 0 && options.headers.is_null())
    {
        return Err(SdkExecutionDiagnostic::new(
            ErrorCode::C_PROXY_HEADERS_INVALID,
            message("The proxy header array is invalid"),
        ));
    }
    for index in 0..options.header_count {
        // SAFETY: the complete header array was preflighted; unaligned read.
        let header = unsafe { options.headers.add(index).read_unaligned() };
        // SAFETY: preflighted caller ranges.
        let (name, value) = unsafe {
            (
                copied_text(
                    header.name,
                    PROXY_HEADER_BYTES_MAX,
                    ErrorCode::C_PROXY_HEADERS_INVALID,
                    "The proxy header array is invalid",
                )?,
                copied_text(
                    header.value,
                    PROXY_HEADER_BYTES_MAX,
                    ErrorCode::C_PROXY_HEADERS_INVALID,
                    "The proxy header array is invalid",
                )?,
            )
        };
        endpoint = endpoint.header(name, value);
    }
    let pinned = options.pinned_advertisement;
    let advertisement = if pinned.length == 0 && pinned.data.is_null() {
        None
    } else if pinned.length == 0 || pinned.data.is_null() {
        return Err(remote_advertisement_invalid());
    } else if pinned.length > MAX_REMOTE_ENVELOPE_BYTES {
        return Err(remote_advertisement_limit());
    } else {
        // SAFETY: preflighted caller range.
        Some(
            unsafe { copy_query_bytes(pinned, AllocationSite::QueryRemoteAdvertisementBytes) }
                .map_err(|_| allocation_exhausted())?,
        )
    };
    Ok(CopiedOptions {
        endpoint,
        advertisement,
        connection_limits,
        answer_limits,
        admission_window_milliseconds: std::num::NonZeroU64::new(
            options.admission_window_milliseconds,
        )
        .unwrap_or(
            std::num::NonZeroU64::new(
                type_bridge_contract::query_remote::DEFAULT_ADMISSION_WINDOW_MILLISECONDS,
            )
            .unwrap(),
        ),
        caller_item_limit: (!options.answer_limits.is_null()).then_some(answer_limits.items),
    })
}

/// Reject option ranges that overlap the caller's output slots.
unsafe fn preflight_options(
    preflight: &DirectOutputPreflight,
    options: &TypeBridgeProxyConnectionOptionsV1,
) -> Result<(), TypeBridgeStatus> {
    let mut views = vec![
        options.endpoint,
        options.custom_root_ca_path,
        options.pinned_advertisement,
    ];
    // SAFETY: complete limits descriptors only.
    unsafe { preflight_handle(preflight, options.connection_limits) }?;
    // SAFETY: complete limits descriptors only.
    unsafe { preflight_handle(preflight, options.answer_limits) }?;
    if !options.headers.is_null() && options.header_count <= PROXY_HEADER_COUNT_MAX {
        preflight.check_bytes(
            options.headers.cast(),
            options.header_count * size_of::<TypeBridgeProxyHeaderV1>(),
        )?;
        for index in 0..options.header_count {
            // SAFETY: the header array was preflighted above.
            let header = unsafe { options.headers.add(index).read_unaligned() };
            views.push(header.name);
            views.push(header.value);
        }
    }
    for view in views {
        if !view.data.is_null() && view.length != 0 {
            preflight.check_bytes(view.data.cast(), view.length)?;
        }
    }
    Ok(())
}

fn proxy_runtime() -> Result<tokio::runtime::Runtime, SdkExecutionDiagnostic> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| {
            SdkExecutionDiagnostic::new(
                ErrorCode::C_PROXY_RUNTIME_UNAVAILABLE,
                message("The proxy connection could not start its I/O runtime"),
            )
        })
}

/// Open one blocking connection to a TypeBridge server for `package`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_open_v1(
    package: *const TypeBridgeSchemaPackage,
    options: *const TypeBridgeProxyConnectionOptionsV1,
    cancellation: *const TypeBridgeCancellation,
    out_connection: *mut *mut TypeBridgeProxyConnection,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: unchanged version-1 options; the default override graph is empty.
    unsafe {
        proxy_connection_open_with_query_limits(
            package,
            options,
            ptr::null(),
            0,
            cancellation,
            out_connection,
            out_diagnostics,
        )
    }
}

/// Open a proxy connection with independent named query-limit overrides.
/// The server advertisement remains a tighten-only ceiling.
/// # Safety
/// Parent/options handles and named overrides are readable during the call;
/// writable output slots cannot overlap any borrowed input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_open_with_query_limits_v1(
    package: *const TypeBridgeSchemaPackage,
    options: *const TypeBridgeProxyConnectionOptionsV1,
    query_limits: *const TypeBridgeQueryLimitOverrideV1,
    query_limit_count: usize,
    cancellation: *const TypeBridgeCancellation,
    out_connection: *mut *mut TypeBridgeProxyConnection,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: the common constructor fences the complete borrowed graph.
    unsafe {
        proxy_connection_open_with_query_limits(
            package,
            options,
            query_limits,
            query_limit_count,
            cancellation,
            out_connection,
            out_diagnostics,
        )
    }
}

unsafe fn proxy_connection_open_with_query_limits(
    package: *const TypeBridgeSchemaPackage,
    options: *const TypeBridgeProxyConnectionOptionsV1,
    query_limits: *const TypeBridgeQueryLimitOverrideV1,
    query_limit_count: usize,
    cancellation: *const TypeBridgeCancellation,
    out_connection: *mut *mut TypeBridgeProxyConnection,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let preflight = match preflight_outputs(out_connection, out_diagnostics) {
        Ok(value) => value,
        Err(status) => return status,
    };
    for result in [
        // SAFETY: only complete outer objects are inspected before initialization.
        unsafe { preflight_handle(&preflight, package) },
        // SAFETY: only complete outer objects are inspected before initialization.
        unsafe { preflight_handle(&preflight, options) },
        // SAFETY: only complete outer objects are inspected before initialization.
        unsafe { preflight_handle(&preflight, cancellation) },
        // SAFETY: the override graph is caller-readable and fenced before output initialization.
        unsafe { check_query_limit_override_ranges(&preflight, query_limits, query_limit_count) },
    ] {
        if let Err(status) = result {
            return status;
        }
    }
    let options = if options.is_null() {
        None
    } else {
        // SAFETY: the complete options descriptor was preflighted; unaligned read.
        Some(unsafe { options.read_unaligned() })
    };
    if let Some(options) = &options
        // SAFETY: every option range is checked against the output slots.
        && let Err(status) = unsafe { preflight_options(&preflight, options) }
    {
        return status;
    }
    if !package.is_null()
        // SAFETY: caller retains one complete immutable package handle.
        && let Err(status) = preflight.check_package_borrowed_ranges(unsafe { &*package }.state())
    {
        return status;
    }
    // SAFETY: complete graph preflight precedes independent output initialization.
    if let Err(status) = unsafe { initialize_execution_outputs(out_connection, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if package.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: every named override range passed the output-alias fence.
        let query_limits = match unsafe { connection_query_limits(query_limits, query_limit_count) }
        {
            Ok(limits) => limits,
            Err(error) => return return_execution_error(error, out_diagnostics),
        };
        let Some(options) = options else {
            return return_execution_error(
                SdkExecutionDiagnostic::new(
                    ErrorCode::C_PROXY_OPTIONS_MISSING,
                    message("The proxy connection options are required"),
                ),
                out_diagnostics,
            );
        };
        let answer = if cancellation.is_null() {
            type_bridge_orm::AnswerCancellation::default()
        } else {
            // SAFETY: the complete cancellation handle was preflighted.
            unsafe { &*cancellation }.answer_cancellation()
        };
        // SAFETY: every option range was preflighted and is retained for the call.
        let copied = match unsafe { copy_options(&options) } {
            Ok(value) => value,
            Err(error) => return return_execution_error(error, out_diagnostics),
        };
        // SAFETY: caller retains the immutable package for the call.
        let package = unsafe { &*package }.state();
        let (authority, _registry) = match remote_authority(package) {
            Ok(value) => value,
            Err(error) => return return_execution_error(error, out_diagnostics),
        };
        let reservation = match ReservedBox::try_new(AllocationSite::ProxyConnectionHandle) {
            Ok(value) => value,
            Err(_) => return return_execution_error(allocation_exhausted(), out_diagnostics),
        };
        let runtime = match proxy_runtime() {
            Ok(value) => value,
            Err(error) => return return_execution_error(error, out_diagnostics),
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            runtime.block_on(ProxyQueryConnection::connect(
                &copied.endpoint,
                copied.advertisement,
                authority,
                copied.connection_limits,
                copied.answer_limits,
                &answer,
            ))
        }));
        let connection = match outcome {
            Ok(Ok(value)) => value
                .with_caller_item_limit(copied.caller_item_limit)
                .with_admission_window_milliseconds(copied.admission_window_milliseconds),
            Ok(Err(error)) => return return_execution_error(error, out_diagnostics),
            Err(_) => return TypeBridgeStatus::Panic,
        };
        let connection = match query_limits {
            Some(limits) => match connection.with_query_limits(limits) {
                Ok(connection) => connection,
                Err(_) => {
                    unreachable!("connection query limits were validated before provider I/O")
                }
            },
            None => connection,
        };
        let handle = reservation.initialize(TypeBridgeProxyConnection::new(
            Arc::clone(package),
            connection,
            Arc::new(runtime),
        ));
        // SAFETY: the output slot was preflighted and initialized.
        unsafe { out_connection.write_unaligned(Box::into_raw(handle)) };
        TypeBridgeStatus::Ok
    })
}

/// A handle over the same proxy connection whose statements and
/// transactions run under `limits`, clamped dimension by dimension to this
/// handle's own: a derived handle never widens its parent. It closes with
/// `type_bridge_proxy_connection_close`, before or after its parent.
/// # Safety
/// The connection and limits are readable; both output slots are writable,
/// distinct and disjoint from the inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_with_limits(
    proxy: *const TypeBridgeProxyConnection,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    out_proxy: *mut *mut TypeBridgeProxyConnection,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        if !limits.is_null() {
            outputs.check_bytes(limits.cast(), size_of::<TypeBridgeQueryExecutionLimitsV1>())?;
        }
        if !proxy.is_null() {
            outputs.check_bytes(proxy.cast(), size_of::<TypeBridgeProxyConnection>())?;
            // SAFETY: the complete connection handle was fenced above.
            unsafe { &*proxy }.check_borrowed_ranges(outputs)?;
        }
        Ok(())
    };
    // SAFETY: the outputs are fenced against the connection and limits first.
    if let Err(status) =
        unsafe { crate::staged::prepare_handle_outputs(out_proxy, out_diagnostics, inputs) }
    {
        return status;
    }
    if proxy.is_null() || limits.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: both inputs are live and were fenced above.
        let (proxy, limits) = (unsafe { &*proxy }, unsafe { limits.read_unaligned() });
        let limits = match crate::policy::parse_common_limits(
            Some(limits),
            type_bridge_orm::AnswerTransport::Proxy,
        ) {
            Ok(limits) => limits,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        let derived = TypeBridgeProxyConnection {
            package: Arc::clone(&proxy.package),
            connection: Arc::clone(&proxy.connection),
            runtime: Arc::clone(&proxy.runtime),
            limits: Some(limits.constrained_by(proxy.answer_limits())),
            cancellation: proxy.cancellation.clone(),
        };
        // SAFETY: the output slot was fenced and initialized above.
        unsafe { out_proxy.write_unaligned(Box::into_raw(Box::new(derived))) };
        TypeBridgeStatus::Ok
    })
}

/// A handle over the same proxy connection whose step reads, writes and
/// transactions stop when `cancellation`, or a token this handle was
/// derived with, is requested: a statement cancelled before its exchange
/// sends nothing, and a read cancelled while its reply is pending answers
/// `provider_cancelled` (a write stays `commit_outcome_unknown`). It keeps
/// this handle's limits and closes with `type_bridge_proxy_connection_close`,
/// before or after its parent; the cancellation may close first.
/// # Safety
/// The connection and cancellation are readable; both output slots are
/// writable, distinct and disjoint from the inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_with_cancellation(
    proxy: *const TypeBridgeProxyConnection,
    cancellation: *const TypeBridgeCancellation,
    out_proxy: *mut *mut TypeBridgeProxyConnection,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        if !cancellation.is_null() {
            outputs.check_bytes(cancellation.cast(), size_of::<TypeBridgeCancellation>())?;
        }
        if !proxy.is_null() {
            outputs.check_bytes(proxy.cast(), size_of::<TypeBridgeProxyConnection>())?;
            // SAFETY: the complete connection handle was fenced above.
            unsafe { &*proxy }.check_borrowed_ranges(outputs)?;
        }
        Ok(())
    };
    // SAFETY: the outputs are fenced against the connection and cancellation first.
    if let Err(status) =
        unsafe { crate::staged::prepare_handle_outputs(out_proxy, out_diagnostics, inputs) }
    {
        return status;
    }
    if proxy.is_null() || cancellation.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: both inputs are live and were fenced above.
        let (proxy, token) = (
            unsafe { &*proxy },
            unsafe { &*cancellation }.answer_cancellation(),
        );
        let derived = TypeBridgeProxyConnection {
            package: Arc::clone(&proxy.package),
            connection: Arc::clone(&proxy.connection),
            runtime: Arc::clone(&proxy.runtime),
            limits: proxy.limits,
            cancellation: Some(match &proxy.cancellation {
                Some(own) => own.join(&token),
                None => token,
            }),
        };
        // SAFETY: the output slot was fenced and initialized above.
        unsafe { out_proxy.write_unaligned(Box::into_raw(Box::new(derived))) };
        TypeBridgeStatus::Ok
    })
}

/// Close one proxy connection; no execute call may be running on it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_close(
    connection: *mut *mut TypeBridgeProxyConnection,
) -> TypeBridgeStatus {
    // SAFETY: ownership follows the public pointer-to-pointer close contract.
    unsafe { close_box(connection) }
}

/// Execute one reusable terminal on a TypeBridge server.
#[cfg_attr(feature = "legacy-v2", unsafe(no_mangle))]
pub unsafe extern "C" fn type_bridge_proxy_query_execute(
    proxy: *const TypeBridgeProxyConnection,
    terminal: *const TypeBridgeQueryTerminal,
    expected_terminal_kind: u32,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
    out_result: *mut *mut TypeBridgeQueryResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: shared execution preflight checks every complete active input.
    let invocation = match unsafe {
        execute_preflight(
            proxy,
            |preflight, proxy: &TypeBridgeProxyConnection| {
                preflight.check_package_borrowed_ranges(&proxy.package)
            },
            terminal,
            limits,
            cancellation,
            out_result,
            out_diagnostics,
        )
    } {
        Ok(value) => value,
        Err(status) => return status,
    };
    let ExecuteInvocationPreflight {
        outputs: _preflight,
        answer,
        parsed,
    } = invocation;
    // SAFETY: full alias preflight precedes independent output initialization.
    if let Err(status) = unsafe { initialize_execution_outputs(out_result, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if proxy.is_null() || terminal.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains both immutable handles through the call.
        let proxy = unsafe { &*proxy };
        // SAFETY: caller retains the immutable terminal.
        let terminal = unsafe { &*terminal };
        let parsed = match parsed {
            Ok(value) => value,
            Err(error) => return return_execution_error(error, out_diagnostics),
        };
        if let Err(error) = parsed.deadline.check(&answer) {
            return return_execution_error(error, out_diagnostics);
        }
        if terminal.kind != expected_terminal_kind {
            return return_execution_error(nominal_mismatch(), out_diagnostics);
        }
        if !Arc::ptr_eq(&proxy.package, &terminal.state.package) {
            return return_execution_error(package_mismatch(), out_diagnostics);
        }
        let request = match &terminal.spec {
            TerminalSpec::Manager { .. } => None,
            _ => match validate_terminal(&terminal.query, &terminal.spec) {
                Ok(value) => Some(value),
                Err(error) => return return_execution_error(lower(error), out_diagnostics),
            },
        };
        let reservation = match ReservedBox::try_new(AllocationSite::QueryResultHandle) {
            Ok(value) => value,
            Err(_) => return return_execution_error(allocation_exhausted(), out_diagnostics),
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| match &terminal.spec {
            TerminalSpec::Manager { operation, filter } => {
                proxy.runtime.block_on(execute_manager_on_target(
                    terminal,
                    QueryTarget::Proxy(&proxy.connection),
                    *operation,
                    filter,
                    parsed.resources,
                    parsed.deadline,
                    answer.clone(),
                ))
            }
            _ => proxy.runtime.block_on(execute_validated_on_target(
                QueryTarget::Proxy(&proxy.connection),
                terminal,
                request.expect("non-manager terminal was validated"),
                ProjectedQueryOrigin::remote_unbound(),
                parsed.resources,
                parsed.deadline,
                &answer,
            )),
        }));
        let value = match outcome {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => {
                return return_query_failure(
                    QueryExecutionFailure::Diagnostic(error),
                    out_diagnostics,
                );
            }
            Err(_) => return return_query_failure(QueryExecutionFailure::Panic, out_diagnostics),
        };
        let result = reservation.initialize(value);
        // SAFETY: output slot was initialized and remains caller-writable.
        unsafe { out_result.write_unaligned(Box::into_raw(result)) };
        TypeBridgeStatus::Ok
    })
}

fn proxy_explain_target<'a>(
    proxy: &'a TypeBridgeProxyConnection,
    terminal: &TypeBridgeQueryTerminal,
) -> Result<QueryTarget<'a>, SdkExecutionDiagnostic> {
    if !Arc::ptr_eq(&proxy.package, &terminal.state.package) {
        return Err(package_mismatch());
    }
    Ok(QueryTarget::Proxy(&proxy.connection))
}

/// Explain one reusable terminal as `type_bridge_proxy_query_execute` would
/// send it, from the connection's cached policy: no request is sent and an
/// uncached server policy marks the explanation `provisional`.
///
/// # Safety
/// As `type_bridge_proxy_query_execute`, with `out_bytes` in place of
/// `out_result`.
#[cfg_attr(feature = "legacy-v2", unsafe(no_mangle))]
pub unsafe extern "C" fn type_bridge_proxy_query_explain(
    proxy: *const TypeBridgeProxyConnection,
    terminal: *const TypeBridgeQueryTerminal,
    expected_terminal_kind: u32,
    limits: *const TypeBridgeQueryExecutionLimitsV1,
    cancellation: *const TypeBridgeCancellation,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe {
        query_explain(
            proxy,
            |preflight, proxy: &TypeBridgeProxyConnection| {
                preflight.check_package_borrowed_ranges(&proxy.package)
            },
            proxy_explain_target,
            terminal,
            expected_terminal_kind,
            limits,
            cancellation,
            out_bytes,
            out_diagnostics,
        )
    }
}

/// Fetch the server's schema-authority fingerprint on demand.
///
/// # Safety
/// Inputs are live; output slots are writable, distinct, and overlap no input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_authority_fingerprint(
    proxy: *const TypeBridgeProxyConnection,
    cancellation: *const TypeBridgeCancellation,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe { proxy_authority(proxy, cancellation, true, out_bytes, out_diagnostics) }
}

/// Download the server's exact canonical schema-authority bytes on demand.
///
/// # Safety
/// Inputs are live; output slots are writable, distinct, and overlap no input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_schema_authority(
    proxy: *const TypeBridgeProxyConnection,
    cancellation: *const TypeBridgeCancellation,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe { proxy_authority(proxy, cancellation, false, out_bytes, out_diagnostics) }
}

/// The one explicit caller of the connection's authority routes; no query
/// path reaches it.
unsafe fn proxy_authority(
    proxy: *const TypeBridgeProxyConnection,
    cancellation: *const TypeBridgeCancellation,
    fingerprint: bool,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let preflight = match preflight_outputs(out_bytes, out_diagnostics) {
        Ok(value) => value,
        Err(status) => return status,
    };
    for result in [
        // SAFETY: only complete outer objects are inspected before initialization.
        unsafe { preflight_handle(&preflight, proxy) },
        // SAFETY: as above.
        unsafe { preflight_handle(&preflight, cancellation) },
    ] {
        if let Err(status) = result {
            return status;
        }
    }
    if !proxy.is_null()
        // SAFETY: caller retains the live connection.
        && let Err(status) = unsafe { &*proxy }.check_borrowed_ranges(&preflight)
    {
        return status;
    }
    // SAFETY: complete graph preflight precedes output initialization.
    if let Err(status) = unsafe { initialize_execution_outputs(out_bytes, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if proxy.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains the immutable connection for the call.
        let proxy = unsafe { &*proxy };
        let answer = if cancellation.is_null() {
            type_bridge_orm::AnswerCancellation::default()
        } else {
            // SAFETY: the complete cancellation handle was preflighted.
            unsafe { &*cancellation }.answer_cancellation()
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            proxy.runtime.block_on(async {
                if fingerprint {
                    proxy
                        .connection
                        .authority_fingerprint(&answer)
                        .await
                        .map(String::into_bytes)
                } else {
                    proxy.connection.schema_authority(&answer).await
                }
            })
        }));
        let bytes = match outcome {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return return_execution_error(error, out_diagnostics),
            Err(_) => return TypeBridgeStatus::Panic,
        };
        let handle = match try_box(
            AllocationSite::CanonicalBytesHandle,
            crate::canonical_archive::TypeBridgeCanonicalBytes { bytes },
        ) {
            Ok(value) => value,
            Err(_) => return return_execution_error(allocation_exhausted(), out_diagnostics),
        };
        // SAFETY: the output slot was preflighted and initialized.
        unsafe { out_bytes.write_unaligned(Box::into_raw(handle)) };
        TypeBridgeStatus::Ok
    })
}

#[cfg(test)]
mod query_policy_tests {
    use super::*;
    use type_bridge_contract::capability::CapabilityId;
    use type_bridge_contract::query_remote::{
        RemoteCapabilities, RemoteExecutorBinding, RemoteSigningPublicKey,
    };

    #[test]
    fn connection_query_limits_intersect_pinned_server_policy_without_io() {
        let package = crate::test_support::package("proxyquerypolicy");
        let mut capabilities = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
        capabilities.insert(
            CapabilityId::new(type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED).unwrap(),
        );
        let mut server = QueryLimits::PLAN;
        server.structural.bindings = 768;
        server.structural.boolean_terms = 300;
        let advertisement = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("c-proxy-query-policy-tests", "epoch-00000000001").unwrap(),
            RemoteSigningPublicKey::from_bytes([5; 32]),
        )
        .with_query_limits(server)
        .unwrap()
        .encode()
        .unwrap();
        let mut options = crate::test_support::query::proxy_options("http://127.0.0.1:9");
        options.pinned_advertisement = TypeBridgeByteView {
            data: advertisement.as_ptr(),
            length: advertisement.len(),
        };
        let overrides = [
            TypeBridgeQueryLimitOverrideV1 {
                name: b"bindings".as_ptr(),
                name_length: 8,
                value: 1024,
            },
            TypeBridgeQueryLimitOverrideV1 {
                name: b"boolean_terms".as_ptr(),
                name_length: 13,
                value: 512,
            },
            TypeBridgeQueryLimitOverrideV1 {
                name: b"input_rows".as_ptr(),
                name_length: 10,
                value: 13,
            },
        ];
        let mut connection = ptr::null_mut();
        let mut diagnostics = ptr::null_mut();
        // SAFETY: retained descriptors and independent output slots.
        let status = unsafe {
            type_bridge_proxy_connection_open_with_query_limits_v1(
                &package,
                &options,
                overrides.as_ptr(),
                overrides.len(),
                ptr::null(),
                &mut connection,
                &mut diagnostics,
            )
        };
        assert_eq!(status, TypeBridgeStatus::Ok);
        assert!(diagnostics.is_null());
        let limits = unsafe { &*connection }.connection.query_limits();
        assert_eq!(limits.structural.bindings, 768);
        assert_eq!(limits.structural.boolean_terms, 300);
        assert_eq!(limits.structural.input_rows, 13);
        assert_eq!(limits.structural.selected_slots, 16);
        assert_eq!(
            unsafe { type_bridge_proxy_connection_close(&mut connection) },
            TypeBridgeStatus::Ok
        );
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    #[test]
    fn admission_window_defaults_and_round_trips() {
        let endpoint = b"http://127.0.0.1:41650";
        let mut options = TypeBridgeProxyConnectionOptionsV1 {
            struct_size: size_of::<TypeBridgeProxyConnectionOptionsV1>() as u32,
            version: PROXY_CONNECTION_OPTIONS_VERSION,
            endpoint: TypeBridgeByteView {
                data: endpoint.as_ptr(),
                length: endpoint.len(),
            },
            tls_mode: TLS_DISABLED,
            reserved0: 0,
            custom_root_ca_path: TypeBridgeByteView {
                data: std::ptr::null(),
                length: 0,
            },
            headers: std::ptr::null(),
            header_count: 0,
            pinned_advertisement: TypeBridgeByteView {
                data: std::ptr::null(),
                length: 0,
            },
            connection_limits: std::ptr::null(),
            answer_limits: std::ptr::null(),
            admission_window_milliseconds: 0,
            reserved: [0; 4],
        };
        // SAFETY: all views are immutable and live until the copies finish.
        assert_eq!(
            unsafe { copy_options(&options) }
                .unwrap()
                .admission_window_milliseconds
                .get(),
            60_000
        );
        options.admission_window_milliseconds = 1234;
        assert_eq!(
            unsafe { copy_options(&options) }
                .unwrap()
                .admission_window_milliseconds
                .get(),
            1234
        );
    }
}

#[cfg(test)]
#[path = "proxy_authority_tests.rs"]
mod authority_tests;

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use crate::plan_builder::steps::tests::{code, people};
    use crate::plan_builder::steps::{
        TYPE_BRIDGE_PLAN_STEP_COUNT, type_bridge_proxy_connection_read,
    };
    use crate::runtime::{
        type_bridge_cancellation_close, type_bridge_cancellation_open,
        type_bridge_cancellation_request,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use type_bridge_contract::capability::CapabilityId;
    use type_bridge_contract::query_remote::{
        CAP_QUERY_REMOTE_ANSWER_DIMENSIONS, CAP_QUERY_REMOTE_STAGED, RemoteCapabilities,
        RemoteExecutorBinding, RemoteSigningPublicKey,
    };
    use type_bridge_orm::QueryTargetError;
    use type_bridge_orm::session::StagedTransport;
    use type_bridge_orm::session::backend::BoxFuture;

    /// A proxy that takes the exchange and never replies.
    #[derive(Default)]
    struct Silent {
        sent: AtomicBool,
    }

    impl StagedTransport for Silent {
        fn staged_capabilities(&self) -> BoxFuture<'_, Result<Vec<u8>, QueryTargetError>> {
            panic!("the advertisement is pinned")
        }
        fn exchange_staged<'a>(
            &'a self,
            _bytes: &'a [u8],
        ) -> BoxFuture<'a, Result<Vec<u8>, QueryTargetError>> {
            self.sent.store(true, Ordering::Release);
            Box::pin(std::future::pending())
        }
    }

    /// A step read on a handle derived with a cancellation, cancelled while
    /// the proxy's reply is pending, answers `provider_cancelled`.
    #[test]
    fn a_proxy_step_read_cancelled_while_pending_answers_provider_cancelled() {
        let package = crate::test_support::package("proxycancel");
        let mut capabilities = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
        for capability in [CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_ANSWER_DIMENSIONS] {
            capabilities.insert(CapabilityId::new(capability).unwrap());
        }
        let advertisement = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("c-proxy-cancel-tests", "epoch-00000000001").unwrap(),
            RemoteSigningPublicKey::from_bytes([5; 32]),
        )
        .encode()
        .unwrap();
        let transport = Arc::new(Silent::default());
        let connection = ProxyQueryConnection::with_exchange(
            advertisement,
            remote_authority(package.state()).unwrap().0,
            QueryExecutionResourceLimits::default(),
        )
        .unwrap()
        .with_staged_transport(transport.clone());
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let proxy =
            TypeBridgeProxyConnection::new(Arc::clone(package.state()), connection, runtime);
        let (mut builder, rows) = people(&package);
        let (mut cancellation, mut cancelled, mut out, mut diagnostics) = (
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        // SAFETY: live handles and distinct writable slots; each owner is
        // released here. The requester only touches the cancellation, which
        // outlives it.
        unsafe {
            assert_eq!(
                type_bridge_cancellation_open(&mut cancellation),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_proxy_connection_with_cancellation(
                    &proxy,
                    cancellation,
                    &mut cancelled,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            let (signal, sent) = (cancellation as usize, Arc::clone(&transport));
            let requester = std::thread::spawn(move || {
                while !sent.sent.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
                type_bridge_cancellation_request(signal as *const TypeBridgeCancellation)
            });
            assert_eq!(
                type_bridge_proxy_connection_read(
                    cancelled,
                    &mut *builder,
                    &rows,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut out,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Cancelled
            );
            assert_eq!(requester.join().unwrap(), TypeBridgeStatus::Ok);
            assert!(out.is_null());
            assert_eq!(code(diagnostics), "provider_cancelled");
            assert_eq!(
                type_bridge_proxy_connection_close(&mut cancelled),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_cancellation_close(&mut cancellation),
                TypeBridgeStatus::Ok
            );
        }
    }
}

#[cfg(test)]
#[path = "step_direct_tests.rs"]
pub(crate) mod direct_tests;

#[cfg(test)]
#[path = "step_proxy_tests.rs"]
mod step_proxy_tests;
