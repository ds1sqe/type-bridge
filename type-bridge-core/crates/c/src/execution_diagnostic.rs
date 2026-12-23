use std::ptr;

use type_bridge_contract::error_code::{CommitFailure, ErrorCategory};
use type_bridge_contract::failure::{AnnotationKind, Failure, LockKind, Phase, Reason};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticPathSegment, SdkExecutionDiagnostic,
    SdkQueryDiagnosticPathKind,
};

use crate::abi::{TypeBridgeByteView, TypeBridgeStatus, close_box, guarded};
use crate::generated_preflight::{DirectOutputPreflight, direct_output_preflight};

/// Stable C category for one SDK execution diagnostic: the code's category
/// in the shared error code table, the same in every SDK.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TypeBridgeExecutionDiagnosticCategory {
    /// Caller input violates the generated SDK contract.
    InvalidInput = 1,
    /// The runtime or provider lacks a required capability.
    UnsupportedCapability = 2,
    /// A stable resource ceiling was exceeded.
    ResourceLimit = 3,
    /// A package, projection, fingerprint, signature or evidence identity
    /// does not match.
    Integrity = 4,
    /// The provider failed an operation.
    Provider = 5,
    /// Transaction lifecycle or commit certainty failed.
    Transaction = 6,
    /// The operation was cancelled cooperatively before or during supported work.
    Cancelled = 7,
    /// TypeBridge failed internally.
    Internal = 8,
    /// Canonical bytes, a handle or a wire value are malformed or inconsistent.
    InvalidContract = 9,
    /// A plan or query is invalid; it was refused before any I/O.
    InvalidPlan = 10,
    /// A terminal's required count was not met.
    Cardinality = 11,
    /// The provider's schema no longer matches the caller's schema authority.
    StaleSchema = 12,
    /// Provider evidence does not match the validated request.
    ResultDecode = 13,
}

impl From<ErrorCategory> for TypeBridgeExecutionDiagnosticCategory {
    fn from(value: ErrorCategory) -> Self {
        match value {
            ErrorCategory::InvalidInput => Self::InvalidInput,
            ErrorCategory::UnsupportedCapability => Self::UnsupportedCapability,
            ErrorCategory::ResourceLimit => Self::ResourceLimit,
            ErrorCategory::Integrity => Self::Integrity,
            ErrorCategory::Provider => Self::Provider,
            ErrorCategory::Transaction => Self::Transaction,
            ErrorCategory::Cancelled => Self::Cancelled,
            ErrorCategory::Internal => Self::Internal,
            ErrorCategory::InvalidContract => Self::InvalidContract,
            ErrorCategory::InvalidPlan => Self::InvalidPlan,
            ErrorCategory::Cardinality => Self::Cardinality,
            ErrorCategory::StaleSchema => Self::StaleSchema,
            ErrorCategory::ResultDecode => Self::ResultDecode,
        }
    }
}

/// Stable C kind for one typed execution-diagnostic path segment.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TypeBridgeExecutionDiagnosticPathKind {
    /// A stable SDK argument name in `primary`.
    Argument = 1,
    /// A zero-based collection position in `index`.
    Index = 2,
    /// A type kind and label in `primary` and `secondary`.
    Type = 3,
    /// Owner kind, owner label, and attribute label in the first three text views.
    Field = 4,
    /// Declaring relation and role label in `primary` and `secondary`.
    Role = 5,
    /// The complete typed-query request envelope.
    QueryRequest = 6,
    /// The typed-query graph plan.
    QueryPlan = 7,
    /// The selected typed-query terminal operation.
    QueryOperation = 8,
    /// The typed-query predicate tree.
    QueryPredicate = 9,
    /// The typed-query output shape.
    QueryOutput = 10,
    /// Provider solution or hydration evidence.
    QueryProviderEvidence = 11,
    /// The validated typed-query result envelope.
    QueryResult = 12,
    /// A plan-local binding ordinal in `index`.
    QueryBinding = 13,
    /// A descriptor and field identity in `primary` and `secondary`.
    QueryField = 14,
    /// A descriptor and role identity in `primary` and `secondary`.
    QueryRole = 15,
    /// A plan-local role-edge ordinal in `index`.
    QueryRoleEdge = 16,
    /// A zero-based output slot in `index`.
    QueryOutputSlot = 17,
    /// A declared output member in `primary`.
    QueryOutputName = 18,
    /// A canonical remote-contract field identity in `primary`.
    ContractField = 19,
    /// A canonical remote-contract identifier in `primary`.
    ContractIdentity = 20,
    /// A newer path kind unknown to this ABI minor.
    Unknown = 255,
}

/// Stable C kind for one typed execution-diagnostic detail.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TypeBridgeExecutionDiagnosticDetailKind {
    /// A Boolean in `boolean_value`.
    Boolean = 1,
    /// A non-negative count in `unsigned_value`.
    Count = 2,
    /// A non-negative byte count in `unsigned_value`.
    ByteCount = 3,
    /// A capability identity in `primary`.
    Capability = 4,
    /// A canonical scalar-domain spelling in `primary`.
    ValueType = 5,
    /// A type kind and label in `primary` and `secondary`.
    Type = 6,
    /// Owner kind, owner label, and attribute label in the first three text views.
    Field = 7,
    /// Declaring relation and role label in `primary` and `secondary`.
    Role = 8,
    /// Fingerprint domain, canonicalization, profile, and digest in all four text views.
    Fingerprint = 9,
    /// A redacted provider-operation spelling in `primary`.
    ProviderOperation = 10,
    /// A classified commit-outcome spelling in `primary`.
    CommitOutcome = 11,
    /// A bounded redacted query identity or an error code (such as a stored
    /// value's `rule`) in `primary`.
    Text = 12,
    /// A signed integer available through the signed-detail accessor.
    Signed = 13,
    /// A bounded ordered identity list available through list accessors.
    TextList = 14,
    /// Execution phase records available through the timeline accessors.
    ExecutionTimeline = 15,
    /// Exact canonical generic admission-diagnostics JSON array in `primary`.
    AdmissionCause = 16,
    /// A newer detail kind unknown to this ABI minor.
    Unknown = 255,
}

/// Summary of a diagnostic-owned execution timeline.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TypeBridgeExecutionTimelineViewV1 {
    /// Exact size of this view.
    pub struct_size: u32,
    /// Reserved zero word.
    pub reserved0: u32,
    /// UTC anchor in Unix milliseconds.
    pub anchor_unix_milliseconds: u64,
    /// Number of ordered stamps owned by the diagnostic.
    pub stamp_count: usize,
}

/// Read-only execution phase; text borrows the diagnostic lifetime.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeExecutionPhaseViewV1 {
    /// Exact size of this view.
    pub struct_size: u32,
    /// Whether statement_index is present (zero or one).
    pub has_statement_index: u32,
    /// Monotonic offset from call entry.
    pub offset_milliseconds: u64,
    /// Zero-based statement index, otherwise zero.
    pub statement_index: u32,
    /// Reserved zero word.
    pub reserved0: u32,
    /// Stable named phase.
    pub phase: TypeBridgeByteView,
    /// Stable failing phase, empty except on failure.
    pub failing_phase: TypeBridgeByteView,
}

/// Borrowed summary of one execution diagnostic.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeExecutionDiagnosticViewV1 {
    /// Exact size of this view.
    pub struct_size: u32,
    /// In-memory diagnostic contract version.
    pub version: u32,
    /// Stable category.
    pub category: TypeBridgeExecutionDiagnosticCategory,
    /// Reserved zero word.
    pub reserved0: u32,
    /// Stable machine-readable code.
    pub code: TypeBridgeByteView,
    /// Stable redacted message.
    pub message: TypeBridgeByteView,
    /// Number of typed path segments.
    pub path_count: usize,
    /// Number of deterministic typed details.
    pub detail_count: usize,
    /// Reserved zero words for compatible growth.
    pub reserved: [u64; 4],
}

/// Borrowed view of one typed execution-diagnostic path segment.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeExecutionDiagnosticPathViewV1 {
    /// Exact size of this view.
    pub struct_size: u32,
    /// Stable segment kind.
    pub kind: TypeBridgeExecutionDiagnosticPathKind,
    /// Zero-based position for an index segment, otherwise zero.
    pub index: u64,
    /// First kind-specific text component.
    pub primary: TypeBridgeByteView,
    /// Second kind-specific text component.
    pub secondary: TypeBridgeByteView,
    /// Third kind-specific text component.
    pub tertiary: TypeBridgeByteView,
    /// Reserved zero words for compatible growth.
    pub reserved: [u64; 4],
}

