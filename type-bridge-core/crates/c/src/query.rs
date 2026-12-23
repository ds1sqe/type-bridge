//! Connection limits, proxy authority and projected thing access.

#![allow(missing_docs)]

use crate::runtime::TypeBridgeCancellation;

use std::collections::BTreeMap;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::Arc;

use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::limits::{MAX_REMOTE_ENVELOPE_BYTES, QueryLimits};
use type_bridge_contract::projection::ProjectedTokenIdentity;
use type_bridge_contract::schema::encode_declared_schema;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticMessage, SdkExecutionDiagnostic, SdkProviderOperation,
};
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::plan_authority::QueryAuthority;
use type_bridge_orm::{QueryExecutionResourceLimits, lower_execution_error};

use crate::abi::{
    SchemaPackageState, TypeBridgeByteView, TypeBridgeSchemaPackage, TypeBridgeStatus, close_box,
    guarded,
};
use crate::allocation::{AllocationSite, ReservedBox, allocation_exhausted, try_box, try_reserve};
use crate::execution_diagnostic::{
    TypeBridgeExecutionDiagnostics, initialize_execution_outputs, return_execution_error,
};
use crate::generated_preflight::{DirectOutputPreflight, direct_output_preflight};
use crate::projected_model::TypeBridgeProjectedThing;
mod proxy_connection;
#[cfg(test)]
mod queries_proof;
pub(crate) use proxy_connection::StagedProxyGuard;
#[cfg(test)]
pub(crate) use proxy_connection::type_bridge_proxy_connection_open_v1;
pub use proxy_connection::{
    TypeBridgeProxyConnection, TypeBridgeProxyConnectionOptionsV1, TypeBridgeProxyHeaderV1,
};
/// Version-1 common tightened direct and remote generated-query limits.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct TypeBridgeQueryExecutionLimitsV1 {
    pub struct_size: u32,
    pub version: u32,
    pub timeout_milliseconds: i64,
    pub items: u64,
    pub bytes: u64,
    pub graph_nodes: u64,
    pub attribute_values: u64,
    pub collection_members: u64,
    pub role_players: u64,
    pub statements: u32,
    pub collect_phase_timestamps: u32,
    pub reserved: [u64; 4],
}

fn message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static C query diagnostic message is valid")
}

fn stored_value_diagnostic(
    code_value: ErrorCode,
    message_value: &'static str,
) -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(code_value, message(message_value)).stored_value()
}

fn result_mismatch() -> SdkExecutionDiagnostic {
    stored_value_diagnostic(
        ErrorCode::C_QUERY_RESULT_CONTRACT_MISMATCH,
        "The typed-query result does not match the requested generated result contract",
    )
}

fn lower(error: type_bridge_orm::OrmError) -> SdkExecutionDiagnostic {
    lower_execution_error(error, SdkProviderOperation::Read)
}

