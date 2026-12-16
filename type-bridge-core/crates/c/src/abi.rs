use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::Arc;
use type_bridge_contract::diagnostic::Diagnostic;

use type_bridge_contract::diagnostic::DiagnosticPathSegment;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::limits::{
    MAX_CANONICAL_BYTES, MAX_CANONICAL_COLLECTION_LEN, MAX_CANONICAL_STRING_BYTES,
};
use type_bridge_contract::projection::{
    RuntimeProjection, TYPE_BRIDGE_C_ABI_MAJOR, TYPE_BRIDGE_C_ABI_MINOR,
};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticMessage, SdkExecutionDiagnostic, SdkProjectionEvidenceSlotPresence,
};
use type_bridge_schema::VerifiedSchemaAuthority;

use crate::execution_diagnostic::{TypeBridgeExecutionDiagnostics, return_execution_error};
use crate::generated_preflight::{DirectOutputPreflight, direct_output_preflight};
use crate::schema_package;

pub(crate) const ABI_MAJOR: u32 = TYPE_BRIDGE_C_ABI_MAJOR;
pub(crate) const ABI_MINOR: u32 = TYPE_BRIDGE_C_ABI_MINOR;
pub(crate) const SCHEMA_PACKAGE_CHUNK_BYTES_MAX: usize = 32_768;
pub(crate) const SCHEMA_PACKAGE_HOSTED_OBJECT_BYTES_MAX: usize = 65_535;
const RUNTIME_VERSION: &[u8] = env!("CARGO_PKG_VERSION").as_bytes();

/// Frozen layout version for a chunked byte view.
pub const TYPE_BRIDGE_CHUNKED_BYTE_VIEW_VERSION: u32 = 1;

/// Stable integer result returned by every fallible C ABI function.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TypeBridgeStatus {
    /// The operation completed successfully.
    Ok = 0,
    /// A required pointer, output slot, or pointer/length pair was invalid.
    InvalidArgument = 1,
    /// Canonical schema-package evidence was rejected.
    SchemaPackageRejected = 2,
    /// The package requires an unsupported version or capability.
    Unsupported = 3,
    /// A bounded input exceeded the stable resource ceiling.
    ResourceLimit = 4,
    /// Runtime execution failed; typed diagnostics carry the semantic cause.
    ExecutionFailed = 5,
    /// Execution was cancelled cooperatively before or during supported work.
    Cancelled = 6,
    /// A failed commit has an unknown durability outcome.
    CommitOutcomeUnknown = 7,
    /// A resource remains in use by an operation that prevents closing it.
    InUse = 8,
    /// The provider proves the transaction did not commit.
    CommitRejected = 9,
    /// The transaction lost a concurrent commit and did not commit; running
    /// it again on a fresh snapshot can succeed.
    CommitConflict = 10,
    /// A Rust panic was contained at the ABI boundary.
    Panic = 255,
}

/// Borrowed immutable bytes crossing the C ABI.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeByteView {
    /// First byte, or null only when `length` is zero.
    pub data: *const u8,
    /// Number of readable bytes.
    pub length: usize,
}

/// Borrowed 32-bit floats crossing the C ABI: a vector value's elements.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeFloatView {
    /// First element, or null only when `length` is zero.
    pub data: *const f32,
    /// Number of readable elements.
    pub length: usize,
}

impl TypeBridgeFloatView {
    pub(crate) const EMPTY: Self = Self {
        data: ptr::null(),
        length: 0,
    };

    /// Lend a canonical vector's elements; its bits are the floats.
    pub(crate) fn from_bits(bits: &[u32]) -> Self {
        Self {
            data: bits.as_ptr().cast(),
            length: bits.len(),
        }
    }

    /// The borrowed bytes, for overlap checks; saturates rather than wraps.
    pub(crate) fn byte_view(self) -> TypeBridgeByteView {
        TypeBridgeByteView {
            data: self.data.cast(),
            length: self.length.saturating_mul(size_of::<f32>()),
        }
    }

    /// Copy the elements into a canonical vector, which refuses an empty,
    /// over-long or non-finite one.
    ///
    /// # Safety
    /// `data..data+length` is readable for the call when `data` is not null.
    pub(crate) unsafe fn snapshot(
        self,
    ) -> Result<
        type_bridge_contract::value::CanonicalVector,
        type_bridge_contract::diagnostic::Diagnostic,
    > {
        // A null or longer-than-any-vector view is refused unread, as empty.
        let length = if self.data.is_null() || self.length > usize::from(u16::MAX) {
            0
        } else {
            self.length
        };
        type_bridge_contract::value::CanonicalVector::new((0..length).map(|index| {
            // SAFETY: caller contract; an unaligned caller array is read as such.
            unsafe { self.data.add(index).read_unaligned() }
        }))
    }
}