/// Borrowed view of one typed execution-diagnostic detail.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeExecutionDiagnosticDetailViewV1 {
    /// Exact size of this view.
    pub struct_size: u32,
    /// Stable detail-value kind.
    pub kind: TypeBridgeExecutionDiagnosticDetailKind,
    /// Exact Boolean value (zero or one), otherwise zero.
    pub boolean_value: u8,
    /// Reserved zero padding.
    pub reserved0: [u8; 7],
    /// Count or byte count, otherwise zero.
    pub unsigned_value: u64,
    /// Stable detail key.
    pub key: TypeBridgeByteView,
    /// First kind-specific text component.
    pub primary: TypeBridgeByteView,
    /// Second kind-specific text component.
    pub secondary: TypeBridgeByteView,
    /// Third kind-specific text component.
    pub tertiary: TypeBridgeByteView,
    /// Fourth kind-specific text component.
    pub quaternary: TypeBridgeByteView,
    /// Reserved zero words for compatible growth.
    pub reserved: [u64; 4],
}

/// ABI 1.7 typed provider failure of one execution diagnostic
/// (`type_bridge_execution_failure_v1_t`). Every field is zero, apart from
/// `struct_size`, when the diagnostic carries no typed failure.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TypeBridgeExecutionFailureV1 {
    /// Exact size of this view.
    pub struct_size: u32,
    /// `TYPE_BRIDGE_FAILURE_OUTCOME_*`.
    pub outcome: u32,
    /// `TYPE_BRIDGE_FAILURE_PHASE_*`.
    pub phase: u32,
    /// `TYPE_BRIDGE_FAILURE_REASON_*`.
    pub reason: u32,
    /// `TYPE_BRIDGE_FAILURE_LOCK_*`, for a conflict.
    pub lock_kind: u32,
    /// `TYPE_BRIDGE_FAILURE_ANNOTATION_*`, for a constraint.
    pub annotation: u32,
    /// One when repeating the whole transaction cannot duplicate a commit.
    pub retry_safe: u8,
    /// One when `op_index` names the staged plan that failed.
    pub has_op_index: u8,
    /// Reserved zero padding.
    pub reserved0: [u8; 2],
    /// Index of the failed staged plan, in staging order.
    pub op_index: u32,
    /// Provider code (for example `STC2`); empty when unknown.
    pub code: TypeBridgeByteView,
    /// Reserved zero words for compatible growth.
    pub reserved: [u64; 4],
}

#[derive(Debug)]
struct OwnedFailure {
    outcome: u32,
    phase: u32,
    reason: u32,
    lock_kind: u32,
    annotation: u32,
    retry_safe: bool,
    op_index: Option<u32>,
    code: Vec<u8>,
}

impl From<&Failure> for OwnedFailure {
    fn from(failure: &Failure) -> Self {
        let mut output = Self {
            outcome: 2,
            phase: 2,
            reason: 0,
            lock_kind: 0,
            annotation: 0,
            retry_safe: failure.retry_safe(),
            op_index: None,
            code: failure.code().map(bytes).unwrap_or_default(),
        };
        if let Failure::Rejected {
            phase,
            reason,
            op_index,
        } = failure
        {
            output.outcome = 1;
            output.phase = match phase {
                Phase::Query => 1,
                Phase::Commit => 2,
                _ => 0,
            };
            output.op_index = *op_index;
            output.reason = match reason {
                Reason::Conflict { lock } => {
                    output.lock_kind = match lock {
                        LockKind::Exclusive => 1,
                        LockKind::RequireDeletedKey => 2,
                        LockKind::DeletingRequiredKey => 3,
                        _ => 4,
                    };
                    1
                }
                Reason::Cardinality => 2,
                Reason::Unique => 3,
                Reason::Constraint { annotation } => {
                    output.annotation = match annotation {
                        AnnotationKind::Abstract => 1,
                        AnnotationKind::Regex => 2,
                        AnnotationKind::Range => 3,
                        AnnotationKind::Values => 4,
                        AnnotationKind::Distinct => 5,
                        _ => 6,
                    };
                    4
                }
                _ => 5,
            };
        }
        output
    }
}

#[derive(Debug)]
struct OwnedPath {
    kind: TypeBridgeExecutionDiagnosticPathKind,
    index: u64,
    text: [Vec<u8>; 3],
}

#[derive(Debug)]
struct OwnedDetail {
    key: Vec<u8>,
    kind: TypeBridgeExecutionDiagnosticDetailKind,
    boolean_value: bool,
    unsigned_value: u64,
    signed_value: i64,
    text: [Vec<u8>; 4],
    list: Vec<Vec<u8>>,
    timeline: Option<type_bridge_contract::execution_timeline::ExecutionTimeline>,
}

#[derive(Debug)]
struct OwnedDiagnostic {
    version: u32,
    category: TypeBridgeExecutionDiagnosticCategory,
    code: Vec<u8>,
    message: Vec<u8>,
    path: Vec<OwnedPath>,
    details: Vec<OwnedDetail>,
    failure: Option<OwnedFailure>,
}

/// Opaque ordered SDK execution-diagnostic collection owned by Rust.
pub struct TypeBridgeExecutionDiagnostics {
    items: Vec<OwnedDiagnostic>,
}

fn check_slice<T>(values: &[T], preflight: &DirectOutputPreflight) -> Result<(), TypeBridgeStatus> {
    let bytes = values
        .len()
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(TypeBridgeStatus::ResourceLimit)?;
    preflight.check_bytes(values.as_ptr().cast(), bytes)
}

impl TypeBridgeExecutionDiagnostics {
    pub(crate) fn callback_cause(&self) -> String {
        self.items
            .iter()
            .map(|item| {
                let mut cause = format!(
                    "{}: {}",
                    String::from_utf8_lossy(&item.code),
                    String::from_utf8_lossy(&item.message)
                );
                for detail in &item.details {
                    if detail.kind == TypeBridgeExecutionDiagnosticDetailKind::AdmissionCause {
                        cause.push_str(": ");
                        cause.push_str(&String::from_utf8_lossy(&detail.text[0]));
                    }
                }
                cause
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub(crate) fn check_borrowed_ranges(
        &self,
        preflight: &DirectOutputPreflight,
    ) -> Result<(), TypeBridgeStatus> {
        check_slice(&self.items, preflight)?;
        for diagnostic in &self.items {
            for value in [&diagnostic.code, &diagnostic.message] {
                check_slice(value, preflight)?;
            }
            check_slice(&diagnostic.path, preflight)?;
            for path in &diagnostic.path {
                for value in &path.text {
                    check_slice(value, preflight)?;
                }
            }
            check_slice(&diagnostic.details, preflight)?;
            if let Some(failure) = &diagnostic.failure {
                check_slice(&failure.code, preflight)?;
            }
            for detail in &diagnostic.details {
                check_slice(&detail.key, preflight)?;
                for value in &detail.text {
                    check_slice(value, preflight)?;
                }
                if let Some(timeline) = &detail.timeline {
                    check_slice(timeline.stamps(), preflight)?;
                }
                check_slice(&detail.list, preflight)?;
                for value in &detail.list {
                    check_slice(value, preflight)?;
                }
            }
        }
        Ok(())
    }
}

unsafe fn preflight_diagnostics_output<T>(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    output: *mut T,
) -> Result<DirectOutputPreflight, TypeBridgeStatus> {
    let preflight = direct_output_preflight(&[(output.cast(), std::mem::size_of::<T>())])?;
    if !diagnostics.is_null() {
        preflight.check_bytes(
            diagnostics.cast(),
            std::mem::size_of::<TypeBridgeExecutionDiagnostics>(),
        )?;
        // SAFETY: the complete immutable outer handle was checked first.
        unsafe { &*diagnostics }.check_borrowed_ranges(&preflight)?;
    }
    Ok(preflight)
}

fn bytes(value: impl AsRef<str>) -> Vec<u8> {
    value.as_ref().as_bytes().to_vec()
}

fn type_parts(value: &type_bridge_contract::id::TypeId) -> [Vec<u8>; 2] {
    [
        bytes(match value.kind() {
            type_bridge_contract::id::TypeKind::Entity => "entity",
            type_bridge_contract::id::TypeKind::Relation => "relation",
            type_bridge_contract::id::TypeKind::Attribute => "attribute",
            type_bridge_contract::id::TypeKind::Struct => "struct",
        }),
        bytes(value.label().as_str()),
    ]
}

impl From<&SdkDiagnosticPathSegment> for OwnedPath {
    fn from(value: &SdkDiagnosticPathSegment) -> Self {
        let mut output = Self {
            kind: TypeBridgeExecutionDiagnosticPathKind::Unknown,
            index: 0,
            text: std::array::from_fn(|_| Vec::new()),
        };
        match value {
            SdkDiagnosticPathSegment::Argument(name) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::Argument;
                output.text[0] = bytes(name.as_str());
            }
            SdkDiagnosticPathSegment::Index(index) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::Index;
                output.index = *index;
            }
            SdkDiagnosticPathSegment::Type(id) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::Type;
                let parts = type_parts(id);
                output.text[0] = parts[0].clone();
                output.text[1] = parts[1].clone();
            }
            SdkDiagnosticPathSegment::Field(id) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::Field;
                let parts = type_parts(id.owner());
                output.text[0] = parts[0].clone();
                output.text[1] = parts[1].clone();
                output.text[2] = bytes(id.attribute().label().as_str());
            }
            SdkDiagnosticPathSegment::Role(id) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::Role;
                output.text[0] = bytes(id.declaring_relation().as_str());
                output.text[1] = bytes(id.label().as_str());
            }
            SdkDiagnosticPathSegment::Query(kind) => {
                output.kind = match kind {
                    SdkQueryDiagnosticPathKind::Request => {
                        TypeBridgeExecutionDiagnosticPathKind::QueryRequest
                    }
                    SdkQueryDiagnosticPathKind::Plan => {
                        TypeBridgeExecutionDiagnosticPathKind::QueryPlan
                    }
                    SdkQueryDiagnosticPathKind::Operation => {
                        TypeBridgeExecutionDiagnosticPathKind::QueryOperation
                    }
                    SdkQueryDiagnosticPathKind::Predicate => {
                        TypeBridgeExecutionDiagnosticPathKind::QueryPredicate
                    }
                    SdkQueryDiagnosticPathKind::Output => {
                        TypeBridgeExecutionDiagnosticPathKind::QueryOutput
                    }
                    SdkQueryDiagnosticPathKind::ProviderEvidence => {
                        TypeBridgeExecutionDiagnosticPathKind::QueryProviderEvidence
                    }
                    SdkQueryDiagnosticPathKind::Result => {
                        TypeBridgeExecutionDiagnosticPathKind::QueryResult
                    }
                    _ => TypeBridgeExecutionDiagnosticPathKind::Unknown,
                };
            }
            SdkDiagnosticPathSegment::QueryBinding(index) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::QueryBinding;
                output.index = u64::from(*index);
            }
            SdkDiagnosticPathSegment::QueryField { owner, name } => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::QueryField;
                output.text[0] = bytes(owner.as_str());
                output.text[1] = bytes(name.as_str());
            }
            SdkDiagnosticPathSegment::QueryRole { owner, name } => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::QueryRole;
                output.text[0] = bytes(owner.as_str());
                output.text[1] = bytes(name.as_str());
            }
            SdkDiagnosticPathSegment::QueryRoleEdge(index) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::QueryRoleEdge;
                output.index = u64::from(*index);
            }
            SdkDiagnosticPathSegment::QueryOutputSlot(index) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::QueryOutputSlot;
                output.index = *index;
            }
            SdkDiagnosticPathSegment::QueryOutputName(name) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::QueryOutputName;
                output.text[0] = bytes(name.as_str());
            }
            SdkDiagnosticPathSegment::ContractField(name) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::ContractField;
                output.text[0] = bytes(name.as_str());
            }
            SdkDiagnosticPathSegment::ContractIdentity(name) => {
                output.kind = TypeBridgeExecutionDiagnosticPathKind::ContractIdentity;
                output.text[0] = bytes(name.as_str());
            }
            _ => {}
        }
        output
    }
}