fn preflight_outputs<T>(
    out_value: *mut *mut T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<DirectOutputPreflight, TypeBridgeStatus> {
    direct_output_preflight(&[
        (out_value.cast(), size_of::<*mut T>()),
        (
            out_diagnostics.cast(),
            size_of::<*mut TypeBridgeExecutionDiagnostics>(),
        ),
    ])
}

unsafe fn initialize_scalar_output<T: Copy>(
    out_value: *mut T,
    default: T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<(), TypeBridgeStatus> {
    // SAFETY: every non-null output was proven writable and disjoint by preflight.
    if !out_value.is_null() {
        unsafe { out_value.write_unaligned(default) };
    }
    if !out_diagnostics.is_null() {
        unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    }
    if out_value.is_null() || out_diagnostics.is_null() {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    Ok(())
}

unsafe fn preflight_handle<T>(
    preflight: &DirectOutputPreflight,
    pointer: *const T,
) -> Result<(), TypeBridgeStatus> {
    if pointer.is_null() {
        return Ok(());
    }
    preflight.check_bytes(pointer.cast(), size_of::<T>())
}

fn write_handle<T>(
    site: AllocationSite,
    value: T,
    out_value: *mut *mut T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    match try_box(site, value) {
        Ok(value) => {
            // SAFETY: the common initializer proved this caller slot writable.
            unsafe { out_value.write_unaligned(Box::into_raw(value)) };
            TypeBridgeStatus::Ok
        }
        Err(_) => return_execution_error(allocation_exhausted(), out_diagnostics),
    }
}

/// One named override of a canonical query limit.
///
/// `name` is `name_length` bytes of UTF-8, not NUL-terminated, spelling one
/// stable limit name. A limit that is not named keeps its default.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TypeBridgeQueryLimitOverrideV1 {
    pub name: *const u8,
    pub name_length: usize,
    pub value: u64,
}

/// The query limits a plan or a connection names. A limit it does not name
/// stays unset, so it cannot tighten the other's.
#[derive(Debug, Clone, Default)]
pub(crate) struct NamedQueryLimits(BTreeMap<&'static str, u64>);

impl NamedQueryLimits {
    /// The named limits over the released defaults.
    pub(crate) fn resolved(&self) -> QueryLimits {
        QueryLimits::from_overrides(self.0.iter().map(|(name, value)| (*name, *value)))
            .expect("named limits were admitted")
    }

    /// Limit by limit: the stricter value where both name it, the named one
    /// where one does, else the default.
    pub(crate) fn resolved_with(&self, other: &Self) -> QueryLimits {
        let mut named = self.clone();
        for (name, value) in &other.0 {
            named
                .0
                .entry(name)
                .and_modify(|own| *own = (*own).min(*value))
                .or_insert(*value);
        }
        named.resolved()
    }

    /// What a proxy request may carry before the server's own limits: each
    /// statement is already built under the plan's and the connection's, so
    /// a limit the connection does not name leaves only the server's.
    fn request_ceiling(&self) -> QueryLimits {
        let mut limits = self.resolved();
        for name in QueryLimits::FIELDS {
            if !self.0.contains_key(name) {
                let maximum = QueryLimits::supported_maximum(name).expect("listed limit exists");
                limits.set(name, maximum);
            }
        }
        // An output column takes a binding.
        limits.structural.selected_slots = limits
            .structural
            .selected_slots
            .min(limits.structural.bindings);
        limits
    }
}

/// # Safety
/// `overrides` must be NULL with a zero count, or point to `count` readable
/// entries whose `name` ranges are readable for `name_length` bytes.
pub(crate) unsafe fn query_limits_from_overrides(
    overrides: *const TypeBridgeQueryLimitOverrideV1,
    count: usize,
) -> Option<NamedQueryLimits> {
    if count == 0 {
        return Some(NamedQueryLimits::default());
    }
    // More entries than limits can only repeat or invent a name.
    if overrides.is_null() || count > QueryLimits::FIELDS.len() {
        return None;
    }
    let mut named = BTreeMap::new();
    for index in 0..count {
        // SAFETY: the caller guarantees the array range; descriptors may be unaligned.
        let entry = unsafe { overrides.add(index).read_unaligned() };
        if entry.name.is_null() {
            return None;
        }
        // SAFETY: the caller guarantees `name_length` readable bytes.
        let name = unsafe { std::slice::from_raw_parts(entry.name, entry.name_length) };
        let name = std::str::from_utf8(name).ok()?;
        let name = *QueryLimits::FIELDS.iter().find(|listed| **listed == name)?;
        if named.insert(name, entry.value).is_some() {
            return None;
        }
    }
    QueryLimits::from_overrides(named.iter().map(|(name, value)| (*name, *value))).ok()?;
    Some(NamedQueryLimits(named))
}

/// Fence named limit overrides before any caller output is initialized.
/// # Safety
/// Each nonempty array/name is readable for its declared range.
pub(crate) unsafe fn check_query_limit_override_ranges(
    outputs: &DirectOutputPreflight,
    overrides: *const TypeBridgeQueryLimitOverrideV1,
    count: usize,
) -> Result<(), TypeBridgeStatus> {
    if count > QueryLimits::FIELDS.len() {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    let bytes = count
        .checked_mul(size_of::<TypeBridgeQueryLimitOverrideV1>())
        .ok_or(TypeBridgeStatus::InvalidArgument)?;
    if bytes != 0 {
        if overrides.is_null() {
            return Err(TypeBridgeStatus::InvalidArgument);
        }
        outputs.check_bytes(overrides.cast(), bytes)?;
    }
    for index in 0..count {
        // SAFETY: the array was fenced and is caller-readable.
        let entry = unsafe { overrides.add(index).read_unaligned() };
        if entry.name.is_null()
            || entry.name_length > type_bridge_contract::limits::MAX_CANONICAL_STRING_BYTES
        {
            return Err(TypeBridgeStatus::InvalidArgument);
        }
        outputs.check_bytes(entry.name.cast(), entry.name_length)?;
    }
    Ok(())
}

/// Capture a validated optional connection policy without changing default paths.
/// # Safety
/// The named override graph has passed output-alias preflight and is readable.
pub(crate) unsafe fn connection_query_limits(
    overrides: *const TypeBridgeQueryLimitOverrideV1,
    count: usize,
) -> Result<NamedQueryLimits, SdkExecutionDiagnostic> {
    // SAFETY: the caller fenced every borrowed input range.
    unsafe { query_limits_from_overrides(overrides, count) }
        .filter(|limits| limits.resolved().validate_plan().is_ok())
        .ok_or_else(|| {
            SdkExecutionDiagnostic::new(
                ErrorCode::C_QUERY_LIMITS_INVALID,
                SdkDiagnosticMessage::new("Named connection query limits are invalid")
                    .expect("static message"),
            )
        })
}

fn remote_context_authority_mismatch() -> SdkExecutionDiagnostic {
    stored_value_diagnostic(
        ErrorCode::C_QUERY_REMOTE_AUTHORITY_PROJECTION_MISMATCH,
        "Remote typed-query authority does not match the retained generated projection",
    )
}

fn remote_advertisement_invalid() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::C_QUERY_REMOTE_ADVERTISEMENT_VIEW_INVALID,
        message("Remote typed-query capability advertisement bytes must be nonempty and canonical"),
    )
}

fn remote_advertisement_limit() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::C_QUERY_REMOTE_ADVERTISEMENT_LIMIT_EXCEEDED,
        message("Remote typed-query capability advertisement exceeds the wire ceiling"),
    )
}