impl TypeBridgeByteView {
    const EMPTY: Self = Self {
        data: ptr::null(),
        length: 0,
    };

    fn from_slice(value: &[u8]) -> Self {
        Self {
            data: value.as_ptr(),
            length: value.len(),
        }
    }

    pub(crate) unsafe fn snapshot(
        self,
        field: &'static str,
        maximum: usize,
    ) -> Result<
        Vec<u8>,
        (
            TypeBridgeStatus,
            Vec<type_bridge_contract::diagnostic::Diagnostic>,
        ),
    > {
        if self.length == 0 || self.data.is_null() {
            return Err(invalid_view(
                field,
                "C schema descriptor byte views must be non-empty and non-null",
            ));
        }
        if self.length > maximum {
            let diagnostic = Diagnostic::new(
                ErrorCode::C_SCHEMA_DESCRIPTOR_BYTE_LIMIT_EXCEEDED,
                "C schema descriptor byte view exceeds its stable limit",
            )
            .at(DiagnosticPathSegment::Field(field.to_owned()));
            return Err((TypeBridgeStatus::ResourceLimit, vec![diagnostic]));
        }
        // SAFETY: the caller contract requires `data..data+length` to be readable
        // and immutable for this call. Null and length bounds were checked above;
        // u8 has alignment one. Snapshotting ends caller ownership immediately.
        Ok(unsafe { std::slice::from_raw_parts(self.data, self.length) }.to_vec())
    }
}

pub(crate) fn invalid_view(
    field: &'static str,
    message: &'static str,
) -> (
    TypeBridgeStatus,
    Vec<type_bridge_contract::diagnostic::Diagnostic>,
) {
    (
        TypeBridgeStatus::InvalidArgument,
        vec![
            Diagnostic::new(ErrorCode::C_SCHEMA_DESCRIPTOR_INVALID_VIEW, message)
                .at(DiagnosticPathSegment::Field(field.to_owned())),
        ],
    )
}

/// Version-1 generated schema-package descriptor.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeSchemaPackageDescriptorV1 {
    /// Exact `sizeof` of this descriptor in the generated source.
    pub struct_size: u32,
    /// Required ABI major.
    pub abi_major: u32,
    /// Minimum ABI minor required by the generated package.
    pub abi_minor: u32,
    /// Canonical schema-authority bytes.
    pub schema_authority_json: TypeBridgeByteView,
    /// Exact canonical declared-schema bytes duplicated for verification.
    pub declared_schema_json: TypeBridgeByteView,
    /// Canonical target RuntimeProjection bytes.
    pub runtime_projection_json: TypeBridgeByteView,
    /// Detached canonical semantic fingerprint bytes.
    pub semantic_fingerprint_json: TypeBridgeByteView,
    /// Detached canonical binding fingerprint bytes.
    pub binding_fingerprint_json: TypeBridgeByteView,
    /// Exact managed-scope ID bytes.
    pub managed_scope: TypeBridgeByteView,
    /// Exact semantic-profile ID bytes.
    pub semantic_profile: TypeBridgeByteView,
    /// Reserved zero words for compatible descriptor growth.
    pub reserved: [u64; 4],
}

/// Version-1 bounded scatter view used by generated large schema packages.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeChunkedByteViewV1 {
    /// Exact size of this view descriptor.
    pub struct_size: u32,
    /// Frozen chunked byte-view layout version.
    pub version: u32,
    /// Readable table of immutable nonempty byte chunks.
    pub chunks: *const TypeBridgeByteView,
    /// Number of table elements.
    pub chunk_count: usize,
    /// Exact sum of every chunk length.
    pub total_length: usize,
    /// Reserved zero words for compatible growth.
    pub reserved: [u64; 4],
}