impl OwnedDetail {
    fn from_sdk(
        key: &type_bridge_contract::sdk_diagnostic::SdkDiagnosticName,
        value: &SdkDiagnosticDetailValue,
    ) -> Self {
        let mut output = Self {
            key: bytes(key.as_str()),
            kind: TypeBridgeExecutionDiagnosticDetailKind::Unknown,
            boolean_value: false,
            unsigned_value: 0,
            signed_value: 0,
            text: std::array::from_fn(|_| Vec::new()),
            list: Vec::new(),
            timeline: None,
        };
        match value {
            SdkDiagnosticDetailValue::ExecutionTimeline(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::ExecutionTimeline;
                output.timeline = Some(value.clone());
            }
            SdkDiagnosticDetailValue::Boolean(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Boolean;
                output.boolean_value = *value;
            }
            SdkDiagnosticDetailValue::Count(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Count;
                output.unsigned_value = *value;
            }
            SdkDiagnosticDetailValue::ByteCount(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::ByteCount;
                output.unsigned_value = *value;
            }
            SdkDiagnosticDetailValue::Capability(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Capability;
                output.text[0] = bytes(value.as_str());
            }
            SdkDiagnosticDetailValue::ValueType(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::ValueType;
                output.text[0] = bytes(value.as_str());
            }
            SdkDiagnosticDetailValue::Type(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Type;
                let parts = type_parts(value);
                output.text[0] = parts[0].clone();
                output.text[1] = parts[1].clone();
            }
            SdkDiagnosticDetailValue::Field(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Field;
                let parts = type_parts(value.owner());
                output.text[0] = parts[0].clone();
                output.text[1] = parts[1].clone();
                output.text[2] = bytes(value.attribute().label().as_str());
            }
            SdkDiagnosticDetailValue::Role(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Role;
                output.text[0] = bytes(value.declaring_relation().as_str());
                output.text[1] = bytes(value.label().as_str());
            }
            SdkDiagnosticDetailValue::Fingerprint(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Fingerprint;
                output.text[0] = bytes(value.domain().as_str());
                output.text[1] = bytes(value.canonicalization().as_str());
                output.text[2] = value
                    .semantic_profile()
                    .map_or_else(Vec::new, |profile| bytes(profile.as_str()));
                output.text[3] = bytes(value.digest().to_hex());
            }
            SdkDiagnosticDetailValue::ProviderOperation(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::ProviderOperation;
                output.text[0] = bytes(value.as_str());
            }
            SdkDiagnosticDetailValue::CommitOutcome(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::CommitOutcome;
                output.text[0] = bytes(value.as_str());
            }
            SdkDiagnosticDetailValue::Signed(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Signed;
                output.signed_value = *value;
            }
            SdkDiagnosticDetailValue::QueryIdentity(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Text;
                output.text[0] = bytes(value.as_str());
            }
            SdkDiagnosticDetailValue::Code(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Text;
                output.text[0] = bytes(value.as_str());
            }
            SdkDiagnosticDetailValue::ProviderCode(value) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::Text;
                output.text[0] = bytes(value.as_str());
            }
            SdkDiagnosticDetailValue::QueryIdentityList(values) => {
                output.kind = TypeBridgeExecutionDiagnosticDetailKind::TextList;
                output.list = values.iter().map(|value| bytes(value.as_str())).collect();
            }
            _ => {}
        }
        output
    }
}

impl From<SdkExecutionDiagnostic> for OwnedDiagnostic {
    fn from(value: SdkExecutionDiagnostic) -> Self {
        Self {
            version: u32::from(value.version().get()),
            category: value.category().into(),
            code: bytes(value.code().as_str()),
            message: bytes(value.message().as_str()),
            path: value.path().iter().map(OwnedPath::from).collect(),
            // Typed-failure details are read through the failure accessor.
            details: value
                .released_details()
                .map(|(key, detail)| OwnedDetail::from_sdk(key, detail))
                .collect(),
            // ABI 1.7 reads the typed failure through its own accessor.
            failure: value.failure().map(OwnedFailure::from),
        }
    }
}

pub(crate) fn execution_diagnostics_handle(
    diagnostics: Vec<SdkExecutionDiagnostic>,
) -> TypeBridgeExecutionDiagnostics {
    TypeBridgeExecutionDiagnostics {
        items: diagnostics.into_iter().map(OwnedDiagnostic::from).collect(),
    }
}

/// Preserve the structured admission cause without changing the shared SDK contract.
pub(crate) fn admission_diagnostics_handle(
    diagnostic: SdkExecutionDiagnostic,
    cause: Vec<type_bridge_contract::diagnostic::Diagnostic>,
) -> TypeBridgeExecutionDiagnostics {
    diagnostics_with_encoded_cause(
        diagnostic,
        crate::diagnostic::diagnostics_handle(cause).encoded,
    )
}

/// Raw callback causes keep the raw failure's contract-JSON object, with the
/// provider's message and code, beside the redacted SDK diagnostic.
pub(crate) fn raw_execution_diagnostics_handle(
    diagnostic: SdkExecutionDiagnostic,
    error: type_bridge_orm::session::raw::RawQueryError,
) -> TypeBridgeExecutionDiagnostics {
    let cause = serde_json::to_vec(&serde_json::json!([crate::raw::raw_error_json(&error)]))
        .expect("raw error fields are JSON primitives");
    diagnostics_with_encoded_cause(diagnostic, cause)
}

fn diagnostics_with_encoded_cause(
    diagnostic: SdkExecutionDiagnostic,
    cause: Vec<u8>,
) -> TypeBridgeExecutionDiagnostics {
    let mut item = OwnedDiagnostic::from(diagnostic);
    item.details.push(OwnedDetail {
        key: b"admission_cause".to_vec(),
        kind: TypeBridgeExecutionDiagnosticDetailKind::AdmissionCause,
        boolean_value: false,
        unsigned_value: 0,
        signed_value: 0,
        text: [cause, Vec::new(), Vec::new(), Vec::new()],
        list: Vec::new(),
        timeline: None,
    });
    item.details.sort_by(|left, right| left.key.cmp(&right.key));
    TypeBridgeExecutionDiagnostics { items: vec![item] }
}