unsafe fn copy_query_bytes(
    view: TypeBridgeByteView,
    site: AllocationSite,
) -> Result<Vec<u8>, crate::allocation::AllocationFailure> {
    let mut output = Vec::new();
    try_reserve(&mut output, view.length, site)?;
    if view.length != 0 {
        // SAFETY: the caller retains this already-preflighted byte range for the call.
        output.extend_from_slice(unsafe { std::slice::from_raw_parts(view.data, view.length) });
    }
    Ok(output)
}

/// A package's remote query authority and match registry.
pub(crate) type RemoteAuthority = (Arc<QueryAuthority>, Arc<DescriptorRegistry>);

#[cfg(test)]
thread_local! {
    /// Remote authorities built on this thread.
    static REMOTE_AUTHORITY_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The schema authority proxy requests are prepared under, checked against
/// the package's projection, and the package's match registry.
///
/// The package is immutable, so each package builds them once; a failed build
/// is not kept and fails again on the next open. Proxy connections on the same package
/// share one authority identity.
fn remote_authority(
    package: &Arc<SchemaPackageState>,
) -> Result<RemoteAuthority, SdkExecutionDiagnostic> {
    if let Some(built) = package.remote_authority.get() {
        return Ok(built.clone());
    }
    let built = build_remote_authority(package)?;
    Ok(package.remote_authority.get_or_init(|| built).clone())
}

fn build_remote_authority(
    package: &Arc<SchemaPackageState>,
) -> Result<RemoteAuthority, SdkExecutionDiagnostic> {
    #[cfg(test)]
    REMOTE_AUTHORITY_BUILDS.with(|count| count.set(count.get() + 1));
    let declared = encode_declared_schema(package._authority.declared_schema())
        .map_err(type_bridge_orm::lower_remote_query_diagnostic)?;
    let authority = QueryAuthority::from_declared_bytes(
        &declared,
        package._authority.managed_scope().id().as_str(),
        package._authority.semantic_profile().id().as_str(),
    )
    .map_err(type_bridge_orm::lower_remote_query_diagnostic)?;
    if !authority.matches_semantic_fingerprint(
        package
            .installed_projection
            .projection()
            .semantic_fingerprint(),
    ) {
        return Err(remote_context_authority_mismatch());
    }
    let registry = package
        .installed_projection
        .shared_match_registry()
        .map_err(lower)?;
    Ok((Arc::new(authority), registry))
}

/// Return one projected thing's exact generated model-token ordinal.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_projected_thing_model_ordinal(
    thing: *const TypeBridgeProjectedThing,
    out_ordinal: *mut u32,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let preflight = match direct_output_preflight(&[
        (out_ordinal.cast(), size_of::<u32>()),
        (
            out_diagnostics.cast(),
            size_of::<*mut TypeBridgeExecutionDiagnostics>(),
        ),
    ]) {
        Ok(value) => value,
        Err(status) => return status,
    };
    // SAFETY: complete outer object is checked before dereference.
    if let Err(status) = unsafe { preflight_handle(&preflight, thing) } {
        return status;
    }
    if !thing.is_null()
        // SAFETY: caller retains the complete immutable projected thing graph.
        && let Err(status) = unsafe { &*thing }.check_borrowed_ranges(&preflight)
    {
        return status;
    }
    // SAFETY: full thing-graph alias preflight precedes output initialization.
    if let Err(status) = unsafe { initialize_scalar_output(out_ordinal, 0, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if thing.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains the immutable projected thing.
        let thing = unsafe { &*thing };
        let identity = ProjectedTokenIdentity::Model(thing.value.type_id().clone());
        let Some(ordinal) = thing.package._projection.projected_token_ordinal(&identity) else {
            return return_execution_error(result_mismatch(), out_diagnostics);
        };
        // SAFETY: output was initialized and remains caller-writable.
        unsafe { out_ordinal.write_unaligned(ordinal) };
        TypeBridgeStatus::Ok
    })
}