/// Version-1 generated schema-package descriptor using bounded byte chunks.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeSchemaPackageChunkedDescriptorV1 {
    /// Exact `sizeof` of this descriptor in generated source.
    pub struct_size: u32,
    /// Required ABI major.
    pub abi_major: u32,
    /// Minimum ABI minor required by the generated package.
    pub abi_minor: u32,
    /// Reserved zero word for exact layout stability.
    pub reserved0: u32,
    /// Chunked canonical schema-authority bytes.
    pub schema_authority_json: TypeBridgeChunkedByteViewV1,
    /// Chunked exact canonical declared-schema bytes.
    pub declared_schema_json: TypeBridgeChunkedByteViewV1,
    /// Chunked canonical target RuntimeProjection bytes.
    pub runtime_projection_json: TypeBridgeChunkedByteViewV1,
    /// Chunked detached canonical semantic fingerprint bytes.
    pub semantic_fingerprint_json: TypeBridgeChunkedByteViewV1,
    /// Chunked detached canonical binding fingerprint bytes.
    pub binding_fingerprint_json: TypeBridgeChunkedByteViewV1,
    /// Chunked exact managed-scope ID bytes.
    pub managed_scope: TypeBridgeChunkedByteViewV1,
    /// Chunked exact semantic-profile ID bytes.
    pub semantic_profile: TypeBridgeChunkedByteViewV1,
    /// Reserved zero words for compatible descriptor growth.
    pub reserved: [u64; 4],
}

/// Opaque verified schema-package handle owned by the Rust runtime.
pub struct TypeBridgeSchemaPackage {
    pub(crate) state: Arc<SchemaPackageState>,
}

/// Immutable verified package state retained by projected handles.
pub(crate) struct SchemaPackageState {
    pub(crate) authority_json: Vec<u8>,
    pub(crate) projection_json: Vec<u8>,
    pub(crate) semantic_fingerprint_json: Vec<u8>,
    pub(crate) binding_fingerprint_json: Vec<u8>,
    pub(crate) managed_scope: Vec<u8>,
    pub(crate) semantic_profile: Vec<u8>,
    /// 64 lowercase-hex authority fingerprint embedded in `authority_json`.
    pub(crate) authority_fingerprint: Vec<u8>,
    pub(crate) _authority: VerifiedSchemaAuthority,
    pub(crate) _projection: RuntimeProjection,
    pub(crate) installed_projection: type_bridge_orm::InstalledRuntimeProjection,
    /// Remote query authority and match registry, built on first use.
    pub(crate) remote_authority: std::sync::OnceLock<crate::query::RemoteAuthority>,
}

impl TypeBridgeSchemaPackage {
    pub(crate) fn state(&self) -> &Arc<SchemaPackageState> {
        &self.state
    }
}

/// Opaque ordered structured-diagnostic handle owned by the Rust runtime.
pub struct TypeBridgeDiagnostics {
    pub(crate) encoded: Vec<u8>,
}

pub(crate) fn guarded(operation: impl FnOnce() -> TypeBridgeStatus) -> TypeBridgeStatus {
    catch_unwind(AssertUnwindSafe(operation)).unwrap_or(TypeBridgeStatus::Panic)
}

pub(crate) unsafe fn initialize_view(out: *mut TypeBridgeByteView) -> Result<(), TypeBridgeStatus> {
    if out.is_null() {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    // SAFETY: the caller supplied a non-null writable output slot.
    unsafe { out.write(TypeBridgeByteView::EMPTY) };
    Ok(())
}

pub(crate) fn borrowed_view(
    value: &[u8],
    out: *mut TypeBridgeByteView,
) -> Result<(), TypeBridgeStatus> {
    // SAFETY: delegated C API validation initializes the caller's output slot.
    unsafe { initialize_view(out)? };
    // SAFETY: `out` was validated writable above and the returned bytes remain
    // owned by a live opaque handle or the static runtime version.
    unsafe { out.write(TypeBridgeByteView::from_slice(value)) };
    Ok(())
}

/// Return the supported C ABI major version.
#[unsafe(no_mangle)]
pub extern "C" fn type_bridge_c_abi_major() -> u32 {
    catch_unwind(|| ABI_MAJOR).unwrap_or(0)
}

/// Return the supported C ABI minor version.
#[unsafe(no_mangle)]
pub extern "C" fn type_bridge_c_abi_minor() -> u32 {
    catch_unwind(|| ABI_MINOR).unwrap_or(0)
}

/// Borrow the TypeBridge semantic package version as non-NUL-terminated UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_runtime_version(
    out_version: *mut TypeBridgeByteView,
) -> TypeBridgeStatus {
    guarded(|| match borrowed_view(RUNTIME_VERSION, out_version) {
        Ok(()) => TypeBridgeStatus::Ok,
        Err(status) => status,
    })
}