/// The status of a failed commit, from the core's one commit classification.
pub(crate) fn commit_status(failure: Option<CommitFailure>) -> Option<TypeBridgeStatus> {
    failure.map(|failure| match failure {
        CommitFailure::Rejected => TypeBridgeStatus::CommitRejected,
        CommitFailure::Conflict => TypeBridgeStatus::CommitConflict,
        CommitFailure::OutcomeUnknown => TypeBridgeStatus::CommitOutcomeUnknown,
    })
}

pub(crate) fn status_for(diagnostic: &SdkExecutionDiagnostic) -> TypeBridgeStatus {
    if let Some(status) = commit_status(diagnostic.commit_failure_kind()) {
        return status;
    }
    status_for_category(diagnostic.category())
}

/// The C status every refusal of `category` returns.
pub(crate) fn status_for_category(category: ErrorCategory) -> TypeBridgeStatus {
    match category {
        ErrorCategory::InvalidInput
        | ErrorCategory::InvalidPlan
        | ErrorCategory::Cardinality
        | ErrorCategory::InvalidContract => TypeBridgeStatus::InvalidArgument,
        ErrorCategory::UnsupportedCapability => TypeBridgeStatus::Unsupported,
        ErrorCategory::ResourceLimit => TypeBridgeStatus::ResourceLimit,
        ErrorCategory::Cancelled => TypeBridgeStatus::Cancelled,
        ErrorCategory::StaleSchema
        | ErrorCategory::ResultDecode
        | ErrorCategory::Integrity
        | ErrorCategory::Provider
        | ErrorCategory::Transaction
        | ErrorCategory::Internal => TypeBridgeStatus::ExecutionFailed,
    }
}

fn empty_view() -> TypeBridgeByteView {
    TypeBridgeByteView {
        data: ptr::null(),
        length: 0,
    }
}

pub(crate) fn empty_diagnostic_view() -> TypeBridgeExecutionDiagnosticViewV1 {
    TypeBridgeExecutionDiagnosticViewV1 {
        struct_size: 0,
        version: 0,
        category: TypeBridgeExecutionDiagnosticCategory::Internal,
        reserved0: 0,
        code: empty_view(),
        message: empty_view(),
        path_count: 0,
        detail_count: 0,
        reserved: [0; 4],
    }
}

fn empty_path_view() -> TypeBridgeExecutionDiagnosticPathViewV1 {
    TypeBridgeExecutionDiagnosticPathViewV1 {
        struct_size: 0,
        kind: TypeBridgeExecutionDiagnosticPathKind::Unknown,
        index: 0,
        primary: empty_view(),
        secondary: empty_view(),
        tertiary: empty_view(),
        reserved: [0; 4],
    }
}

pub(crate) fn empty_detail_view() -> TypeBridgeExecutionDiagnosticDetailViewV1 {
    TypeBridgeExecutionDiagnosticDetailViewV1 {
        struct_size: 0,
        kind: TypeBridgeExecutionDiagnosticDetailKind::Unknown,
        boolean_value: 0,
        reserved0: [0; 7],
        unsigned_value: 0,
        key: empty_view(),
        primary: empty_view(),
        secondary: empty_view(),
        tertiary: empty_view(),
        quaternary: empty_view(),
        reserved: [0; 4],
    }
}

fn view(value: &[u8]) -> TypeBridgeByteView {
    if value.is_empty() {
        empty_view()
    } else {
        TypeBridgeByteView {
            data: value.as_ptr(),
            length: value.len(),
        }
    }
}

/// Return the number of ordered SDK execution diagnostics.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_count(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    out_count: *mut usize,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_count) } {
        return status;
    }
    guarded(|| {
        if out_count.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: the caller supplied a writable output slot.
        unsafe { out_count.write(0) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        // SAFETY: output was validated above.
        unsafe { out_count.write(diagnostics.items.len()) };
        TypeBridgeStatus::Ok
    })
}

/// Borrow one ordered SDK execution-diagnostic summary.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_get_v1(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    index: usize,
    out_diagnostic: *mut TypeBridgeExecutionDiagnosticViewV1,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_diagnostic) } {
        return status;
    }
    guarded(|| {
        if out_diagnostic.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller supplied one writable output view.
        unsafe { out_diagnostic.write(empty_diagnostic_view()) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        let Some(item) = diagnostics.items.get(index) else {
            return TypeBridgeStatus::InvalidArgument;
        };
        let struct_size = match u32::try_from(size_of::<TypeBridgeExecutionDiagnosticViewV1>()) {
            Ok(value) => value,
            Err(_) => return TypeBridgeStatus::Panic,
        };
        // SAFETY: output was validated and initialized above.
        unsafe {
            out_diagnostic.write(TypeBridgeExecutionDiagnosticViewV1 {
                struct_size,
                version: item.version,
                category: item.category,
                reserved0: 0,
                code: view(&item.code),
                message: view(&item.message),
                path_count: item.path.len(),
                detail_count: item.details.len(),
                reserved: [0; 4],
            })
        };
        TypeBridgeStatus::Ok
    })
}

/// Borrow one typed path segment from an SDK execution diagnostic.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_path_get_v1(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    path_index: usize,
    out_path: *mut TypeBridgeExecutionDiagnosticPathViewV1,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_path) } {
        return status;
    }
    guarded(|| {
        if out_path.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller supplied one writable output view.
        unsafe { out_path.write(empty_path_view()) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        let Some(path) = diagnostics
            .items
            .get(diagnostic_index)
            .and_then(|diagnostic| diagnostic.path.get(path_index))
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        let struct_size = match u32::try_from(size_of::<TypeBridgeExecutionDiagnosticPathViewV1>())
        {
            Ok(value) => value,
            Err(_) => return TypeBridgeStatus::Panic,
        };
        // SAFETY: output was validated and initialized above.
        unsafe {
            out_path.write(TypeBridgeExecutionDiagnosticPathViewV1 {
                struct_size,
                kind: path.kind,
                index: path.index,
                primary: view(&path.text[0]),
                secondary: view(&path.text[1]),
                tertiary: view(&path.text[2]),
                reserved: [0; 4],
            })
        };
        TypeBridgeStatus::Ok
    })
}

/// Borrow one deterministic typed detail from an SDK execution diagnostic.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_detail_get_v1(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    detail_index: usize,
    out_detail: *mut TypeBridgeExecutionDiagnosticDetailViewV1,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_detail) } {
        return status;
    }
    guarded(|| {
        if out_detail.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller supplied one writable output view.
        unsafe { out_detail.write(empty_detail_view()) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        let Some(detail) = diagnostics
            .items
            .get(diagnostic_index)
            .and_then(|diagnostic| diagnostic.details.get(detail_index))
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        let struct_size = match u32::try_from(size_of::<TypeBridgeExecutionDiagnosticDetailViewV1>())
        {
            Ok(value) => value,
            Err(_) => return TypeBridgeStatus::Panic,
        };
        // SAFETY: output was validated and initialized above.
        unsafe {
            out_detail.write(TypeBridgeExecutionDiagnosticDetailViewV1 {
                struct_size,
                kind: detail.kind,
                boolean_value: u8::from(detail.boolean_value),
                reserved0: [0; 7],
                unsigned_value: detail.unsigned_value,
                key: view(&detail.key),
                primary: view(&detail.text[0]),
                secondary: view(&detail.text[1]),
                tertiary: view(&detail.text[2]),
                quaternary: view(&detail.text[3]),
                reserved: [0; 4],
            })
        };
        TypeBridgeStatus::Ok
    })
}

/// ABI 1.7: report the typed provider failure of one diagnostic: outcome,
/// phase, reason, lock kind, annotation, `retry_safe`, the staged
/// `op_index` and the provider code. A diagnostic without a typed failure
/// reports `TYPE_BRIDGE_FAILURE_OUTCOME_NONE` and zero fields.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_failure_get_v1(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    out_failure: *mut TypeBridgeExecutionFailureV1,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_failure) } {
        return status;
    }
    guarded(|| {
        if out_failure.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        let Ok(struct_size) = u32::try_from(size_of::<TypeBridgeExecutionFailureV1>()) else {
            return TypeBridgeStatus::Panic;
        };
        let mut output = TypeBridgeExecutionFailureV1 {
            struct_size,
            outcome: 0,
            phase: 0,
            reason: 0,
            lock_kind: 0,
            annotation: 0,
            retry_safe: 0,
            has_op_index: 0,
            reserved0: [0; 2],
            op_index: 0,
            code: empty_view(),
            reserved: [0; 4],
        };
        // SAFETY: caller supplied one writable output view.
        unsafe { out_failure.write(output) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        let Some(diagnostic) = diagnostics.items.get(diagnostic_index) else {
            return TypeBridgeStatus::InvalidArgument;
        };
        if let Some(failure) = &diagnostic.failure {
            output.outcome = failure.outcome;
            output.phase = failure.phase;
            output.reason = failure.reason;
            output.lock_kind = failure.lock_kind;
            output.annotation = failure.annotation;
            output.retry_safe = u8::from(failure.retry_safe);
            output.has_op_index = u8::from(failure.op_index.is_some());
            output.op_index = failure.op_index.unwrap_or(0);
            output.code = view(&failure.code);
            // SAFETY: output was validated and initialized above.
            unsafe { out_failure.write(output) };
        }
        TypeBridgeStatus::Ok
    })
}