/// Clone one projected thing handle by cloning its shared immutable Arc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_projected_thing_clone(
    thing: *const TypeBridgeProjectedThing,
    out_thing: *mut *mut TypeBridgeProjectedThing,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let preflight = match preflight_outputs(out_thing, out_diagnostics) {
        Ok(value) => value,
        Err(status) => return status,
    };
    // SAFETY: complete outer object is checked before dereference.
    if let Err(status) = unsafe { preflight_handle(&preflight, thing) } {
        return status;
    }
    if !thing.is_null()
        // SAFETY: caller retains the complete immutable projected thing graph.
        && let Err(status) = unsafe { &*thing }.check_borrowed_ranges(&preflight)
    {
        return status;
    }
    // SAFETY: full thing-graph alias preflight precedes output initialization.
    if let Err(status) = unsafe { initialize_execution_outputs(out_thing, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if thing.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains the immutable projected thing.
        let thing = unsafe { &*thing };
        write_handle(
            AllocationSite::QueryThingHandle,
            TypeBridgeProjectedThing::from_arc(
                Arc::clone(&thing.package),
                Arc::clone(&thing.value),
            ),
            out_thing,
            out_diagnostics,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        package,
        query::{open_proxy, proxy_options},
    };
    #[test]
    fn each_package_builds_its_remote_authority_once() {
        let builds = || REMOTE_AUTHORITY_BUILDS.with(std::cell::Cell::get);
        let first = package("remoteauthoritya");
        let second = package("remoteauthorityb");
        let start = builds();
        let (authority, registry) = remote_authority(first.state()).unwrap();
        let (again, again_registry) = remote_authority(first.state()).unwrap();
        assert_eq!(builds() - start, 1);
        assert!(Arc::ptr_eq(&authority, &again));
        assert!(Arc::ptr_eq(&registry, &again_registry));

        // Another package, even of the same schema, builds its own.
        let (other, other_registry) = remote_authority(second.state()).unwrap();
        assert_eq!(builds() - start, 2);
        assert!(!Arc::ptr_eq(&authority, &other));
        assert!(!Arc::ptr_eq(&registry, &other_registry));
    }

    #[test]
    fn proxy_connection_open_refuses_invalid_options_before_io() {
        let package = package("proxyoptions");
        // SAFETY: a null options pointer is a documented refusal.
        let (status, connection, code) = unsafe { open_proxy(&package, ptr::null()) };
        assert_ne!(status, TypeBridgeStatus::Ok);
        assert!(connection.is_null());
        assert_eq!(code, "c_proxy_options_missing");

        let mut options = proxy_options("http://127.0.0.1:9");
        options.tls_mode = 7;
        // SAFETY: options are retained for the call.
        let (_, connection, code) = unsafe { open_proxy(&package, &options) };
        assert!(connection.is_null());
        assert_eq!(code, "c_proxy_tls_mode_invalid");

        let mut options = proxy_options("https://127.0.0.1:9");
        options.tls_mode = 2;
        // SAFETY: options are retained for the call.
        let (_, _, code) = unsafe { open_proxy(&package, &options) };
        assert_eq!(code, "direct_tls_custom_root_path_empty");

        let mut options = proxy_options("http://127.0.0.1:9");
        options.header_count = 1;
        // SAFETY: options are retained for the call.
        let (_, _, code) = unsafe { open_proxy(&package, &options) };
        assert_eq!(code, "c_proxy_headers_invalid");

        let mut options = proxy_options("http://127.0.0.1:9");
        options.struct_size -= 8;
        // SAFETY: options are retained for the call.
        let (_, _, code) = unsafe { open_proxy(&package, &options) };
        assert_eq!(code, "c_proxy_options_layout_invalid");

        let garbage = b"not an advertisement";
        let mut options = proxy_options("http://127.0.0.1:9");
        options.pinned_advertisement = TypeBridgeByteView {
            data: garbage.as_ptr(),
            length: garbage.len(),
        };
        // SAFETY: options and advertisement bytes are retained for the call.
        let (status, connection, code) = unsafe { open_proxy(&package, &options) };
        assert_ne!(status, TypeBridgeStatus::Ok);
        assert!(connection.is_null());
        assert!(!code.is_empty());
    }
}