fn package_open_output_preflight<Diagnostics>(
    out_package: *mut *mut TypeBridgeSchemaPackage,
    out_diagnostics: *mut *mut Diagnostics,
) -> Result<DirectOutputPreflight, TypeBridgeStatus> {
    direct_output_preflight(&[
        (
            out_package.cast(),
            size_of::<*mut TypeBridgeSchemaPackage>(),
        ),
        (out_diagnostics.cast(), size_of::<*mut Diagnostics>()),
    ])
}

unsafe fn initialize_package_open_outputs<Diagnostics>(
    out_package: *mut *mut TypeBridgeSchemaPackage,
    out_diagnostics: *mut *mut Diagnostics,
) -> Result<(), TypeBridgeStatus> {
    if !out_package.is_null() {
        // SAFETY: preflight proved this caller slot writable and disjoint.
        unsafe { out_package.write_unaligned(ptr::null_mut()) };
    }
    if !out_diagnostics.is_null() {
        // SAFETY: preflight proved this caller slot writable and disjoint.
        unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    }
    if out_package.is_null() || out_diagnostics.is_null() {
        Err(TypeBridgeStatus::InvalidArgument)
    } else {
        Ok(())
    }
}

fn legacy_descriptor_layout_is_consumed(descriptor: &TypeBridgeSchemaPackageDescriptorV1) -> bool {
    flat_descriptor_layout_is_valid(descriptor)
        && descriptor_abi_is_supported(descriptor.abi_major, descriptor.abi_minor)
}

fn flat_descriptor_layout_is_valid(descriptor: &TypeBridgeSchemaPackageDescriptorV1) -> bool {
    descriptor.struct_size as usize == size_of::<TypeBridgeSchemaPackageDescriptorV1>()
        && descriptor.reserved == [0; 4]
}

pub(crate) fn descriptor_abi_is_supported(abi_major: u32, abi_minor: u32) -> bool {
    runtime_admits((ABI_MAJOR, ABI_MINOR), (abi_major, abi_minor))
}

/// ABI minors are additive: a runtime serves its own major's packages up to
/// its own minor, never another major or a newer minor.
const fn runtime_admits(runtime: (u32, u32), descriptor: (u32, u32)) -> bool {
    descriptor.0 == runtime.0 && descriptor.1 <= runtime.1
}

fn check_consumed_byte_view(
    preflight: &DirectOutputPreflight,
    view: TypeBridgeByteView,
    maximum: usize,
) -> Result<(), TypeBridgeStatus> {
    if view.length != 0 && view.length <= maximum && !view.data.is_null() {
        preflight.check_bytes(view.data.cast(), view.length)?;
    }
    Ok(())
}

unsafe fn preflight_legacy_package_descriptor(
    preflight: &DirectOutputPreflight,
    descriptor: *const TypeBridgeSchemaPackageDescriptorV1,
) -> Result<(), TypeBridgeStatus> {
    if descriptor.is_null() {
        return Ok(());
    }
    preflight.check_bytes(
        descriptor.cast(),
        size_of::<TypeBridgeSchemaPackageDescriptorV1>(),
    )?;
    // SAFETY: the complete top-level descriptor was checked before this snapshot.
    let descriptor = unsafe { descriptor.read_unaligned() };
    if !legacy_descriptor_layout_is_consumed(&descriptor) {
        return Ok(());
    }
    for (view, maximum) in [
        (descriptor.schema_authority_json, MAX_CANONICAL_BYTES),
        (descriptor.declared_schema_json, MAX_CANONICAL_BYTES),
        (descriptor.runtime_projection_json, MAX_CANONICAL_BYTES),
        (descriptor.semantic_fingerprint_json, MAX_CANONICAL_BYTES),
        (descriptor.binding_fingerprint_json, MAX_CANONICAL_BYTES),
        (descriptor.managed_scope, MAX_CANONICAL_STRING_BYTES),
        (descriptor.semantic_profile, MAX_CANONICAL_STRING_BYTES),
    ] {
        check_consumed_byte_view(preflight, view, maximum)?;
    }
    Ok(())
}

fn chunked_descriptor_layout_is_consumed(
    descriptor: &TypeBridgeSchemaPackageChunkedDescriptorV1,
) -> bool {
    chunked_descriptor_layout_is_valid(descriptor)
        && descriptor_abi_is_supported(descriptor.abi_major, descriptor.abi_minor)
}