/// Read one signed detail without changing the frozen version-1 detail view.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_detail_signed(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    detail_index: usize,
    out_value: *mut i64,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_value) } {
        return status;
    }
    guarded(|| {
        if out_value.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: the caller supplied a writable output slot.
        unsafe { out_value.write(0) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        let Some(detail) = diagnostics
            .items
            .get(diagnostic_index)
            .and_then(|diagnostic| diagnostic.details.get(detail_index))
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        if detail.kind != TypeBridgeExecutionDiagnosticDetailKind::Signed {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: the output was initialized above.
        unsafe { out_value.write(detail.signed_value) };
        TypeBridgeStatus::Ok
    })
}

/// Return the entry count for one bounded text-list detail.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_detail_list_count(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    detail_index: usize,
    out_count: *mut usize,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_count) } {
        return status;
    }
    guarded(|| {
        if out_count.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: the caller supplied a writable output slot.
        unsafe { out_count.write(0) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        let Some(detail) = diagnostics
            .items
            .get(diagnostic_index)
            .and_then(|diagnostic| diagnostic.details.get(detail_index))
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        if detail.kind != TypeBridgeExecutionDiagnosticDetailKind::TextList {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: the output was initialized above.
        unsafe { out_count.write(detail.list.len()) };
        TypeBridgeStatus::Ok
    })
}

/// Borrow one entry from a bounded text-list detail.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_detail_list_get(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    detail_index: usize,
    list_index: usize,
    out_value: *mut TypeBridgeByteView,
) -> TypeBridgeStatus {
    // SAFETY: complete diagnostics graph is fenced before any caller output write.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_value) } {
        return status;
    }
    guarded(|| {
        if out_value.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: the caller supplied a writable output view.
        unsafe { out_value.write(empty_view()) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable handle during this call.
        let diagnostics = unsafe { &*diagnostics };
        let Some(detail) = diagnostics
            .items
            .get(diagnostic_index)
            .and_then(|diagnostic| diagnostic.details.get(detail_index))
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        if detail.kind != TypeBridgeExecutionDiagnosticDetailKind::TextList {
            return TypeBridgeStatus::InvalidArgument;
        }
        let Some(item) = detail.list.get(list_index) else {
            return TypeBridgeStatus::InvalidArgument;
        };
        // SAFETY: the output was initialized above and borrows the live handle.
        unsafe { out_value.write(view(item)) };
        TypeBridgeStatus::Ok
    })
}

/// Read one timeline from a diagnostic-owned execution timeline.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_timeline_get_v1(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    detail_index: usize,
    out_value: *mut TypeBridgeExecutionTimelineViewV1,
) -> TypeBridgeStatus {
    // SAFETY: fence the complete diagnostic graph before writing caller outputs.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_value) } {
        return status;
    }
    guarded(|| {
        if out_value.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: output is writable and does not alias the diagnostic.
        unsafe { out_value.write(TypeBridgeExecutionTimelineViewV1::default()) };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains the immutable diagnostic handle.
        let diagnostics = unsafe { &*diagnostics };
        let Some(timeline) = diagnostics
            .items
            .get(diagnostic_index)
            .and_then(|item| item.details.get(detail_index))
            .and_then(|detail| detail.timeline.as_ref())
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        // SAFETY: output was fenced and initialized above.
        unsafe {
            out_value.write(TypeBridgeExecutionTimelineViewV1 {
                struct_size: size_of::<TypeBridgeExecutionTimelineViewV1>() as u32,
                reserved0: 0,
                anchor_unix_milliseconds: timeline.anchor_unix_milliseconds(),
                stamp_count: timeline.stamps().len(),
            })
        };
        TypeBridgeStatus::Ok
    })
}

/// Read one phase from a diagnostic-owned execution timeline.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_phase_get_v1(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    diagnostic_index: usize,
    detail_index: usize,
    stamp_index: usize,
    out_value: *mut TypeBridgeExecutionPhaseViewV1,
) -> TypeBridgeStatus {
    // SAFETY: fence the complete diagnostic graph before writing caller outputs.
    if let Err(status) = unsafe { preflight_diagnostics_output(diagnostics, out_value) } {
        return status;
    }
    guarded(|| {
        if out_value.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: output is writable and does not alias the diagnostic.
        unsafe {
            out_value.write(TypeBridgeExecutionPhaseViewV1 {
                struct_size: 0,
                has_statement_index: 0,
                offset_milliseconds: 0,
                statement_index: 0,
                reserved0: 0,
                phase: empty_view(),
                failing_phase: empty_view(),
            })
        };
        if diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains the immutable diagnostic handle.
        let diagnostics = unsafe { &*diagnostics };
        let Some(timeline) = diagnostics
            .items
            .get(diagnostic_index)
            .and_then(|item| item.details.get(detail_index))
            .and_then(|detail| detail.timeline.as_ref())
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        let Some(stamp) = timeline.stamps().get(stamp_index) else {
            return TypeBridgeStatus::InvalidArgument;
        };
        // SAFETY: output was fenced and initialized above.
        unsafe {
            out_value.write(TypeBridgeExecutionPhaseViewV1 {
                struct_size: size_of::<TypeBridgeExecutionPhaseViewV1>() as u32,
                has_statement_index: u32::from(stamp.statement_index.is_some()),
                offset_milliseconds: stamp.offset_milliseconds,
                statement_index: stamp.statement_index.unwrap_or(0),
                reserved0: 0,
                phase: view(stamp.phase.as_str().as_bytes()),
                failing_phase: stamp
                    .failing_phase
                    .map_or_else(empty_view, |phase| view(phase.as_str().as_bytes())),
            })
        };
        TypeBridgeStatus::Ok
    })
}

/// Close one Rust-owned SDK execution-diagnostic collection and clear its slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_execution_diagnostics_close(
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer-to-pointer ownership contract is documented by the public header.
    unsafe { close_box(diagnostics) }
}