fn chunked_descriptor_layout_is_valid(
    descriptor: &TypeBridgeSchemaPackageChunkedDescriptorV1,
) -> bool {
    descriptor.struct_size as usize == size_of::<TypeBridgeSchemaPackageChunkedDescriptorV1>()
        && descriptor.reserved0 == 0
        && descriptor.reserved == [0; 4]
}

fn chunked_view_layout_is_consumed(view: &TypeBridgeChunkedByteViewV1, maximum: usize) -> bool {
    chunked_view_layout_header_is_valid(view)
        && view.chunk_count != 0
        && view.chunk_count <= MAX_CANONICAL_COLLECTION_LEN
        && !view.chunks.is_null()
        && view.total_length != 0
        && view.total_length <= maximum
}

fn chunked_view_layout_header_is_valid(view: &TypeBridgeChunkedByteViewV1) -> bool {
    view.struct_size as usize == size_of::<TypeBridgeChunkedByteViewV1>()
        && view.version == TYPE_BRIDGE_CHUNKED_BYTE_VIEW_VERSION
        && view.reserved == [0; 4]
}

unsafe fn preflight_chunked_view(
    preflight: &DirectOutputPreflight,
    view: TypeBridgeChunkedByteViewV1,
    maximum: usize,
) -> Result<(), TypeBridgeStatus> {
    if !chunked_view_layout_is_consumed(&view, maximum) {
        return Ok(());
    }
    let table_bytes = view
        .chunk_count
        .checked_mul(size_of::<TypeBridgeByteView>())
        .filter(|bytes| *bytes <= SCHEMA_PACKAGE_HOSTED_OBJECT_BYTES_MAX)
        .ok_or(TypeBridgeStatus::ResourceLimit)?;
    preflight.check_bytes(view.chunks.cast(), table_bytes)?;
    let mut total = 0_usize;
    for index in 0..view.chunk_count {
        // SAFETY: the complete bounded table storage was checked above.
        let chunk = unsafe { view.chunks.add(index).read_unaligned() };
        if chunk.length == 0
            || chunk.length > SCHEMA_PACKAGE_CHUNK_BYTES_MAX
            || chunk.data.is_null()
        {
            break;
        }
        let Some(next) = total.checked_add(chunk.length) else {
            break;
        };
        if next > view.total_length || next > maximum {
            break;
        }
        preflight.check_bytes(chunk.data.cast(), chunk.length)?;
        total = next;
    }
    Ok(())
}

unsafe fn preflight_chunked_package_descriptor(
    preflight: &DirectOutputPreflight,
    descriptor: *const TypeBridgeSchemaPackageChunkedDescriptorV1,
) -> Result<(), TypeBridgeStatus> {
    if descriptor.is_null() {
        return Ok(());
    }
    preflight.check_bytes(
        descriptor.cast(),
        size_of::<TypeBridgeSchemaPackageChunkedDescriptorV1>(),
    )?;
    // SAFETY: the complete top-level descriptor was checked before this snapshot.
    let descriptor = unsafe { descriptor.read_unaligned() };
    if !chunked_descriptor_layout_is_consumed(&descriptor) {
        return Ok(());
    }
    let views = [
        (descriptor.schema_authority_json, MAX_CANONICAL_BYTES),
        (descriptor.declared_schema_json, MAX_CANONICAL_BYTES),
        (descriptor.runtime_projection_json, MAX_CANONICAL_BYTES),
        (descriptor.semantic_fingerprint_json, MAX_CANONICAL_BYTES),
        (descriptor.binding_fingerprint_json, MAX_CANONICAL_BYTES),
        (descriptor.managed_scope, MAX_CANONICAL_STRING_BYTES),
        (descriptor.semantic_profile, MAX_CANONICAL_STRING_BYTES),
    ];
    let aggregate = views.iter().try_fold(0_usize, |total, (view, _)| {
        total.checked_add(view.chunk_count)
    });
    if aggregate.is_none_or(|count| count > MAX_CANONICAL_COLLECTION_LEN) {
        return Err(TypeBridgeStatus::ResourceLimit);
    }
    for (view, maximum) in views {
        // SAFETY: the aggregate pass bounded all table walks before this call.
        unsafe { preflight_chunked_view(preflight, view, maximum) }?;
    }
    Ok(())
}

fn sdk_message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static C schema-package message is valid")
}

fn schema_descriptor_null() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::C_SCHEMA_DESCRIPTOR_NULL,
        sdk_message("The schema package descriptor pointer is null"),
    )
}

fn schema_descriptor_layout_invalid(chunked: bool) -> SdkExecutionDiagnostic {
    let (code, message) = if chunked {
        (
            ErrorCode::C_SCHEMA_CHUNKED_DESCRIPTOR_LAYOUT_MISMATCH,
            "The chunked schema package descriptor layout is invalid",
        )
    } else {
        (
            ErrorCode::C_SCHEMA_DESCRIPTOR_LAYOUT_MISMATCH,
            "The schema package descriptor layout is invalid",
        )
    };
    SdkExecutionDiagnostic::new(code, sdk_message(message))
}

fn schema_descriptor_view_invalid() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::C_SCHEMA_DESCRIPTOR_INVALID_VIEW,
        sdk_message("A schema package descriptor byte view is invalid"),
    )
}

fn schema_descriptor_abi_unsupported() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::C_SCHEMA_DESCRIPTOR_ABI_UNSUPPORTED,
        sdk_message("The schema package descriptor requires an unsupported ABI version"),
    )
}

fn schema_package_resource_limit() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::C_SCHEMA_PACKAGE_RESOURCE_LIMIT,
        sdk_message("The schema package exceeds a stable admission resource limit"),
    )
}

fn schema_package_admission_rejected(
    presence: SdkProjectionEvidenceSlotPresence,
) -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::classify_detached_semantic_schema_fingerprint_rejection(presence)
}

pub(crate) fn return_schema_package_open_error(
    status: TypeBridgeStatus,
    cause: Vec<type_bridge_contract::diagnostic::Diagnostic>,
    presence: SdkProjectionEvidenceSlotPresence,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let diagnostic = match status {
        TypeBridgeStatus::InvalidArgument => schema_descriptor_view_invalid(),
        TypeBridgeStatus::ResourceLimit => schema_package_resource_limit(),
        TypeBridgeStatus::Panic => return TypeBridgeStatus::Panic,
        TypeBridgeStatus::SchemaPackageRejected
        | TypeBridgeStatus::Unsupported
        | TypeBridgeStatus::ExecutionFailed
        | TypeBridgeStatus::Cancelled
        | TypeBridgeStatus::CommitOutcomeUnknown
        | TypeBridgeStatus::CommitRejected
        | TypeBridgeStatus::CommitConflict
        | TypeBridgeStatus::InUse
        | TypeBridgeStatus::Ok => schema_package_admission_rejected(presence),
    };
    return_admission_error(diagnostic, cause, out_diagnostics)
}

fn return_admission_error(
    diagnostic: SdkExecutionDiagnostic,
    cause: Vec<type_bridge_contract::diagnostic::Diagnostic>,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let status = crate::execution_diagnostic::status_for(&diagnostic);
    let handle = crate::execution_diagnostic::admission_diagnostics_handle(diagnostic, cause);
    // SAFETY: caller preflight checked and initialized the unique output slot.
    unsafe { out_diagnostics.write_unaligned(Box::into_raw(Box::new(handle))) };
    status
}

/// Snapshot and verify a generated schema-package descriptor with typed diagnostics.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_schema_package_open(
    descriptor: *const TypeBridgeSchemaPackageDescriptorV1,
    out_package: *mut *mut TypeBridgeSchemaPackage,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let preflight = match package_open_output_preflight(out_package, out_diagnostics) {
        Ok(value) => value,
        Err(status) => return status,
    };
    // SAFETY: this performs only read-only exact-range checks before caller writes.
    if let Err(status) = unsafe { preflight_legacy_package_descriptor(&preflight, descriptor) } {
        return status;
    }
    // SAFETY: outputs are pairwise disjoint and disjoint from every consumed input range.
    if let Err(status) = unsafe { initialize_package_open_outputs(out_package, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if descriptor.is_null() {
            return return_execution_error(schema_descriptor_null(), out_diagnostics);
        }
        // SAFETY: preflight checked the complete top-level descriptor range.
        let descriptor = unsafe { descriptor.read_unaligned() };
        let layout_valid = flat_descriptor_layout_is_valid(&descriptor);
        let abi_supported = descriptor_abi_is_supported(descriptor.abi_major, descriptor.abi_minor);
        let semantic_fingerprint_presence = if descriptor.semantic_fingerprint_json.length == 0 {
            SdkProjectionEvidenceSlotPresence::Absent
        } else {
            SdkProjectionEvidenceSlotPresence::Present
        };
        match schema_package::open(descriptor) {
            Ok(package) => {
                // SAFETY: output was initialized and remains caller-writable.
                unsafe { out_package.write_unaligned(Box::into_raw(Box::new(package))) };
                TypeBridgeStatus::Ok
            }
            Err((status, cause)) => {
                let structural = if !layout_valid {
                    Some(schema_descriptor_layout_invalid(false))
                } else if !abi_supported {
                    Some(schema_descriptor_abi_unsupported())
                } else if semantic_fingerprint_presence == SdkProjectionEvidenceSlotPresence::Absent
                {
                    Some(schema_package_admission_rejected(
                        semantic_fingerprint_presence,
                    ))
                } else {
                    None
                };
                if let Some(diagnostic) = structural {
                    return_admission_error(diagnostic, cause, out_diagnostics)
                } else {
                    return_schema_package_open_error(
                        status,
                        cause,
                        semantic_fingerprint_presence,
                        out_diagnostics,
                    )
                }
            }
        }
    })
}