pub(crate) unsafe fn initialize_execution_outputs<T>(
    out_value: *mut *mut T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<(), TypeBridgeStatus> {
    let output_size = std::mem::size_of::<*mut T>();
    let outputs_overlap = !out_value.is_null()
        && !out_diagnostics.is_null()
        && out_value
            .addr()
            .checked_add(output_size)
            .zip(out_diagnostics.addr().checked_add(output_size))
            .is_none_or(|(value_end, diagnostics_end)| {
                out_value.addr() < diagnostics_end && out_diagnostics.addr() < value_end
            });
    if outputs_overlap {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    if !out_value.is_null() {
        // SAFETY: a non-null output slot is writable by the C caller contract.
        unsafe { out_value.write_unaligned(ptr::null_mut()) };
    }
    if !out_diagnostics.is_null() {
        // SAFETY: a non-null output slot is writable by the C caller contract.
        unsafe { out_diagnostics.write_unaligned(ptr::null_mut()) };
    }
    if out_value.is_null() || out_diagnostics.is_null() {
        Err(TypeBridgeStatus::InvalidArgument)
    } else {
        Ok(())
    }
}

pub(crate) fn return_execution_error(
    diagnostic: SdkExecutionDiagnostic,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let status = status_for(&diagnostic);
    // SAFETY: the shared output initializer proved this slot writable and distinct.
    unsafe {
        out_diagnostics.write_unaligned(Box::into_raw(Box::new(execution_diagnostics_handle(
            vec![diagnostic],
        ))))
    };
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> *mut TypeBridgeExecutionDiagnostics {
        Box::into_raw(Box::new(TypeBridgeExecutionDiagnostics {
            items: vec![OwnedDiagnostic {
                version: 1,
                category: TypeBridgeExecutionDiagnosticCategory::InvalidInput,
                code: b"query_diagnostic_code_with_alias_storage".to_vec(),
                message: b"Stable redacted query diagnostic message with ample alias storage"
                    .to_vec(),
                path: vec![OwnedPath {
                    kind: TypeBridgeExecutionDiagnosticPathKind::QueryOutputName,
                    index: 0,
                    text: [
                        b"output_member_with_ample_alias_storage".to_vec(),
                        Vec::new(),
                        Vec::new(),
                    ],
                }],
                details: vec![
                    OwnedDetail {
                        key: b"signed_bound_with_alias_storage".to_vec(),
                        kind: TypeBridgeExecutionDiagnosticDetailKind::Signed,
                        boolean_value: false,
                        unsigned_value: 0,
                        signed_value: -17,
                        text: std::array::from_fn(|_| Vec::new()),
                        list: Vec::new(),
                        timeline: None,
                    },
                    OwnedDetail {
                        key: b"binding_list_with_alias_storage".to_vec(),
                        kind: TypeBridgeExecutionDiagnosticDetailKind::TextList,
                        boolean_value: false,
                        unsigned_value: 0,
                        signed_value: 0,
                        text: std::array::from_fn(|_| Vec::new()),
                        timeline: None,
                        list: vec![
                            b"binding_identity_with_ample_alias_storage".to_vec(),
                            b"second_binding_identity".to_vec(),
                        ],
                    },
                ],
                failure: None,
            }],
        }))
    }

    #[test]
    fn execution_timeline_detail_is_preserved() {
        let timeline: type_bridge_contract::execution_timeline::ExecutionTimeline =
            serde_json::from_value(serde_json::json!({
                "anchor_unix_milliseconds": 1000,
                "stamps": [
                    {"phase": "fired", "offset_milliseconds": 0},
                    {"phase": "failed", "offset_milliseconds": 5, "failing_phase": "fired"}
                ]
            }))
            .unwrap();
        let diagnostic = type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic::internal_failure()
            .try_with_detail(
                type_bridge_contract::sdk_diagnostic::SdkDiagnosticName::new("execution_timeline").unwrap(),
                type_bridge_contract::sdk_diagnostic::SdkDiagnosticDetailValue::ExecutionTimeline(timeline.clone()),
            ).unwrap();
        let diagnostics = TypeBridgeExecutionDiagnostics {
            items: vec![diagnostic.into()],
        };
        let mut summary = TypeBridgeExecutionTimelineViewV1::default();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_timeline_get_v1(&diagnostics, 0, 0, &mut summary)
            },
            TypeBridgeStatus::Ok
        );
        assert_eq!(summary.anchor_unix_milliseconds, 1000);
        assert_eq!(summary.stamp_count, 2);
        let mut phase = std::mem::MaybeUninit::<TypeBridgeExecutionPhaseViewV1>::uninit();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_phase_get_v1(
                    &diagnostics,
                    0,
                    0,
                    1,
                    phase.as_mut_ptr(),
                )
            },
            TypeBridgeStatus::Ok
        );
        let phase = unsafe { phase.assume_init() };
        assert_eq!(phase.offset_milliseconds, 5);
        assert_eq!(
            unsafe {
                std::slice::from_raw_parts(phase.failing_phase.data, phase.failing_phase.length)
            },
            b"fired"
        );
        let mut phase = std::mem::MaybeUninit::<TypeBridgeExecutionPhaseViewV1>::uninit();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_phase_get_v1(
                    &diagnostics,
                    0,
                    0,
                    2,
                    phase.as_mut_ptr(),
                )
            },
            TypeBridgeStatus::InvalidArgument
        );
        let stamps = diagnostics.items[0].details[0]
            .timeline
            .as_ref()
            .unwrap()
            .stamps();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_timeline_get_v1(
                    &diagnostics,
                    0,
                    0,
                    stamps.as_ptr().cast_mut().cast(),
                )
            },
            TypeBridgeStatus::InvalidArgument
        );
    }

    #[test]
    fn diagnostic_readers_preflight_the_complete_borrowed_graph_before_writes() {
        let mut diagnostics = fixture();

        // An output whose start is inside the opaque owner is rejected even
        // when its tail extends beyond the owner allocation.
        let outer_alias = unsafe { diagnostics.cast::<u8>().add(1).cast::<usize>() };
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_count(diagnostics, outer_alias) },
            TypeBridgeStatus::InvalidArgument,
        );

        let mut count = usize::MAX;
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_count(diagnostics, &mut count) },
            TypeBridgeStatus::Ok,
        );
        assert_eq!(count, 1);

        let mut diagnostic = empty_diagnostic_view();
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &mut diagnostic) },
            TypeBridgeStatus::Ok,
        );
        let code_alias = unsafe {
            diagnostic
                .code
                .data
                .add(1)
                .cast_mut()
                .cast::<TypeBridgeExecutionDiagnosticViewV1>()
        };
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_get_v1(diagnostics, 0, code_alias) },
            TypeBridgeStatus::InvalidArgument,
        );

        let message_tail_alias = unsafe {
            diagnostic
                .message
                .data
                .add(diagnostic.message.length - 1)
                .cast_mut()
                .cast::<TypeBridgeExecutionDiagnosticPathViewV1>()
        };
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_path_get_v1(diagnostics, 0, 0, message_tail_alias)
            },
            TypeBridgeStatus::InvalidArgument,
        );

        let mut path = empty_path_view();
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_path_get_v1(diagnostics, 0, 0, &mut path) },
            TypeBridgeStatus::Ok,
        );
        let path_text_alias = unsafe {
            path.primary
                .data
                .add(1)
                .cast_mut()
                .cast::<TypeBridgeExecutionDiagnosticDetailViewV1>()
        };
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_get_v1(diagnostics, 0, 0, path_text_alias)
            },
            TypeBridgeStatus::InvalidArgument,
        );

        let mut signed_detail = empty_detail_view();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_get_v1(
                    diagnostics,
                    0,
                    0,
                    &mut signed_detail,
                )
            },
            TypeBridgeStatus::Ok,
        );
        assert_eq!(
            signed_detail.kind,
            TypeBridgeExecutionDiagnosticDetailKind::Signed
        );
        let signed_key_alias = unsafe { signed_detail.key.data.add(1).cast_mut().cast::<i64>() };
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_signed(diagnostics, 0, 0, signed_key_alias)
            },
            TypeBridgeStatus::InvalidArgument,
        );

        let mut signed = i64::MAX;
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_signed(diagnostics, 0, 0, &mut signed)
            },
            TypeBridgeStatus::Ok,
        );
        assert_eq!(signed, -17);

        let mut list_item = empty_view();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_list_get(
                    diagnostics,
                    0,
                    1,
                    0,
                    &mut list_item,
                )
            },
            TypeBridgeStatus::Ok,
        );
        let list_count_alias = unsafe { list_item.data.add(1).cast_mut().cast::<usize>() };
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_list_count(
                    diagnostics,
                    0,
                    1,
                    list_count_alias,
                )
            },
            TypeBridgeStatus::InvalidArgument,
        );
        let list_view_alias = unsafe {
            list_item
                .data
                .add(list_item.length - 1)
                .cast_mut()
                .cast::<TypeBridgeByteView>()
        };
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_list_get(
                    diagnostics,
                    0,
                    1,
                    1,
                    list_view_alias,
                )
            },
            TypeBridgeStatus::InvalidArgument,
        );

        // All views and the owner remain intact and reusable after every
        // hostile overlap, including list storage reached through a child view.
        let mut list_count = usize::MAX;
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_list_count(
                    diagnostics,
                    0,
                    1,
                    &mut list_count,
                )
            },
            TypeBridgeStatus::Ok,
        );
        assert_eq!(list_count, 2);
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_list_get(
                    diagnostics,
                    0,
                    1,
                    1,
                    &mut list_item,
                )
            },
            TypeBridgeStatus::Ok,
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts(list_item.data, list_item.length) },
            b"second_binding_identity",
        );
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_close(&mut diagnostics) },
            TypeBridgeStatus::Ok,
        );
        assert!(diagnostics.is_null());
    }

    #[test]
    fn additive_acceptance_path_and_detail_numeric_values_are_frozen() {
        assert_eq!(TypeBridgeExecutionDiagnosticPathKind::Argument as i32, 1);
        assert_eq!(TypeBridgeExecutionDiagnosticPathKind::Role as i32, 5);
        assert_eq!(
            TypeBridgeExecutionDiagnosticPathKind::QueryRequest as i32,
            6
        );
        assert_eq!(
            TypeBridgeExecutionDiagnosticPathKind::QueryOutputName as i32,
            18
        );
        assert_eq!(
            TypeBridgeExecutionDiagnosticPathKind::ContractField as i32,
            19
        );
        assert_eq!(
            TypeBridgeExecutionDiagnosticPathKind::ContractIdentity as i32,
            20
        );
        assert_eq!(TypeBridgeExecutionDiagnosticPathKind::Unknown as i32, 255);
        assert_eq!(TypeBridgeExecutionDiagnosticDetailKind::Boolean as i32, 1);
        assert_eq!(
            TypeBridgeExecutionDiagnosticDetailKind::CommitOutcome as i32,
            11
        );
        assert_eq!(TypeBridgeExecutionDiagnosticDetailKind::Text as i32, 12);
        assert_eq!(TypeBridgeExecutionDiagnosticDetailKind::Signed as i32, 13);
        assert_eq!(TypeBridgeExecutionDiagnosticDetailKind::TextList as i32, 14);
        assert_eq!(TypeBridgeExecutionDiagnosticDetailKind::Unknown as i32, 255);
    }
}