/// Reassemble and verify a generated chunked schema-package descriptor with typed diagnostics.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_schema_package_open_chunked(
    descriptor: *const TypeBridgeSchemaPackageChunkedDescriptorV1,
    out_package: *mut *mut TypeBridgeSchemaPackage,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let preflight = match package_open_output_preflight(out_package, out_diagnostics) {
        Ok(value) => value,
        Err(status) => return status,
    };
    // SAFETY: this performs only read-only bounded graph checks before caller writes.
    if let Err(status) = unsafe { preflight_chunked_package_descriptor(&preflight, descriptor) } {
        return status;
    }
    // SAFETY: outputs are pairwise disjoint and disjoint from every consumed input range.
    if let Err(status) = unsafe { initialize_package_open_outputs(out_package, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if descriptor.is_null() {
            return return_execution_error(schema_descriptor_null(), out_diagnostics);
        }
        // SAFETY: preflight checked the complete top-level descriptor range.
        let descriptor = unsafe { descriptor.read_unaligned() };
        let layout_valid = chunked_descriptor_layout_is_valid(&descriptor);
        let abi_supported = descriptor_abi_is_supported(descriptor.abi_major, descriptor.abi_minor);
        let semantic = descriptor.semantic_fingerprint_json;
        let semantic_fingerprint_presence = if semantic.total_length == 0
            && semantic.chunk_count == 0
            && semantic.chunks.is_null()
            && chunked_view_layout_header_is_valid(&semantic)
        {
            SdkProjectionEvidenceSlotPresence::Absent
        } else {
            SdkProjectionEvidenceSlotPresence::Present
        };
        // SAFETY: preflight checked every table and data range that valid layout can consume.
        match unsafe { schema_package::open_chunked(descriptor) } {
            Ok(package) => {
                // SAFETY: output was initialized and remains caller-writable.
                unsafe { out_package.write_unaligned(Box::into_raw(Box::new(package))) };
                TypeBridgeStatus::Ok
            }
            Err((status, cause)) => {
                let structural = if !layout_valid {
                    Some(schema_descriptor_layout_invalid(true))
                } else if !abi_supported {
                    Some(schema_descriptor_abi_unsupported())
                } else if semantic_fingerprint_presence == SdkProjectionEvidenceSlotPresence::Absent
                {
                    Some(schema_package_admission_rejected(
                        semantic_fingerprint_presence,
                    ))
                } else {
                    None
                };
                if let Some(diagnostic) = structural {
                    return_admission_error(diagnostic, cause, out_diagnostics)
                } else {
                    return_schema_package_open_error(
                        status,
                        cause,
                        semantic_fingerprint_presence,
                        out_diagnostics,
                    )
                }
            }
        }
    })
}

const _: unsafe extern "C" fn(
    *const TypeBridgeSchemaPackageDescriptorV1,
    *mut *mut TypeBridgeSchemaPackage,
    *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus = type_bridge_schema_package_open;

const _: unsafe extern "C" fn(
    *const TypeBridgeSchemaPackageChunkedDescriptorV1,
    *mut *mut TypeBridgeSchemaPackage,
    *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus = type_bridge_schema_package_open_chunked;

pub(crate) unsafe fn close_box<T>(slot: *mut *mut T) -> TypeBridgeStatus {
    guarded(|| {
        if slot.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: the caller supplies a writable slot containing either null or
        // one pointer previously returned by this exact TypeBridge close family.
        let value = unsafe { slot.read() };
        if value.is_null() {
            return TypeBridgeStatus::Ok;
        }
        // Clear first so ordinary repeated close through the same slot is safe.
        unsafe { slot.write(ptr::null_mut()) };
        // SAFETY: ownership of this exact allocation returns to Rust once.
        unsafe { drop(Box::from_raw(value)) };
        TypeBridgeStatus::Ok
    })
}

/// Close one Rust-owned schema package and clear the caller's slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_schema_package_close(
    package: *mut *mut TypeBridgeSchemaPackage,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer-to-pointer ownership contract is documented by the public header.
    unsafe { close_box(package) }
}

macro_rules! package_view {
    ($function:ident, $field:ident, $doc:literal) => {
        #[doc = $doc]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            package: *const TypeBridgeSchemaPackage,
            out_value: *mut TypeBridgeByteView,
        ) -> TypeBridgeStatus {
            guarded(|| {
                // SAFETY: initialize before inspecting the input handle.
                if let Err(status) = unsafe { initialize_view(out_value) } {
                    return status;
                }
                if package.is_null() {
                    return TypeBridgeStatus::InvalidArgument;
                }
                // SAFETY: caller retains a live immutable package handle for this call.
                let package = unsafe { &*package };
                match borrowed_view(&package.state().$field, out_value) {
                    Ok(()) => TypeBridgeStatus::Ok,
                    Err(status) => status,
                }
            })
        }
    };
}

package_view!(
    type_bridge_schema_package_authority_json,
    authority_json,
    "Borrow exact canonical schema-authority bytes from a live package."
);
package_view!(
    type_bridge_schema_package_authority_fingerprint,
    authority_fingerprint,
    "Borrow the 64 lowercase-hex fingerprint of the package's schema authority."
);
package_view!(
    type_bridge_schema_package_projection_json,
    projection_json,
    "Borrow exact canonical runtime-projection bytes from a live package."
);
package_view!(
    type_bridge_schema_package_semantic_fingerprint_json,
    semantic_fingerprint_json,
    "Borrow exact canonical semantic-fingerprint bytes from a live package."
);
package_view!(
    type_bridge_schema_package_binding_fingerprint_json,
    binding_fingerprint_json,
    "Borrow exact canonical binding-fingerprint bytes from a live package."
);
package_view!(
    type_bridge_schema_package_managed_scope,
    managed_scope,
    "Borrow exact managed-scope ID bytes from a live package."
);
package_view!(
    type_bridge_schema_package_semantic_profile,
    semantic_profile,
    "Borrow exact semantic-profile ID bytes from a live package."
);

/// Borrow canonical structured diagnostic JSON from a live diagnostic handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_diagnostics_json(
    diagnostics: *const TypeBridgeDiagnostics,
    out_json: *mut TypeBridgeByteView,
) -> TypeBridgeStatus {
    guarded(|| {
        // SAFETY: initialize before inspecting the input handle.
        if let Err(status) = unsafe { initialize_view(out_json) } {
            return status;
        }
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable diagnostics handle for this call.
        let diagnostics = unsafe { &*diagnostics };
        match borrowed_view(&diagnostics.encoded, out_json) {
            Ok(()) => TypeBridgeStatus::Ok,
            Err(status) => status,
        }
    })
}

/// Close one Rust-owned diagnostic handle and clear the caller's slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_diagnostics_close(
    diagnostics: *mut *mut TypeBridgeDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer-to-pointer ownership contract is documented by the public header.
    unsafe { close_box(diagnostics) }
}

#[cfg(test)]
mod tests {
    use super::{TypeBridgeStatus, guarded, runtime_admits};

    #[test]
    fn a_runtime_admits_its_major_up_to_its_own_minor() {
        // A later 3.1 runtime still serves 3.0 packages, but no 3.2 or other major.
        assert!(runtime_admits((3, 1), (3, 0)));
        assert!(runtime_admits((3, 1), (3, 1)));
        assert!(!runtime_admits((3, 1), (3, 2)));
        assert!(!runtime_admits((3, 1), (2, 0)));
        assert!(!runtime_admits((3, 1), (4, 0)));
        assert!(!runtime_admits((3, 0), (3, 1)));
    }

    #[test]
    fn panic_guard_maps_unwinding_to_the_stable_status() {
        assert_eq!(
            guarded(|| panic!("intentional C ABI panic-containment probe")),
            TypeBridgeStatus::Panic,
        );
    }
}