#[cfg(test)]
mod typed_failure_status_tests {
    use super::*;
    use type_bridge_contract::error_code::ErrorCode;
    use type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome;
    #[test]
    fn commit_status_uses_typed_outcome_instead_of_code_spelling() {
        let unknown = SdkExecutionDiagnostic::commit_failure(SdkCommitFailureOutcome::Unknown);
        assert_eq!(status_for(&unknown), TypeBridgeStatus::CommitOutcomeUnknown);
        let spelling_only = SdkExecutionDiagnostic::new(
            type_bridge_contract::error_code::ErrorCode::COMMIT_OUTCOME_UNKNOWN,
            type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage::new(
                "Transaction state invalid",
            )
            .unwrap(),
        );
        assert_eq!(
            status_for(&spelling_only),
            TypeBridgeStatus::ExecutionFailed
        );
        let aborted =
            SdkExecutionDiagnostic::commit_failure(SdkCommitFailureOutcome::DefinitelyAborted);
        assert_eq!(status_for(&aborted), TypeBridgeStatus::CommitRejected);
        use type_bridge_contract::failure::{Code, Failure, LockKind, Phase, Reason};
        let rejected = |phase, reason| {
            status_for(&SdkExecutionDiagnostic::from_failure(
                &Failure::Rejected {
                    phase,
                    reason,
                    op_index: None,
                },
                Default::default(),
            ))
        };
        let conflict = || Reason::Conflict {
            lock: LockKind::Exclusive,
        };
        assert_eq!(
            rejected(Phase::Commit, conflict()),
            TypeBridgeStatus::CommitConflict
        );
        assert_eq!(
            rejected(Phase::Commit, Reason::Unique),
            TypeBridgeStatus::CommitRejected
        );
        // A query-phase rejection is not a commit failure.
        assert_eq!(
            rejected(Phase::Query, conflict()),
            TypeBridgeStatus::ExecutionFailed
        );
        assert_eq!(
            status_for(&SdkExecutionDiagnostic::from_failure(
                &Failure::Indeterminate {
                    code: Code::new("STC5")
                },
                Default::default()
            )),
            TypeBridgeStatus::CommitOutcomeUnknown
        );
    }

    #[test]
    fn reviewed_codes_return_their_category_status() {
        use type_bridge_contract::error_code::ErrorCode;
        for (code, status) in [
            (
                ErrorCode::REACHABLE_DEPTH_LIMIT,
                TypeBridgeStatus::ResourceLimit,
            ),
            (
                ErrorCode::MANAGER_BATCH_LIMIT,
                TypeBridgeStatus::ResourceLimit,
            ),
            (
                ErrorCode::QUERY_STAGE_HYDRATION_ANSWER,
                TypeBridgeStatus::ExecutionFailed,
            ),
            (
                ErrorCode::UNKNOWN_CONCRETE_TYPE,
                TypeBridgeStatus::ExecutionFailed,
            ),
            (
                ErrorCode::SCHEMA_LOWERING_REQUIRES_ASSERTION,
                TypeBridgeStatus::InvalidArgument,
            ),
        ] {
            assert_eq!(
                status_for(&SdkExecutionDiagnostic::from_code(code)),
                status,
                "{code}"
            );
        }
    }

    #[test]
    fn categories_come_from_the_code_table_without_a_query_category_detail() {
        use type_bridge_contract::error_code::ErrorCode;
        // The code's table category reaches C as the view category, never
        // as a detail; the status follows from the category.
        for (diagnostic, category, status) in [
            (
                SdkExecutionDiagnostic::from_code(ErrorCode::QUERY_PLAN_DURATION_RANGE),
                TypeBridgeExecutionDiagnosticCategory::InvalidPlan,
                TypeBridgeStatus::InvalidArgument,
            ),
            (
                SdkExecutionDiagnostic::from_code(ErrorCode::NOT_UNIQUE),
                TypeBridgeExecutionDiagnosticCategory::Cardinality,
                TypeBridgeStatus::InvalidArgument,
            ),
            (
                SdkExecutionDiagnostic::stale_schema(),
                TypeBridgeExecutionDiagnosticCategory::StaleSchema,
                TypeBridgeStatus::ExecutionFailed,
            ),
        ] {
            assert_eq!(status_for(&diagnostic), status);
            let mut handle =
                Box::into_raw(Box::new(execution_diagnostics_handle(vec![diagnostic])));
            let mut view = empty_diagnostic_view();
            // SAFETY: a live handle and one writable view.
            assert_eq!(
                unsafe { type_bridge_execution_diagnostics_get_v1(handle, 0, &mut view) },
                TypeBridgeStatus::Ok
            );
            assert_eq!(view.category, category);
            assert_eq!(view.detail_count, 0);
            // SAFETY: return the unique diagnostics owner.
            assert_eq!(
                unsafe { type_bridge_execution_diagnostics_close(&mut handle) },
                TypeBridgeStatus::Ok
            );
        }
        assert_eq!(
            TypeBridgeExecutionDiagnosticCategory::InvalidContract as i32,
            9
        );
        assert_eq!(
            TypeBridgeExecutionDiagnosticCategory::ResultDecode as i32,
            13
        );
    }

    #[test]
    fn a_stored_value_refusal_reports_its_rule_as_a_text_detail() {
        use type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage;
        let stored = SdkExecutionDiagnostic::new(
            ErrorCode::REGEX_CONSTRAINT_VIOLATION,
            SdkDiagnosticMessage::new(
                "The canonical scalar violates a projected regular expression",
            )
            .unwrap(),
        )
        .stored_value();
        assert_eq!(status_for(&stored), TypeBridgeStatus::ExecutionFailed);
        let mut handle = Box::into_raw(Box::new(execution_diagnostics_handle(vec![stored])));
        let mut view = empty_diagnostic_view();
        let mut detail = empty_detail_view();
        // SAFETY: a live handle and writable views; borrowed bytes are read
        // before the handle closes.
        unsafe {
            assert_eq!(
                type_bridge_execution_diagnostics_get_v1(handle, 0, &mut view),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                view.category,
                TypeBridgeExecutionDiagnosticCategory::Integrity
            );
            assert_eq!(
                std::slice::from_raw_parts(view.code.data, view.code.length),
                b"stored_value_constraint_violation"
            );
            assert_eq!(view.detail_count, 1);
            assert_eq!(
                type_bridge_execution_diagnostics_detail_get_v1(handle, 0, 0, &mut detail),
                TypeBridgeStatus::Ok
            );
            assert_eq!(detail.kind, TypeBridgeExecutionDiagnosticDetailKind::Text);
            assert_eq!(
                std::slice::from_raw_parts(detail.key.data, detail.key.length),
                b"rule"
            );
            assert_eq!(
                std::slice::from_raw_parts(detail.primary.data, detail.primary.length),
                b"regex_constraint_violation"
            );
            assert_eq!(
                type_bridge_execution_diagnostics_close(&mut handle),
                TypeBridgeStatus::Ok
            );
        }
    }

    fn failure_view(diagnostic: SdkExecutionDiagnostic) -> TypeBridgeExecutionFailureV1 {
        let handle = execution_diagnostics_handle(vec![diagnostic]);
        let mut view = std::mem::MaybeUninit::<TypeBridgeExecutionFailureV1>::uninit();
        // SAFETY: a live handle and one writable view.
        let status = unsafe {
            type_bridge_execution_diagnostics_failure_get_v1(&handle, 0, view.as_mut_ptr())
        };
        assert_eq!(status, TypeBridgeStatus::Ok);
        // SAFETY: the accessor initialized the view; its code view borrows
        // `handle`, so it is copied out before the handle drops.
        let mut view = unsafe { view.assume_init() };
        if view.code.length != 0 {
            // SAFETY: the view borrows the live handle.
            let code = unsafe { std::slice::from_raw_parts(view.code.data, view.code.length) };
            assert!(code.is_ascii());
        }
        view.code = empty_view();
        view
    }

    #[test]
    fn typed_failure_fields_reach_the_1_7_accessor() {
        use type_bridge_contract::failure::{AnnotationKind, Failure, LockKind, Phase, Reason};
        let conflict = Failure::Rejected {
            phase: Phase::Commit,
            reason: Reason::Conflict {
                lock: LockKind::RequireDeletedKey,
            },
            op_index: Some(3),
        };
        let view = failure_view(SdkExecutionDiagnostic::from_failure(
            &conflict,
            Default::default(),
        ));
        assert_eq!(
            usize::try_from(view.struct_size).unwrap(),
            size_of::<TypeBridgeExecutionFailureV1>()
        );
        assert_eq!(
            (view.outcome, view.phase, view.reason, view.lock_kind),
            (1, 2, 1, 2)
        );
        assert_eq!(
            (view.retry_safe, view.has_op_index, view.op_index),
            (1, 1, 3)
        );

        let constraint = Failure::Rejected {
            phase: Phase::Query,
            reason: Reason::Constraint {
                annotation: AnnotationKind::Range,
            },
            op_index: None,
        };
        let view = failure_view(SdkExecutionDiagnostic::from_failure(
            &constraint,
            Default::default(),
        ));
        assert_eq!(
            (view.outcome, view.phase, view.reason, view.annotation),
            (1, 1, 4, 3)
        );
        assert_eq!((view.lock_kind, view.has_op_index), (0, 0));

        let unknown = Failure::Indeterminate { code: None };
        let view = failure_view(SdkExecutionDiagnostic::from_failure(
            &unknown,
            Default::default(),
        ));
        assert_eq!((view.outcome, view.phase, view.retry_safe), (2, 2, 0));

        // No typed failure: NONE and zero fields.
        let view = failure_view(SdkExecutionDiagnostic::internal_failure());
        assert_eq!(
            (
                view.outcome,
                view.reason,
                view.retry_safe,
                view.has_op_index
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn typed_failure_code_and_hostile_outputs() {
        use type_bridge_contract::failure::{Failure, LockKind, Phase, Reason};
        let handle = execution_diagnostics_handle(vec![SdkExecutionDiagnostic::from_failure(
            &Failure::Rejected {
                phase: Phase::Commit,
                reason: Reason::Conflict {
                    lock: LockKind::Exclusive,
                },
                op_index: None,
            },
            Default::default(),
        )]);
        let mut view = std::mem::MaybeUninit::<TypeBridgeExecutionFailureV1>::uninit();
        // SAFETY: a live handle and one writable view.
        unsafe {
            assert_eq!(
                type_bridge_execution_diagnostics_failure_get_v1(&handle, 0, view.as_mut_ptr()),
                TypeBridgeStatus::Ok
            );
            let view = view.assume_init();
            let code = std::slice::from_raw_parts(view.code.data, view.code.length);
            assert_eq!(code, b"STC2");
            // An out-of-range index and a null handle or output.
            let mut other = std::mem::MaybeUninit::<TypeBridgeExecutionFailureV1>::uninit();
            assert_eq!(
                type_bridge_execution_diagnostics_failure_get_v1(&handle, 1, other.as_mut_ptr()),
                TypeBridgeStatus::InvalidArgument
            );
            assert_eq!(other.assume_init().outcome, 0);
            assert_eq!(
                type_bridge_execution_diagnostics_failure_get_v1(
                    ptr::null(),
                    0,
                    other.as_mut_ptr()
                ),
                TypeBridgeStatus::InvalidArgument
            );
            assert_eq!(
                type_bridge_execution_diagnostics_failure_get_v1(&handle, 0, ptr::null_mut()),
                TypeBridgeStatus::InvalidArgument
            );
            // An output overlapping the handle is rejected before any write.
            let alias = (&raw const handle)
                .cast_mut()
                .cast::<TypeBridgeExecutionFailureV1>();
            assert_eq!(
                type_bridge_execution_diagnostics_failure_get_v1(&handle, 0, alias),
                TypeBridgeStatus::InvalidArgument
            );
        }
    }

    /// The C header pins this layout with static assertions.
    #[test]
    fn typed_failure_view_layout_is_frozen() {
        use std::mem::{align_of, offset_of};
        assert_eq!(size_of::<TypeBridgeExecutionFailureV1>(), 80);
        assert_eq!(align_of::<TypeBridgeExecutionFailureV1>(), 8);
        assert_eq!(offset_of!(TypeBridgeExecutionFailureV1, retry_safe), 24);
        assert_eq!(offset_of!(TypeBridgeExecutionFailureV1, has_op_index), 25);
        assert_eq!(offset_of!(TypeBridgeExecutionFailureV1, op_index), 28);
        assert_eq!(offset_of!(TypeBridgeExecutionFailureV1, code), 32);
        assert_eq!(offset_of!(TypeBridgeExecutionFailureV1, reserved), 48);
    }

    /// Path count and detail keys as an ABI 1.6 consumer reads them.
    fn c_shape(diagnostic: SdkExecutionDiagnostic) -> (usize, Vec<String>) {
        let mut handle = Box::into_raw(Box::new(execution_diagnostics_handle(vec![diagnostic])));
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
        assert_eq!(
            unsafe { type_bridge_execution_diagnostics_close(&mut handle) },
            TypeBridgeStatus::Ok
        );
        (view.path_count, keys)
    }

    #[test]
    fn typed_failures_keep_the_released_abi_1_6_detail_set() {
        use type_bridge_contract::failure::{
            AnnotationKind, Code, Failure, LockKind, Phase, Reason,
        };
        use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;

        let reasons = || {
            [
                Reason::Conflict {
                    lock: LockKind::Exclusive,
                },
                Reason::Cardinality,
                Reason::Unique,
                Reason::Constraint {
                    annotation: AnnotationKind::Range,
                },
                Reason::Other {
                    code: Code::new("DVL1").unwrap(),
                },
            ]
        };
        let mut cases = Vec::new();
        for reason in reasons() {
            // ORM query lowering: the released provider write diagnostic
            // gains the typed failure.
            let failure = Failure::Rejected {
                phase: Phase::Query,
                reason,
                op_index: None,
            };
            cases.push((
                SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write),
                SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write)
                    .with_failure(&failure, Default::default()),
            ));
        }
        for reason in reasons() {
            let failure = Failure::Rejected {
                phase: Phase::Commit,
                reason,
                op_index: None,
            };
            cases.push((
                SdkExecutionDiagnostic::commit_failure(SdkCommitFailureOutcome::DefinitelyAborted),
                SdkExecutionDiagnostic::from_failure(&failure, Default::default()),
            ));
        }
        cases.push((
            SdkExecutionDiagnostic::commit_failure(SdkCommitFailureOutcome::Unknown),
            SdkExecutionDiagnostic::from_failure(
                &Failure::Indeterminate {
                    code: Code::new("STC5"),
                },
                Default::default(),
            ),
        ));

        for (released, typed) in cases {
            // Other bindings still see the additive typed details.
            assert!(typed.failure().is_some());
            assert!(typed.details().len() > released.details().len());
            // The typed failure tells a conflict apart from other rejections.
            let status = match status_for(&released) {
                TypeBridgeStatus::CommitRejected
                    if typed.commit_failure_kind() == Some(CommitFailure::Conflict) =>
                {
                    TypeBridgeStatus::CommitConflict
                }
                status => status,
            };
            assert_eq!(status_for(&typed), status);
            assert_eq!(c_shape(typed), c_shape(released));
        }
        assert_eq!(
            c_shape(
                SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write).with_failure(
                    &Failure::Rejected {
                        phase: Phase::Query,
                        reason: Reason::Unique,
                        op_index: None,
                    },
                    Default::default()
                )
            ),
            (0, vec!["operation".to_owned()])
        );
        // Given a code by both writers, a diagnostic keeps the failure's as
        // one detail, which stays out of the 1.6 view.
        assert_eq!(
            c_shape(
                SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write)
                    .with_provider_code(&Code::new("CNT9").unwrap())
                    .with_failure(
                        &Failure::Rejected {
                            phase: Phase::Query,
                            reason: Reason::Unique,
                            op_index: None,
                        },
                        Default::default()
                    )
            ),
            (0, vec!["operation".to_owned()])
        );
        // A refusal outside a transaction outcome keeps TypeDB's code as
        // text detail `provider_code`, the name raw and typed failures use.
        // With no typed failure to read it from, the 1.6 view releases it.
        assert_eq!(
            c_shape(
                SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write)
                    .with_provider_code(&Code::new("DBD2").unwrap())
            ),
            (0, vec!["operation".to_owned(), "provider_code".to_owned()])
        );
        let owned = OwnedDiagnostic::from(
            SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write)
                .with_provider_code(&Code::new("DBD2").unwrap()),
        );
        let detail = owned
            .details
            .iter()
            .find(|detail| detail.key == b"provider_code")
            .unwrap();
        assert_eq!(detail.kind, TypeBridgeExecutionDiagnosticDetailKind::Text);
        assert_eq!(detail.text[0], b"DBD2");
    }
}

#[cfg(test)]
#[path = "../../../../tests/support/typed_failure_live.rs"]
mod typed_failure_live;
#[cfg(test)]
#[tokio::test]
#[ignore = "requires an owned TypeDB 3.16 container and failure-smoke environment"]
async fn live_provider_failures_reach_c_status() {
    for (case, error) in typed_failure_live::observations("tb_failure_c").await {
        let diagnostic = typed_failure_live::diagnostic(error);
        let expected = match (case, diagnostic.failure()) {
            ("paused", _) => TypeBridgeStatus::CommitOutcomeUnknown,
            ("stc2", _) => TypeBridgeStatus::CommitConflict,
            (
                _,
                Some(Failure::Rejected {
                    phase: Phase::Commit,
                    ..
                }),
            ) => TypeBridgeStatus::CommitRejected,
            _ => TypeBridgeStatus::ExecutionFailed,
        };
        assert_eq!(status_for(&diagnostic), expected);
        assert!(!format!("{diagnostic} {diagnostic:?}").contains("SECRET_SENTINEL"));
        println!(
            "{case}: {expected:?} {}",
            diagnostic.failure().unwrap().host_json()
        );
    }
}
