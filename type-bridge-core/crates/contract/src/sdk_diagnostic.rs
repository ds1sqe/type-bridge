//! Versioned in-memory diagnostics for binding-neutral SDK execution.
//!
//! This module is deliberately separate from [`crate::diagnostic`]. The
//! existing diagnostic is part of canonical contract wires; an SDK execution
//! diagnostic is an in-memory engine value. It has no wire decoder. Hosts
//! receive it in one JSON form,
//! [`SdkDiagnosticJson`](crate::sdk_diagnostic::SdkDiagnosticJson), which every
//! binding that reports a diagnostic as data uses unchanged; the C ABI copies the
//! same values into typed accessors.
//!
//! Dynamic provider messages, credentials, endpoint or custom-root paths,
//! query values, and internal backtraces have no representation here. Stable
//! messages borrow implementation-owned static text. Codes and names are
//! bounded owned identifiers so canonical typed-query fields can cross this
//! seam without leaking storage or accepting free-form provider text. Dynamic
//! context remains limited to the closed typed detail vocabulary.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};

use crate::capability::CapabilityId;
use crate::diagnostic::Diagnostic;
use crate::error_code::{CommitFailure, ErrorCategory, ErrorCode};
use crate::fingerprint::Fingerprint;
use crate::id::{RoleId, TypeId};
use crate::schema::OwnsFactId;
use crate::value::ValueTypeTag;

/// Maximum bytes in one stable execution-diagnostic code.
pub const MAX_SDK_DIAGNOSTIC_CODE_BYTES: usize = 128;
/// Maximum UTF-8 bytes in one stable execution-diagnostic message.
pub const MAX_SDK_DIAGNOSTIC_MESSAGE_BYTES: usize = 512;
/// Maximum bytes in one stable path name or detail key.
pub const MAX_SDK_DIAGNOSTIC_NAME_BYTES: usize = 128;
/// Maximum typed path segments in one execution diagnostic.
pub const MAX_SDK_DIAGNOSTIC_PATH_SEGMENTS: usize = 32;
/// Maximum typed details in one execution diagnostic.
pub const MAX_SDK_DIAGNOSTIC_DETAILS: usize = 32;
/// Maximum UTF-8 bytes in one query-owned diagnostic identity.
pub const MAX_SDK_QUERY_DIAGNOSTIC_IDENTITY_BYTES: usize = 512;
/// Maximum identities in one query diagnostic list detail.
pub const MAX_SDK_QUERY_DIAGNOSTIC_IDENTITY_LIST: usize = 32;

/// The version of the in-memory SDK execution-diagnostic contract.
///
/// The numeric value is projected explicitly by each binding. It is not a
/// Rust layout or a serialization discriminant.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SdkDiagnosticVersion(u16);

impl SdkDiagnosticVersion {
    /// The first SDK execution-diagnostic contract.
    pub const V1: Self = Self(1);
    /// The version produced by constructors in this module.
    pub const CURRENT: Self = Self::V1;

    /// Return the stable positive version number.
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// Stable binding-neutral SDK execution failure categories.
///
/// This is a new, forward-extensible category vocabulary. It intentionally
/// does not add variants to the released [`crate::diagnostic::DiagnosticCategory`].
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum SdkDiagnosticCategory {
    /// Caller input does not satisfy the generated SDK contract.
    InvalidInput,
    /// The selected runtime or provider cannot execute a required capability.
    UnsupportedCapability,
    /// A configured or implementation-defined resource ceiling was exceeded.
    ResourceLimit,
    /// Schema, projection, database, request, or result identity did not match.
    Integrity,
    /// The database provider could not complete an operation.
    Provider,
    /// Transaction lifecycle or commit certainty prevents a successful result.
    Transaction,
    /// The operation was cancelled before or during execution.
    Cancelled,
    /// TypeBridge failed internally without exposing implementation state.
    Internal,
}

impl SdkDiagnosticCategory {
    /// Return the stable language-neutral category spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::UnsupportedCapability => "unsupported_capability",
            Self::ResourceLimit => "resource_limit",
            Self::Integrity => "integrity",
            Self::Provider => "provider",
            Self::Transaction => "transaction",
            Self::Cancelled => "cancelled",
            Self::Internal => "internal",
        }
    }
}

impl fmt::Display for SdkDiagnosticCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Why an SDK diagnostic component or bounded collection was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SdkDiagnosticBuildError {
    /// A code was not canonical lowercase snake case or exceeded its ceiling.
    InvalidCode,
    /// A message was empty, oversized, multiline, path-like, or not trimmed.
    InvalidMessage,
    /// A path name or detail key was not canonical lowercase snake case.
    InvalidName,
    /// The typed path exceeded [`MAX_SDK_DIAGNOSTIC_PATH_SEGMENTS`].
    PathLimitExceeded,
    /// The detail map exceeded [`MAX_SDK_DIAGNOSTIC_DETAILS`].
    DetailLimitExceeded,
    /// The same stable detail key was attached more than once.
    DuplicateDetail,
}

impl fmt::Display for SdkDiagnosticBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidCode => {
                "SDK diagnostic code must be bounded canonical lowercase snake case"
            }
            Self::InvalidMessage => {
                "SDK diagnostic message must be bounded, trimmed, single-line, and path-free static text"
            }
            Self::InvalidName => {
                "SDK diagnostic name must be bounded canonical lowercase snake case"
            }
            Self::PathLimitExceeded => "SDK diagnostic path exceeds its segment ceiling",
            Self::DetailLimitExceeded => "SDK diagnostic details exceed their entry ceiling",
            Self::DuplicateDetail => "SDK diagnostic detail key is duplicated",
        };
        formatter.write_str(message)
    }
}

impl Error for SdkDiagnosticBuildError {}

/// A validated stable machine-readable execution-diagnostic code.
///
/// Codes are bounded canonical identifiers. Lowering code must still admit
/// only engine-owned stable codes, never provider messages or query values.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SdkDiagnosticCode(String);

impl SdkDiagnosticCode {
    /// Validate one implementation-owned code.
    pub fn new(value: impl Into<String>) -> Result<Self, SdkDiagnosticBuildError> {
        let value = value.into();
        if is_canonical_snake_name(&value, MAX_SDK_DIAGNOSTIC_CODE_BYTES) {
            Ok(Self(value))
        } else {
            Err(SdkDiagnosticBuildError::InvalidCode)
        }
    }

    /// Return the stable code spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SdkDiagnosticCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A validated stable human-readable execution-diagnostic message.
///
/// The message is implementation-owned static text, not a formatting target.
/// Runtime context belongs only in [`SdkDiagnosticDetailValue`]. Path
/// separators and control characters are rejected so an endpoint, custom-root
/// path, or backtrace cannot be copied into this field.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SdkDiagnosticMessage(&'static str);

impl SdkDiagnosticMessage {
    /// Validate one implementation-owned message.
    pub fn new(value: &'static str) -> Result<Self, SdkDiagnosticBuildError> {
        let valid = !value.is_empty()
            && value.len() <= MAX_SDK_DIAGNOSTIC_MESSAGE_BYTES
            && value.trim() == value
            && !value
                .chars()
                .any(|character| character.is_control() || matches!(character, '/' | '\\'));
        if valid {
            Ok(Self(value))
        } else {
            Err(SdkDiagnosticBuildError::InvalidMessage)
        }
    }

    /// Return the stable message text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for SdkDiagnosticMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A validated stable argument name or detail key.
///
/// Names are bounded canonical identifiers. Dynamic schema identities use the
/// typed path and detail variants instead of being flattened into names.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SdkDiagnosticName(String);

impl SdkDiagnosticName {
    /// Validate one implementation-owned name.
    pub fn new(value: impl Into<String>) -> Result<Self, SdkDiagnosticBuildError> {
        let value = value.into();
        if is_canonical_snake_name(&value, MAX_SDK_DIAGNOSTIC_NAME_BYTES) {
            Ok(Self(value))
        } else {
            Err(SdkDiagnosticBuildError::InvalidName)
        }
    }

    /// Return the stable name spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SdkDiagnosticName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A bounded query-owned identity retained by a structured SDK diagnostic.
///
/// This is not a free-text diagnostic channel. The constructor accepts only a
/// single-line, whitespace-free identifier shape and rejects path separators,
/// control characters, and unbounded text. Query lowering additionally admits
/// identities only for closed, case-specific detail keys.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SdkQueryDiagnosticIdentity(String);

impl SdkQueryDiagnosticIdentity {
    /// Validate one bounded query identity.
    pub fn new(value: impl Into<String>) -> Result<Self, SdkDiagnosticBuildError> {
        let value = value.into();
        let valid = !value.is_empty()
            && value.len() <= MAX_SDK_QUERY_DIAGNOSTIC_IDENTITY_BYTES
            && !value.chars().any(|character| {
                character.is_control()
                    || character.is_whitespace()
                    || matches!(character, '/' | '\\' | '@')
            });
        if valid {
            Ok(Self(value))
        } else {
            Err(SdkDiagnosticBuildError::InvalidName)
        }
    }

    /// Return the exact validated identity spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SdkQueryDiagnosticIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The exact canonical typed-query failure category retained inside an SDK
/// diagnostic whose outer category is binding-neutral.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum SdkQueryDiagnosticCategory {
    /// The immutable query plan is invalid.
    InvalidPlan,
    /// A terminal cardinality contract was not satisfied.
    Cardinality,
    /// The provider lacks a required query capability.
    UnsupportedCapability,
    /// Request-relevant schema changed after validation.
    StaleSchema,
    /// A query processing ceiling was crossed.
    ResourceLimit,
    /// Cooperative cancellation interrupted query processing.
    Cancelled,
    /// The provider failed before complete evidence was available.
    Provider,
    /// Provider evidence did not match the validated invocation.
    ResultDecode,
}

impl SdkQueryDiagnosticCategory {
    /// Return the canonical typed-query category spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPlan => "invalid_plan",
            Self::Cardinality => "cardinality",
            Self::UnsupportedCapability => "unsupported_capability",
            Self::StaleSchema => "stale_schema",
            Self::ResourceLimit => "resource_limit",
            Self::Cancelled => "cancelled",
            Self::Provider => "provider",
            Self::ResultDecode => "result_decode",
        }
    }
}

/// One closed structural location within a typed query request or result.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum SdkQueryDiagnosticPathKind {
    /// The request envelope.
    Request,
    /// The graph plan.
    Plan,
    /// The selected terminal operation.
    Operation,
    /// The predicate tree.
    Predicate,
    /// The declared output shape.
    Output,
    /// Provider solution or hydration evidence.
    ProviderEvidence,
    /// The validated result envelope.
    Result,
}

impl SdkQueryDiagnosticPathKind {
    /// Return the stable structural spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Plan => "plan",
            Self::Operation => "operation",
            Self::Predicate => "predicate",
            Self::Output => "output",
            Self::ProviderEvidence => "provider_evidence",
            Self::Result => "result",
        }
    }
}

fn is_canonical_snake_name(value: impl AsRef<str>, maximum_bytes: usize) -> bool {
    let value = value.as_ref();
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || bytes.len() > maximum_bytes
        || !bytes[0].is_ascii_lowercase()
        || !bytes[bytes.len() - 1].is_ascii_lowercase() && !bytes[bytes.len() - 1].is_ascii_digit()
    {
        return false;
    }

    let mut previous_was_underscore = false;
    for byte in bytes {
        if *byte == b'_' {
            if previous_was_underscore {
                return false;
            }
            previous_was_underscore = true;
        } else if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            previous_was_underscore = false;
        } else {
            return false;
        }
    }
    true
}

/// One typed location within an SDK operation input or projected model.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum SdkDiagnosticPathSegment {
    /// A stable SDK operation argument.
    Argument(SdkDiagnosticName),
    /// A zero-based item position in a bounded input collection.
    Index(u64),
    /// A canonical schema type identity.
    Type(TypeId),
    /// A canonical direct ownership-fact identity.
    Field(OwnsFactId),
    /// A canonical relation-qualified role identity.
    Role(RoleId),
    /// A structural typed-query request or result location.
    Query(SdkQueryDiagnosticPathKind),
    /// A plan-local typed-query binding ordinal.
    QueryBinding(u16),
    /// A descriptor-qualified, binding-facing typed-query field identity.
    QueryField {
        /// Kind-qualified registry descriptor identity.
        owner: SdkQueryDiagnosticIdentity,
        /// Binding-facing field name.
        name: SdkQueryDiagnosticIdentity,
    },
    /// A descriptor-qualified typed-query role identity.
    QueryRole {
        /// Kind-qualified registry descriptor identity.
        owner: SdkQueryDiagnosticIdentity,
        /// Binding-facing role name.
        name: SdkQueryDiagnosticIdentity,
    },
    /// A plan-local typed-query role-edge ordinal.
    QueryRoleEdge(u16),
    /// A zero-based positional typed-query output slot.
    QueryOutputSlot(u64),
    /// A declared generated typed-query output member.
    QueryOutputName(SdkQueryDiagnosticIdentity),
    /// An object field retained from one authenticated contract diagnostic.
    ContractField(SdkQueryDiagnosticIdentity),
    /// A typed identifier retained from one authenticated contract diagnostic.
    ContractIdentity(SdkQueryDiagnosticIdentity),
}

/// A provider operation class safe to expose across SDK boundaries.
///
/// Provider-specific error text, codes, endpoints, and query text are not
/// retained. Commit is intentionally absent: failed commits use
/// [`SdkCommitFailureOutcome`] so their durability certainty cannot be lost.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum SdkProviderOperation {
    /// Establish or verify a direct database connection.
    Connect,
    /// Read or install schema authority.
    Schema,
    /// Open a read transaction.
    OpenReadTransaction,
    /// Open a write transaction.
    OpenWriteTransaction,
    /// Execute a read operation.
    Read,
    /// Execute a write operation before commit.
    Write,
    /// Roll back a write transaction.
    Rollback,
    /// Close a provider-owned resource.
    Close,
}

impl SdkProviderOperation {
    /// Return the stable language-neutral operation spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Schema => "schema",
            Self::OpenReadTransaction => "open_read_transaction",
            Self::OpenWriteTransaction => "open_write_transaction",
            Self::Read => "read",
            Self::Write => "write",
            Self::Rollback => "rollback",
            Self::Close => "close",
        }
    }
}

/// Durability certainty for a failed transaction commit.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum SdkCommitFailureOutcome {
    /// The provider proves that the transaction did not commit.
    DefinitelyAborted,
    /// The provider cannot determine whether the transaction committed.
    Unknown,
}

impl SdkCommitFailureOutcome {
    /// Return the stable language-neutral outcome spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DefinitelyAborted => "definitely_aborted",
            Self::Unknown => "unknown",
        }
    }
}

/// One bounded typed SDK execution-diagnostic detail value.
///
/// There is deliberately no free-text or byte-string variant. Every dynamic
/// value is either a bounded canonical identity or a non-sensitive scalar
/// classification.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SdkDiagnosticDetailValue {
    /// One process clock and its bounded execution phase records.
    ExecutionTimeline(crate::execution_timeline::ExecutionTimeline),
    /// A boolean contract fact.
    Boolean(bool),
    /// A non-negative item or occurrence count.
    Count(u64),
    /// A non-negative byte count.
    ByteCount(u64),
    /// A canonical capability identity.
    Capability(CapabilityId),
    /// A canonical scalar-domain identity.
    ValueType(ValueTypeTag),
    /// A canonical schema type identity.
    Type(TypeId),
    /// A canonical direct ownership-fact identity.
    Field(OwnsFactId),
    /// A canonical relation-qualified role identity.
    Role(RoleId),
    /// A complete bounded, domain-separated fingerprint.
    Fingerprint(Fingerprint),
    /// A redacted provider operation classification.
    ProviderOperation(SdkProviderOperation),
    /// A classified failed-commit outcome.
    CommitOutcome(SdkCommitFailureOutcome),
    /// A signed bound or scalar diagnostic value.
    Signed(i64),
    /// The exact canonical typed-query category.
    QueryCategory(SdkQueryDiagnosticCategory),
    /// One bounded typed-query identity admitted for a closed detail key.
    QueryIdentity(SdkQueryDiagnosticIdentity),
    /// A bounded ordered list of typed-query identities.
    QueryIdentityList(Vec<SdkQueryDiagnosticIdentity>),
    /// An error code, such as the input rule a stored value broke.
    Code(SdkDiagnosticCode),
}

/// Raw presence of one binding-supplied projection-evidence slot.
///
/// This closed value records presence only. It does not parse evidence bytes,
/// infer package provenance, or classify arbitrary evidence collections.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum SdkProjectionEvidenceSlotPresence {
    /// The binding received no bytes for the required slot.
    Absent,
    /// The binding received one or more bytes for the slot.
    Present,
}

/// Schema context for a staged failure, supplied from the executing plan only.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct FailureContext {
    /// Possible owning type; never parsed from provider text.
    pub owner: Option<TypeId>,
    /// Possible ownership fact; never parsed from provider text.
    pub attribute: Option<OwnsFactId>,
}
impl FailureContext {
    /// Context naming the possible owning type and ownership fact.
    #[must_use]
    pub const fn new(owner: Option<TypeId>, attribute: Option<OwnsFactId>) -> Self {
        Self { owner, attribute }
    }
}

/// One stable, binding-neutral SDK execution failure.
///
/// This value is versioned but intentionally has no wire representation. A
/// binding must copy its accessor results into that binding's owned diagnostic
/// handle and must not expose this Rust layout.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SdkExecutionDiagnostic {
    failure: Option<Box<crate::failure::Failure>>,
    version: SdkDiagnosticVersion,
    category: SdkDiagnosticCategory,
    code: SdkDiagnosticCode,
    message: SdkDiagnosticMessage,
    path: Vec<SdkDiagnosticPathSegment>,
    details: BTreeMap<SdkDiagnosticName, SdkDiagnosticDetailValue>,
}

impl SdkExecutionDiagnostic {
    fn stable(
        category: SdkDiagnosticCategory,
        code: SdkDiagnosticCode,
        message: SdkDiagnosticMessage,
    ) -> Self {
        let message = crate::execution_limits::message(code.as_str())
            .and_then(|value| SdkDiagnosticMessage::new(value).ok())
            .unwrap_or(message);
        Self {
            failure: None,
            version: SdkDiagnosticVersion::CURRENT,
            category,
            code,
            message,
            path: Vec::new(),
            details: BTreeMap::new(),
        }
    }

    /// Construct a stable invalid-input diagnostic.
    #[must_use]
    pub fn invalid_input(code: SdkDiagnosticCode, message: SdkDiagnosticMessage) -> Self {
        Self::stable(SdkDiagnosticCategory::InvalidInput, code, message)
    }

    /// Construct a stable unsupported-capability diagnostic.
    #[must_use]
    pub fn unsupported_capability(code: SdkDiagnosticCode, message: SdkDiagnosticMessage) -> Self {
        Self::stable(SdkDiagnosticCategory::UnsupportedCapability, code, message)
    }

    /// Construct a stable resource-limit diagnostic.
    #[must_use]
    pub fn resource_limit(code: SdkDiagnosticCode, message: SdkDiagnosticMessage) -> Self {
        Self::stable(SdkDiagnosticCategory::ResourceLimit, code, message)
    }

    /// Construct a stable integrity diagnostic. A code the table files as
    /// input names a rule a stored value broke, so it becomes
    /// `stored_value_constraint_violation` with the code as detail `rule`
    /// (see [`Self::stored_value`]), whatever the call site passes.
    #[must_use]
    pub fn integrity(code: SdkDiagnosticCode, message: SdkDiagnosticMessage) -> Self {
        Self::stable(SdkDiagnosticCategory::Integrity, code, message).stored_value()
    }

    /// Construct the fixed generated-package projection-evidence diagnostic.
    ///
    /// Callers may append the exact rejected evidence index and validated
    /// evidence identity, plus closed typed count or provenance details. The
    /// root argument is fixed here so every binding exposes the same path.
    #[must_use]
    pub fn projection_evidence_mismatch() -> Self {
        Self::stable(
            SdkDiagnosticCategory::Integrity,
            static_code("projection_evidence_mismatch"),
            static_message(
                "Generated projection evidence does not match the verified schema package",
            ),
        )
        .try_at(SdkDiagnosticPathSegment::Argument(static_name(
            "projection_evidence",
        )))
        .expect("the fixed projection-evidence diagnostic path is bounded")
    }

    /// Construct the fixed diagnostic for one required projection-evidence
    /// identity that is absent from its expected position.
    ///
    /// The caller supplies a validated contract identity and whether the
    /// rejected package was foreign. The occurrence counts are fixed by the
    /// missing-evidence case: exactly one occurrence was expected and none was
    /// present. Other mismatch shapes must use
    /// [`Self::projection_evidence_mismatch`] and attach their own exact typed
    /// metadata rather than relabeling them as missing evidence.
    #[must_use]
    pub fn projection_evidence_missing(
        index: u64,
        identity: SdkQueryDiagnosticIdentity,
        foreign_package: bool,
    ) -> Self {
        Self::projection_evidence_mismatch()
            .try_at(SdkDiagnosticPathSegment::Index(index))
            .and_then(|diagnostic| {
                diagnostic.try_at(SdkDiagnosticPathSegment::ContractIdentity(identity))
            })
            .expect("the fixed missing-evidence diagnostic path is bounded")
            .with_static_detail(
                static_name("actual_occurrence_count"),
                SdkDiagnosticDetailValue::Count(0),
            )
            .with_static_detail(
                static_name("expected_occurrence_count"),
                SdkDiagnosticDetailValue::Count(1),
            )
            .with_static_detail(
                static_name("foreign_package"),
                SdkDiagnosticDetailValue::Boolean(foreign_package),
            )
    }

    /// Classify a rejected package by the raw presence of its detached
    /// semantic-schema-fingerprint evidence.
    ///
    /// The detached semantic fingerprint is the first item in the current
    /// generated-package admission evidence, so an absent slot has canonical
    /// index zero and identity `semantic_schema_fingerprint`. Absence alone
    /// never proves a foreign package. A present slot deliberately retains the
    /// generic mismatch because malformed, noncanonical, stale, forged, or
    /// otherwise conflicting bytes cannot honestly be narrowed by presence.
    #[must_use]
    pub fn classify_detached_semantic_schema_fingerprint_rejection(
        presence: SdkProjectionEvidenceSlotPresence,
    ) -> Self {
        match presence {
            SdkProjectionEvidenceSlotPresence::Absent => Self::projection_evidence_missing(
                0,
                SdkQueryDiagnosticIdentity::new("semantic_schema_fingerprint")
                    .expect("the fixed projection-evidence identity is canonical"),
                false,
            ),
            SdkProjectionEvidenceSlotPresence::Present => Self::projection_evidence_mismatch(),
        }
    }

    /// Construct the fixed generated-token package-brand diagnostic.
    ///
    /// Operation owners append the exact model, field, role, or query path at
    /// which a token from another installed package was rejected.
    #[must_use]
    pub fn generated_token_package_mismatch() -> Self {
        Self::stable(
            SdkDiagnosticCategory::Integrity,
            static_code("generated_token_package_mismatch"),
            static_message("The generated token belongs to a different installed schema package"),
        )
    }

    /// Construct a redacted provider diagnostic.
    ///
    /// The constructor accepts only a closed operation class. In particular,
    /// it cannot receive provider error text, credentials, endpoints, paths,
    /// query text, or query values.
    #[must_use]
    pub fn provider_failure(operation: SdkProviderOperation) -> Self {
        Self::stable(
            SdkDiagnosticCategory::Provider,
            static_code("provider_operation_failed"),
            static_message("The database provider could not complete the requested operation"),
        )
        .with_static_detail(
            static_name("operation"),
            SdkDiagnosticDetailValue::ProviderOperation(operation),
        )
    }

    /// Construct a classified, redacted commit-failure diagnostic.
    ///
    /// The exact provider message is deliberately discarded. An unknown
    /// outcome requires state reconciliation before any retry.
    #[must_use]
    pub fn commit_failure(outcome: SdkCommitFailureOutcome) -> Self {
        let (code, message) = match outcome {
            SdkCommitFailureOutcome::DefinitelyAborted => (
                "commit_definitely_aborted",
                "The provider proves that the transaction did not commit",
            ),
            SdkCommitFailureOutcome::Unknown => (
                "commit_outcome_unknown",
                "The transaction commit outcome is unknown and state must be reconciled before retry",
            ),
        };
        Self::stable(
            SdkDiagnosticCategory::Transaction,
            static_code(code),
            static_message(message),
        )
        .with_static_detail(
            static_name("commit_outcome"),
            SdkDiagnosticDetailValue::CommitOutcome(outcome),
        )
    }

    /// Construct the diagnostic for a provider that refused a query naming
    /// a type, role, attribute or function its schema lacks
    /// ([`crate::failure::Failure::names_unknown_schema`]).
    ///
    /// The query category and code are `stale_schema`: the caller's schema
    /// authority no longer describes the provider's schema.
    #[must_use]
    pub fn stale_schema() -> Self {
        Self::query_failure(
            SdkQueryDiagnosticCategory::StaleSchema,
            static_code("stale_schema"),
        )
    }

    /// Construct the released diagnostic for a typed provider failure.
    ///
    /// The code stays on the released vocabulary: an indeterminate commit is
    /// `commit_outcome_unknown`, a commit rejection `commit_definitely_aborted`
    /// and a query rejection `provider_operation_failed` for a `write`. The
    /// typed failure is added through [`Self::with_failure`].
    #[must_use]
    pub fn from_failure(failure: &crate::failure::Failure, context: FailureContext) -> Self {
        use crate::failure::{Failure, Phase};
        let released = match failure {
            _ if failure.names_unknown_schema() => Self::stale_schema(),
            Failure::Indeterminate { .. } => Self::commit_failure(SdkCommitFailureOutcome::Unknown),
            Failure::Rejected {
                phase: Phase::Commit,
                ..
            } => Self::commit_failure(SdkCommitFailureOutcome::DefinitelyAborted),
            Failure::Rejected {
                phase: Phase::Query,
                ..
            } => Self::provider_failure(SdkProviderOperation::Write),
        };
        released.with_failure(failure, context)
    }

    /// Attach a typed provider failure to a released diagnostic.
    ///
    /// Code, category, message and existing details are kept. The additive
    /// details are `retry_safe`, `phase`, `code` (provider code), `rejection`
    /// (reason), `lock_kind` and `annotation`; the staged index and schema
    /// context extend the path. [`Self::failure_from_host_json`] reads them
    /// back.
    #[must_use]
    pub fn with_failure(
        mut self,
        failure: &crate::failure::Failure,
        context: FailureContext,
    ) -> Self {
        use crate::failure::Failure;
        self.failure = Some(Box::new(failure.clone()));
        let mut diagnostic = self.with_static_detail(
            static_name(FAILURE_RETRY_SAFE_DETAIL),
            SdkDiagnosticDetailValue::Boolean(failure.retry_safe()),
        );
        let host = failure.host_json();
        for (key, name) in FAILURE_IDENTITY_DETAILS {
            if let Some(value) = host[key].as_str() {
                diagnostic = diagnostic.with_static_detail(
                    static_name(name),
                    SdkDiagnosticDetailValue::QueryIdentity(
                        SdkQueryDiagnosticIdentity::new(value)
                            .expect("closed failure vocabulary is a bounded identity"),
                    ),
                );
            }
        }
        if let Failure::Rejected {
            op_index: Some(index),
            ..
        } = failure
        {
            diagnostic
                .path
                .push(SdkDiagnosticPathSegment::Index(u64::from(*index)));
        }
        if let Some(owner) = context.owner {
            diagnostic.path.push(SdkDiagnosticPathSegment::Type(owner));
        }
        if let Some(field) = context.attribute {
            diagnostic.path.push(SdkDiagnosticPathSegment::Field(field));
        }
        diagnostic
    }

    /// The typed failure a diagnostic's host form carries in the details
    /// [`Self::with_failure`] adds, with the staged index from its path.
    ///
    /// This is how a signed remote reply keeps the failure the server
    /// classified: `None` unless the details name a complete, consistent
    /// failure ([`crate::failure::Failure::from_host_json`]).
    #[must_use]
    pub fn failure_from_host_json(
        diagnostic: &serde_json::Value,
    ) -> Option<crate::failure::Failure> {
        let details = diagnostic.get("details")?;
        let detail = |name: &str, kind: &str| {
            let value = details.get(name)?;
            (value.get("kind")?.as_str()? == kind).then(|| value.get("value").cloned())?
        };
        let mut host = serde_json::Map::new();
        host.insert(
            "retry_safe".into(),
            detail(FAILURE_RETRY_SAFE_DETAIL, "boolean")?,
        );
        for (key, name) in FAILURE_IDENTITY_DETAILS {
            if details.get(name).is_some() {
                host.insert(key.into(), detail(name, "query_identity")?);
            }
        }
        let index = diagnostic
            .get("path")
            .and_then(serde_json::Value::as_array)
            .and_then(|path| {
                path.iter().find_map(|segment| {
                    (segment.get("kind")?.as_str()? == "index")
                        .then(|| segment.get("value").cloned())?
                })
            });
        if let Some(index) = index {
            host.insert("op_index".into(), index);
        }
        crate::failure::Failure::from_host_json(&serde_json::Value::Object(host))
    }

    /// Typed provider failure when constructed from the runtime's classification.
    #[must_use]
    pub fn failure(&self) -> Option<&crate::failure::Failure> {
        self.failure.as_deref()
    }

    /// Details in lexical key order without those [`Self::with_failure`]
    /// added: the released detail set.
    ///
    /// A binding whose released ABI fixes the detail set, such as C ABI 1.6,
    /// projects these instead of [`Self::details`]; the typed failure stays
    /// available through [`Self::failure`].
    pub fn released_details(
        &self,
    ) -> impl Iterator<Item = (&SdkDiagnosticName, &SdkDiagnosticDetailValue)> {
        let typed = self.failure.is_some();
        self.details.iter().filter(move |(key, _)| {
            let key = key.as_str();
            !(typed
                && (key == FAILURE_RETRY_SAFE_DETAIL
                    || FAILURE_IDENTITY_DETAILS
                        .iter()
                        .any(|(_, name)| *name == key)))
        })
    }

    /// Typed commit outcome, including the released umbrella constructors.
    #[must_use]
    pub fn commit_outcome(&self) -> Option<SdkCommitFailureOutcome> {
        self.details.values().find_map(|value| match value {
            SdkDiagnosticDetailValue::CommitOutcome(outcome) => Some(*outcome),
            _ => None,
        })
    }

    /// Construct a stable transaction-lifecycle diagnostic.
    ///
    /// Dynamic transaction or provider text cannot enter this constructor;
    /// callers supply only implementation-owned stable code and message text.
    #[must_use]
    pub fn transaction_failure(code: SdkDiagnosticCode, message: SdkDiagnosticMessage) -> Self {
        Self::stable(SdkDiagnosticCategory::Transaction, code, message)
    }

    /// Construct a typed-query diagnostic while retaining its exact canonical
    /// query category inside the binding-neutral SDK envelope.
    ///
    /// The message is selected from a closed redacted vocabulary. Dynamic
    /// provider text, query operands, and transport context cannot enter this
    /// constructor.
    #[must_use]
    pub fn query_failure(category: SdkQueryDiagnosticCategory, code: SdkDiagnosticCode) -> Self {
        let (outer, message) = match category {
            SdkQueryDiagnosticCategory::InvalidPlan => (
                SdkDiagnosticCategory::InvalidInput,
                "The typed query plan does not satisfy the generated query contract",
            ),
            SdkQueryDiagnosticCategory::Cardinality => (
                SdkDiagnosticCategory::InvalidInput,
                "The typed query result does not satisfy the requested cardinality",
            ),
            SdkQueryDiagnosticCategory::UnsupportedCapability => (
                SdkDiagnosticCategory::UnsupportedCapability,
                "The provider cannot execute a capability required by this typed query",
            ),
            SdkQueryDiagnosticCategory::StaleSchema => (
                SdkDiagnosticCategory::Integrity,
                "The provider schema no longer matches the typed query schema authority",
            ),
            SdkQueryDiagnosticCategory::ResourceLimit => (
                SdkDiagnosticCategory::ResourceLimit,
                if code.as_str() == "resource_in_use" {
                    "The connection is retained by an active transaction"
                } else {
                    "The typed query exceeded a binding neutral execution limit"
                },
            ),
            SdkQueryDiagnosticCategory::Cancelled => (
                SdkDiagnosticCategory::Cancelled,
                "The typed query was cancelled during execution",
            ),
            SdkQueryDiagnosticCategory::Provider => (
                SdkDiagnosticCategory::Provider,
                "The database provider could not complete the typed query",
            ),
            SdkQueryDiagnosticCategory::ResultDecode => (
                SdkDiagnosticCategory::Integrity,
                "Typed query evidence does not match the validated request invocation",
            ),
        };
        // A code from the table keeps its own text; the category text is
        // the fallback for a code the table lacks.
        let message = ErrorCode::find(code.as_str())
            .and_then(|known| SdkDiagnosticMessage::new(known.message()).ok())
            .unwrap_or_else(|| static_message(message));
        Self::stable(outer, code, message).with_static_detail(
            static_name("query_category"),
            SdkDiagnosticDetailValue::QueryCategory(category),
        )
    }

    /// The same refusal for a value read from the database. An input refusal,
    /// or a refusal under a code the table files as input, becomes
    /// `stored_value_constraint_violation` (`integrity`) with the input code
    /// as detail `rule`, keeping its path and details: the caller did not
    /// supply the value, so it is not their mistake.
    #[must_use]
    pub fn stored_value(self) -> Self {
        let input_code = ErrorCode::find(self.code.as_str())
            .is_some_and(|code| code.category() == ErrorCategory::InvalidInput);
        if self.category != SdkDiagnosticCategory::InvalidInput && !input_code {
            return self;
        }
        let code = ErrorCode::STORED_VALUE_CONSTRAINT_VIOLATION;
        let mut stored =
            Self::integrity(static_code(code.as_str()), static_message(code.message()));
        stored.path = self.path;
        stored.details = self.details;
        stored.details.insert(
            static_name("rule"),
            SdkDiagnosticDetailValue::Code(self.code),
        );
        stored
    }

    /// Construct the fixed diagnostic for pre-dispatch cancellation.
    #[must_use]
    pub fn cancelled_before_dispatch() -> Self {
        Self::stable(
            SdkDiagnosticCategory::Cancelled,
            static_code("cancelled_before_dispatch"),
            static_message("The operation was cancelled before provider dispatch"),
        )
    }

    /// Construct the fixed data-operation cancellation diagnostic.
    #[must_use]
    pub fn data_operation_cancelled() -> Self {
        Self::stable(
            SdkDiagnosticCategory::Cancelled,
            static_code("provider_cancelled"),
            static_message("The data operation was cancelled"),
        )
    }

    /// Construct the fixed absolute data-operation deadline diagnostic.
    #[must_use]
    pub fn data_operation_deadline_exceeded() -> Self {
        Self::stable(
            SdkDiagnosticCategory::ResourceLimit,
            static_code("transaction_deadline_exceeded"),
            static_message("The data operation exceeded its absolute execution deadline"),
        )
    }

    /// Construct the fixed canonical projected-codec cancellation diagnostic.
    #[must_use]
    pub fn projected_codec_cancelled() -> Self {
        Self::stable(
            SdkDiagnosticCategory::Cancelled,
            static_code("projected_codec_cancelled"),
            static_message("Canonical projected codec work was cancelled before publication"),
        )
    }

    /// Construct the fixed canonical projected-codec deadline diagnostic.
    #[must_use]
    pub fn projected_codec_deadline_exceeded() -> Self {
        Self::resource_limit(
            static_code("projected_codec_deadline_exceeded"),
            static_message("Canonical projected codec work exceeded its absolute deadline"),
        )
    }

    fn projected_codec_limit(code: &'static str) -> Self {
        Self::resource_limit(
            static_code(code),
            static_message("Canonical projected codec work exceeded a tightened resource limit"),
        )
    }

    /// Construct the fixed canonical projected-codec input-byte limit diagnostic.
    #[must_use]
    pub fn projected_codec_input_limit() -> Self {
        Self::projected_codec_limit("projected_codec_input_limit")
    }

    /// Construct the fixed canonical projected-codec output-byte limit diagnostic.
    #[must_use]
    pub fn projected_codec_output_limit() -> Self {
        Self::projected_codec_limit("projected_codec_output_limit")
    }

    /// Construct the fixed canonical projected-codec member limit diagnostic.
    #[must_use]
    pub fn projected_codec_member_limit() -> Self {
        Self::projected_codec_limit("projected_codec_member_limit")
    }

    /// Construct the fixed canonical projected-codec depth limit diagnostic.
    #[must_use]
    pub fn projected_codec_depth_limit() -> Self {
        Self::projected_codec_limit("projected_codec_depth_limit")
    }

    /// Construct the fixed declared-schema mismatch diagnostic without payload data.
    #[must_use]
    pub fn projected_record_schema_mismatch() -> Self {
        Self::invalid_input(
            static_code("projected_record_schema_mismatch"),
            static_message("Canonical projected record schema identity does not match the package"),
        )
        .try_at(SdkDiagnosticPathSegment::ContractField(
            SdkQueryDiagnosticIdentity::new("declared_schema_identity")
                .expect("the fixed projected record schema path is canonical"),
        ))
        .expect("the fixed projected record schema path is bounded")
    }

    /// Construct the fixed rejection for mutating a decoded detached snapshot.
    #[must_use]
    pub fn projected_snapshot_detached() -> Self {
        Self::invalid_input(
            static_code("projected_snapshot_detached"),
            static_message(
                "A decoded canonical snapshot is detached and cannot authorize a mutation",
            ),
        )
    }

    /// Construct a redacted internal failure with no implementation details.
    #[must_use]
    pub fn internal_failure() -> Self {
        Self::stable(
            SdkDiagnosticCategory::Internal,
            static_code("internal_failure"),
            static_message("The operation failed inside the TypeBridge runtime"),
        )
    }

    /// Append one typed path segment, enforcing the path ceiling.
    pub fn try_at(
        mut self,
        segment: SdkDiagnosticPathSegment,
    ) -> Result<Self, SdkDiagnosticBuildError> {
        if self.path.len() == MAX_SDK_DIAGNOSTIC_PATH_SEGMENTS {
            return Err(SdkDiagnosticBuildError::PathLimitExceeded);
        }
        self.path.push(segment);
        Ok(self)
    }

    /// Prepend a bounded typed path while preserving the complete diagnostic.
    ///
    /// Execution layers use this when a validated child value fails beneath a
    /// containing argument or collection item. The original category, code,
    /// message, path suffix, and typed details remain unchanged.
    pub fn try_with_path_prefix<I>(mut self, prefix: I) -> Result<Self, SdkDiagnosticBuildError>
    where
        I: IntoIterator<Item = SdkDiagnosticPathSegment>,
    {
        let mut bounded = Vec::new();
        for segment in prefix {
            if bounded.len().saturating_add(self.path.len()) == MAX_SDK_DIAGNOSTIC_PATH_SEGMENTS {
                return Err(SdkDiagnosticBuildError::PathLimitExceeded);
            }
            bounded.push(segment);
        }
        for segment in bounded.into_iter().rev() {
            self.path.insert(0, segment);
        }
        Ok(self)
    }

    /// Attach one typed detail, enforcing uniqueness and the detail ceiling.
    pub fn try_with_detail(
        mut self,
        key: SdkDiagnosticName,
        value: SdkDiagnosticDetailValue,
    ) -> Result<Self, SdkDiagnosticBuildError> {
        if self.details.contains_key(&key) {
            return Err(SdkDiagnosticBuildError::DuplicateDetail);
        }
        if self.details.len() == MAX_SDK_DIAGNOSTIC_DETAILS {
            return Err(SdkDiagnosticBuildError::DetailLimitExceeded);
        }
        self.details.insert(key, value);
        Ok(self)
    }

    fn with_static_detail(
        mut self,
        key: SdkDiagnosticName,
        value: SdkDiagnosticDetailValue,
    ) -> Self {
        let replaced = self.details.insert(key, value);
        debug_assert!(replaced.is_none());
        self
    }

    /// Return the in-memory diagnostic contract version.
    #[must_use]
    pub const fn version(&self) -> SdkDiagnosticVersion {
        self.version
    }

    /// Return the stable category.
    #[must_use]
    pub const fn category(&self) -> SdkDiagnosticCategory {
        self.category
    }

    /// Return the validated stable code.
    #[must_use]
    pub const fn code(&self) -> &SdkDiagnosticCode {
        &self.code
    }

    /// Return the validated stable message.
    #[must_use]
    pub const fn message(&self) -> SdkDiagnosticMessage {
        self.message
    }

    /// Return the ordered typed path.
    #[must_use]
    pub fn path(&self) -> &[SdkDiagnosticPathSegment] {
        &self.path
    }

    /// Return deterministic typed details in lexical key order.
    #[must_use]
    pub const fn details(&self) -> &BTreeMap<SdkDiagnosticName, SdkDiagnosticDetailValue> {
        &self.details
    }
}

impl fmt::Display for SdkExecutionDiagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} [{}]: {}",
            self.category, self.code, self.message
        )
    }
}

impl Error for SdkExecutionDiagnostic {}

impl SdkExecutionDiagnostic {
    /// Map a canonical codec ceiling refusal to its projected-codec
    /// resource-limit diagnostic.
    ///
    /// `input` says whether the refused bytes were being decoded (input) or
    /// encoded (output). Returns `None` for any other contract diagnostic,
    /// which the caller reports unchanged.
    #[must_use]
    pub fn from_canonical_limit(diagnostic: &Diagnostic, input: bool) -> Option<Self> {
        match diagnostic.code().as_str() {
            "canonical_json_too_deep" => Some(Self::projected_codec_depth_limit()),
            "canonical_collection_too_large" => Some(Self::projected_codec_member_limit()),
            "canonical_json_too_large" | "canonical_string_too_large" if input => {
                Some(Self::projected_codec_input_limit())
            }
            "canonical_json_too_large" | "canonical_string_too_large" => {
                Some(Self::projected_codec_output_limit())
            }
            _ => None,
        }
    }

    /// Borrow the canonical host JSON form of this diagnostic.
    #[must_use]
    pub const fn host_json(&self) -> SdkDiagnosticJson<'_> {
        SdkDiagnosticJson(self)
    }
}

impl SdkExecutionDiagnostic {
    /// The table code of this diagnostic, when the table has it.
    #[must_use]
    pub fn error_code(&self) -> Option<ErrorCode> {
        ErrorCode::find(self.code.as_str())
    }

    /// The public category every SDK reports: the code's table category.
    #[must_use]
    pub fn error_category(&self) -> ErrorCategory {
        self.error_code().map_or_else(
            || {
                self.query_category()
                    .map_or(self.category.into(), Into::into)
            },
            ErrorCode::category,
        )
    }

    /// The public message every SDK reports: the diagnostic's own text.
    /// A query refusal and a remote refusal already carry their code's
    /// table text in place of the per-category or server text.
    #[must_use]
    pub fn error_message(&self) -> &str {
        self.message.as_str()
    }

    /// How a failed commit ended, when this diagnostic is about a commit.
    #[must_use]
    pub fn commit_failure_kind(&self) -> Option<CommitFailure> {
        CommitFailure::classify(self.failure(), self.commit_outcome())
    }

    /// Whether repeating the whole transaction cannot duplicate a commit:
    /// false only when a commit outcome is unknown. Safe to retry does not
    /// mean likely to succeed.
    #[must_use]
    pub fn retry_safe(&self) -> bool {
        self.commit_failure_kind() != Some(CommitFailure::OutcomeUnknown)
    }

    /// The details every SDK error reports: the released details without
    /// the query category and commit outcome, which the category and
    /// [`Self::commit_failure_kind`] already say.
    pub fn error_details(
        &self,
    ) -> impl Iterator<Item = (&SdkDiagnosticName, &SdkDiagnosticDetailValue)> {
        self.released_details().filter(|(_, value)| {
            !matches!(
                value,
                SdkDiagnosticDetailValue::QueryCategory(_)
                    | SdkDiagnosticDetailValue::CommitOutcome(_)
            )
        })
    }

    /// Borrow the JSON form an SDK error is built from.
    #[must_use]
    pub const fn error_json(&self) -> SdkErrorJson<'_> {
        SdkErrorJson(self)
    }

    fn query_category(&self) -> Option<SdkQueryDiagnosticCategory> {
        self.details.values().find_map(|value| match value {
            SdkDiagnosticDetailValue::QueryCategory(category) => Some(*category),
            _ => None,
        })
    }
}

/// The one JSON form an SDK error is built from, for every binding.
///
/// ```json
/// {
///   "category": "invalid_plan",
///   "code": "reduce_count_binding_mismatch",
///   "message": "count must name the query's selected root binding",
///   "path": [{"kind": "operation"}],
///   "details": {},
///   "failure": null,
///   "commit_failure": null,
///   "retry_safe": true
/// }
/// ```
///
/// - `category` and `message` come from the code table
///   ([`SdkExecutionDiagnostic::error_category`],
///   [`SdkExecutionDiagnostic::error_message`]).
/// - `path` and `details` are encoded as in [`SdkDiagnosticJson`]; details
///   omit what other fields already say (the query category, the commit
///   outcome and the typed failure's own details).
/// - `failure` is the typed provider failure without `retry_safe`, which
///   only the top-level field reports; `commit_failure` is `rejected`,
///   `conflict`, `outcome_unknown` or `null`.
///
/// [`SdkDiagnosticJson`] stays the signed wire form; this form is what SDK
/// exceptions and C accessors expose.
#[derive(Clone, Copy, Debug)]
pub struct SdkErrorJson<'a>(&'a SdkExecutionDiagnostic);

impl Serialize for SdkErrorJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let diagnostic = self.0;
        let details: BTreeMap<_, _> = diagnostic
            .error_details()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let failure = diagnostic.failure().map(|failure| {
            let mut host = failure.host_json();
            if let Some(object) = host.as_object_mut() {
                object.remove("retry_safe");
            }
            host
        });
        let mut map = serializer.serialize_map(Some(8))?;
        map.serialize_entry("category", diagnostic.error_category().as_str())?;
        map.serialize_entry("code", diagnostic.code().as_str())?;
        map.serialize_entry("message", diagnostic.error_message())?;
        map.serialize_entry("path", &PathJson(diagnostic.path()))?;
        map.serialize_entry("details", &DetailsJson(&details))?;
        map.serialize_entry("failure", &failure)?;
        map.serialize_entry(
            "commit_failure",
            &diagnostic.commit_failure_kind().map(CommitFailure::as_str),
        )?;
        map.serialize_entry("retry_safe", &diagnostic.retry_safe())?;
        map.end()
    }
}

/// The one JSON form in which an [`SdkExecutionDiagnostic`] reaches a host.
///
/// ```json
/// {
///   "version": 1,
///   "category": "invalid_plan",
///   "sdk_category": "invalid_input",
///   "query_category": "invalid_plan",
///   "code": "group_key_cap_exceeded",
///   "message": "...",
///   "path": [{"kind": "operation"}, {"kind": "index", "value": 2}],
///   "details": {"maximum": {"kind": "count", "value": "16"}}
/// }
/// ```
///
/// - `category` is the typed-query category when the diagnostic carries
///   one, else the SDK category; `sdk_category` is always the SDK category;
///   `query_category` is the typed-query category or `null`. The
///   `query_category` detail is not repeated under `details`.
/// - Each path segment is `{"kind", "value"}`; structural query segments
///   (`request`, `plan`, `operation`, ...) have no `value`.
/// - Each detail is `{"kind", "value"}`. `count`, `byte_count`, and
///   `signed` values are decimal strings: their Rust types (`u64`, `i64`)
///   exceed the 2^53 integers a JavaScript number holds exactly.
/// - Path positions (`index`, `output_slot`, `binding`, `role_edge`) are
///   JSON numbers: they index collections bounded by the canonical codec
///   ceilings, far below 2^53.
#[derive(Clone, Copy, Debug)]
pub struct SdkDiagnosticJson<'a>(&'a SdkExecutionDiagnostic);

impl Serialize for SdkDiagnosticJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let diagnostic = self.0;
        let query_category = diagnostic
            .details()
            .values()
            .find_map(|detail| match detail {
                SdkDiagnosticDetailValue::QueryCategory(category) => Some(category.as_str()),
                _ => None,
            });
        let sdk_category = diagnostic.category().as_str();
        let mut map = serializer.serialize_map(Some(8))?;
        map.serialize_entry("version", &diagnostic.version().get())?;
        map.serialize_entry("category", query_category.unwrap_or(sdk_category))?;
        map.serialize_entry("sdk_category", sdk_category)?;
        map.serialize_entry("query_category", &query_category)?;
        map.serialize_entry("code", diagnostic.code().as_str())?;
        map.serialize_entry("message", diagnostic.message().as_str())?;
        map.serialize_entry("path", &PathJson(diagnostic.path()))?;
        map.serialize_entry("details", &DetailsJson(diagnostic.details()))?;
        map.end()
    }
}

struct PathJson<'a>(&'a [SdkDiagnosticPathSegment]);

impl Serialize for PathJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(SegmentJson))
    }
}

struct SegmentJson<'a>(&'a SdkDiagnosticPathSegment);

#[derive(Serialize)]
struct OwnedName<'a> {
    owner: &'a str,
    name: &'a str,
}

impl Serialize for SegmentJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            SdkDiagnosticPathSegment::Argument(name) => {
                tagged(serializer, "argument", name.as_str())
            }
            SdkDiagnosticPathSegment::Index(index) => tagged(serializer, "index", index),
            SdkDiagnosticPathSegment::Type(id) => tagged(serializer, "type", id),
            SdkDiagnosticPathSegment::Field(id) => tagged(serializer, "field", id),
            SdkDiagnosticPathSegment::Role(id) => tagged(serializer, "role", id),
            SdkDiagnosticPathSegment::Query(kind) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("kind", kind.as_str())?;
                map.end()
            }
            SdkDiagnosticPathSegment::QueryBinding(binding) => {
                tagged(serializer, "binding", binding)
            }
            SdkDiagnosticPathSegment::QueryField { owner, name } => tagged(
                serializer,
                "field",
                &OwnedName {
                    owner: owner.as_str(),
                    name: name.as_str(),
                },
            ),
            SdkDiagnosticPathSegment::QueryRole { owner, name } => tagged(
                serializer,
                "role",
                &OwnedName {
                    owner: owner.as_str(),
                    name: name.as_str(),
                },
            ),
            SdkDiagnosticPathSegment::QueryRoleEdge(edge) => tagged(serializer, "role_edge", edge),
            SdkDiagnosticPathSegment::QueryOutputSlot(slot) => {
                tagged(serializer, "output_slot", slot)
            }
            SdkDiagnosticPathSegment::QueryOutputName(name) => {
                tagged(serializer, "output_name", name.as_str())
            }
            SdkDiagnosticPathSegment::ContractField(name) => {
                tagged(serializer, "contract_field", name.as_str())
            }
            SdkDiagnosticPathSegment::ContractIdentity(name) => {
                tagged(serializer, "contract_identity", name.as_str())
            }
        }
    }
}

struct DetailsJson<'a>(&'a BTreeMap<SdkDiagnosticName, SdkDiagnosticDetailValue>);

impl Serialize for DetailsJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.0
                .iter()
                .filter(|(_, value)| !matches!(value, SdkDiagnosticDetailValue::QueryCategory(_)))
                .map(|(name, value)| (name.as_str(), DetailJson(value))),
        )
    }
}

struct DetailJson<'a>(&'a SdkDiagnosticDetailValue);

impl Serialize for DetailJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            SdkDiagnosticDetailValue::ExecutionTimeline(value) => {
                tagged(serializer, "execution_timeline", value)
            }
            SdkDiagnosticDetailValue::Boolean(value) => tagged(serializer, "boolean", value),
            SdkDiagnosticDetailValue::Count(value) => {
                tagged(serializer, "count", &value.to_string())
            }
            SdkDiagnosticDetailValue::ByteCount(value) => {
                tagged(serializer, "byte_count", &value.to_string())
            }
            SdkDiagnosticDetailValue::Signed(value) => {
                tagged(serializer, "signed", &value.to_string())
            }
            SdkDiagnosticDetailValue::QueryIdentity(value) => {
                tagged(serializer, "query_identity", value.as_str())
            }
            SdkDiagnosticDetailValue::QueryIdentityList(values) => tagged(
                serializer,
                "query_identity_list",
                &values
                    .iter()
                    .map(SdkQueryDiagnosticIdentity::as_str)
                    .collect::<Vec<_>>(),
            ),
            SdkDiagnosticDetailValue::Code(value) => tagged(serializer, "code", value.as_str()),
            SdkDiagnosticDetailValue::Capability(value) => {
                tagged(serializer, "text", value.as_str())
            }
            SdkDiagnosticDetailValue::ValueType(value) => {
                tagged(serializer, "text", value.as_str())
            }
            SdkDiagnosticDetailValue::Type(value) => tagged(serializer, "text", value),
            SdkDiagnosticDetailValue::Field(value) => tagged(serializer, "text", value),
            SdkDiagnosticDetailValue::Role(value) => tagged(serializer, "text", value),
            SdkDiagnosticDetailValue::Fingerprint(value) => tagged(serializer, "text", value),
            SdkDiagnosticDetailValue::ProviderOperation(value) => {
                tagged(serializer, "text", value.as_str())
            }
            SdkDiagnosticDetailValue::CommitOutcome(value) => {
                tagged(serializer, "text", value.as_str())
            }
            SdkDiagnosticDetailValue::QueryCategory(value) => {
                tagged(serializer, "text", value.as_str())
            }
        }
    }
}

fn tagged<S: Serializer, V: Serialize + ?Sized>(
    serializer: S,
    kind: &str,
    value: &V,
) -> Result<S::Ok, S::Error> {
    let mut map = serializer.serialize_map(Some(2))?;
    map.serialize_entry("kind", kind)?;
    map.serialize_entry("value", value)?;
    map.end()
}

fn static_code(value: &'static str) -> SdkDiagnosticCode {
    SdkDiagnosticCode::new(value).expect("static SDK diagnostic code is canonical")
}

fn static_message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static SDK diagnostic message is valid")
}

/// Boolean detail [`SdkExecutionDiagnostic::with_failure`] always adds.
const FAILURE_RETRY_SAFE_DETAIL: &str = "retry_safe";

/// Identity details [`SdkExecutionDiagnostic::with_failure`] adds when the
/// failure has them, as (`Failure::host_json` key, detail name).
const FAILURE_IDENTITY_DETAILS: [(&str, &str); 5] = [
    ("phase", "phase"),
    ("code", "code"),
    ("reason", "rejection"),
    ("lock_kind", "lock_kind"),
    ("annotation", "annotation"),
];

fn static_name(value: &'static str) -> SdkDiagnosticName {
    SdkDiagnosticName::new(value).expect("static SDK diagnostic name is canonical")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_resource_in_use_message_describes_its_active_owner() {
        let diagnostic = SdkExecutionDiagnostic::query_failure(
            SdkQueryDiagnosticCategory::ResourceLimit,
            static_code("resource_in_use"),
        );
        assert_eq!(
            serde_json::to_value(diagnostic.host_json()).unwrap()["message"],
            "The connection is retained by an active transaction"
        );
    }

    #[test]
    fn signed_failure_details_round_trip_every_phase_and_reason() {
        use crate::failure::{AnnotationKind, Code, Failure, LockKind, Phase, Reason};
        let reasons = [
            Reason::Conflict {
                lock: LockKind::Exclusive,
            },
            Reason::Conflict {
                lock: LockKind::RequireDeletedKey,
            },
            Reason::Conflict {
                lock: LockKind::DeletingRequiredKey,
            },
            Reason::Conflict {
                lock: LockKind::Unknown,
            },
            Reason::Cardinality,
            Reason::Unique,
            Reason::Constraint {
                annotation: AnnotationKind::Abstract,
            },
            Reason::Constraint {
                annotation: AnnotationKind::Regex,
            },
            Reason::Constraint {
                annotation: AnnotationKind::Range,
            },
            Reason::Constraint {
                annotation: AnnotationKind::Values,
            },
            Reason::Constraint {
                annotation: AnnotationKind::Distinct,
            },
            Reason::Constraint {
                annotation: AnnotationKind::Unknown,
            },
            Reason::Other {
                code: Code::new("TSV7").expect("code"),
            },
        ];
        let mut failures = vec![
            Failure::Indeterminate { code: None },
            Failure::Indeterminate {
                code: Code::new("SRV9"),
            },
        ];
        for phase in [Phase::Query, Phase::Commit] {
            for reason in &reasons {
                for op_index in [None, Some(3)] {
                    failures.push(Failure::Rejected {
                        phase,
                        reason: reason.clone(),
                        op_index,
                    });
                }
            }
        }
        for failure in failures {
            let diagnostic =
                SdkExecutionDiagnostic::from_failure(&failure, FailureContext::default());
            let host = serde_json::to_value(diagnostic.host_json()).expect("host json");
            assert_eq!(
                SdkExecutionDiagnostic::failure_from_host_json(&host),
                Some(failure.clone()),
                "{host}"
            );
            assert_eq!(Failure::from_host_json(&failure.host_json()), Some(failure));
            // The released detail set never shows the additive failure details.
            assert!(
                diagnostic
                    .released_details()
                    .all(|(name, _)| name.as_str() != "phase" && name.as_str() != "retry_safe")
            );
        }
    }

    #[test]
    fn unknown_schema_query_rejections_are_stale_schema_with_their_failure() {
        use crate::failure::{Code, Failure, Phase, Reason};
        let rejected = |phase, code: &str| Failure::Rejected {
            phase,
            reason: Reason::Other {
                code: Code::new(code).expect("code"),
            },
            op_index: Some(1),
        };
        for code in ["INF2", "INF3", "QUA7", "QUA8", "REP4", "DVL15"] {
            let failure = rejected(Phase::Query, code);
            let diagnostic =
                SdkExecutionDiagnostic::from_failure(&failure, FailureContext::default());
            assert_eq!(diagnostic.code().as_str(), "stale_schema");
            assert_eq!(diagnostic.category(), SdkDiagnosticCategory::Integrity);
            assert_eq!(diagnostic.failure(), Some(&failure));
            let host = serde_json::to_value(diagnostic.host_json()).expect("host json");
            assert_eq!(
                SdkExecutionDiagnostic::failure_from_host_json(&host),
                Some(failure)
            );
        }
        // Other rejections, and the same codes at commit, keep their codes.
        for failure in [
            rejected(Phase::Query, "INF11"),
            rejected(Phase::Query, "REP40"),
            rejected(Phase::Commit, "INF2"),
        ] {
            let diagnostic =
                SdkExecutionDiagnostic::from_failure(&failure, FailureContext::default());
            assert_ne!(diagnostic.code().as_str(), "stale_schema");
        }
    }

    #[test]
    fn signed_failure_details_refuse_an_incomplete_or_inconsistent_failure() {
        use crate::failure::Failure;
        let unique = Failure::Rejected {
            phase: crate::failure::Phase::Query,
            reason: crate::failure::Reason::Unique,
            op_index: Some(0),
        };
        let host = unique.host_json();
        for (key, value) in [
            ("phase", serde_json::Value::Null),
            ("phase", "staging".into()),
            ("retry_safe", serde_json::Value::Null),
            ("code", "CNT5".into()),
            ("lock_kind", "exclusive".into()),
            ("reason", "duplicate".into()),
        ] {
            let mut changed = host.clone();
            changed[key] = value;
            assert_eq!(Failure::from_host_json(&changed), None, "{changed}");
        }
        // A diagnostic without the additive details carries no failure.
        let plain = serde_json::to_value(
            SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write).host_json(),
        )
        .expect("host json");
        assert_eq!(SdkExecutionDiagnostic::failure_from_host_json(&plain), None);
    }

    #[test]
    fn generated_package_diagnostics_have_fixed_binding_neutral_vocabulary() {
        let evidence = SdkExecutionDiagnostic::projection_evidence_mismatch();
        assert_eq!(evidence.category(), SdkDiagnosticCategory::Integrity);
        assert_eq!(evidence.code().as_str(), "projection_evidence_mismatch");
        assert_eq!(
            evidence.message().as_str(),
            "Generated projection evidence does not match the verified schema package",
        );
        assert!(matches!(
            evidence.path(),
            [SdkDiagnosticPathSegment::Argument(name)]
                if name.as_str() == "projection_evidence"
        ));
        assert!(evidence.details().is_empty());

        let token = SdkExecutionDiagnostic::generated_token_package_mismatch();
        assert_eq!(token.category(), SdkDiagnosticCategory::Integrity);
        assert_eq!(token.code().as_str(), "generated_token_package_mismatch");
        assert_eq!(
            token.message().as_str(),
            "The generated token belongs to a different installed schema package",
        );
        assert!(token.path().is_empty());
        assert!(token.details().is_empty());
    }

    #[test]
    fn detached_semantic_fingerprint_classifier_matches_models_representative() {
        let missing =
            SdkExecutionDiagnostic::classify_detached_semantic_schema_fingerprint_rejection(
                SdkProjectionEvidenceSlotPresence::Absent,
            );
        assert_eq!(missing.category(), SdkDiagnosticCategory::Integrity);
        assert_eq!(missing.code().as_str(), "projection_evidence_mismatch");
        assert!(matches!(
            missing.path(),
            [
                SdkDiagnosticPathSegment::Argument(argument),
                SdkDiagnosticPathSegment::Index(0),
                SdkDiagnosticPathSegment::ContractIdentity(identity),
            ] if argument.as_str() == "projection_evidence"
                && identity.as_str() == "semantic_schema_fingerprint"
        ));
        assert_eq!(
            missing
                .details()
                .iter()
                .map(|(name, value)| (name.as_str(), value))
                .collect::<Vec<_>>(),
            vec![
                (
                    "actual_occurrence_count",
                    &SdkDiagnosticDetailValue::Count(0),
                ),
                (
                    "expected_occurrence_count",
                    &SdkDiagnosticDetailValue::Count(1),
                ),
                ("foreign_package", &SdkDiagnosticDetailValue::Boolean(false),),
            ],
        );

        let present =
            SdkExecutionDiagnostic::classify_detached_semantic_schema_fingerprint_rejection(
                SdkProjectionEvidenceSlotPresence::Present,
            );
        assert_eq!(
            present,
            SdkExecutionDiagnostic::projection_evidence_mismatch()
        );
    }

    #[test]
    fn projected_codec_diagnostics_match_the_closed_serialization_algebra() {
        for (diagnostic, category, code) in [
            (
                SdkExecutionDiagnostic::projected_codec_cancelled(),
                SdkDiagnosticCategory::Cancelled,
                "projected_codec_cancelled",
            ),
            (
                SdkExecutionDiagnostic::projected_codec_input_limit(),
                SdkDiagnosticCategory::ResourceLimit,
                "projected_codec_input_limit",
            ),
            (
                SdkExecutionDiagnostic::projected_codec_output_limit(),
                SdkDiagnosticCategory::ResourceLimit,
                "projected_codec_output_limit",
            ),
            (
                SdkExecutionDiagnostic::projected_codec_member_limit(),
                SdkDiagnosticCategory::ResourceLimit,
                "projected_codec_member_limit",
            ),
            (
                SdkExecutionDiagnostic::projected_codec_depth_limit(),
                SdkDiagnosticCategory::ResourceLimit,
                "projected_codec_depth_limit",
            ),
        ] {
            assert_eq!(diagnostic.category(), category);
            assert_eq!(diagnostic.code().as_str(), code);
            assert!(diagnostic.path().is_empty());
            assert!(diagnostic.details().is_empty());
        }

        let mismatch = SdkExecutionDiagnostic::projected_record_schema_mismatch();
        assert_eq!(mismatch.category(), SdkDiagnosticCategory::InvalidInput);
        assert_eq!(mismatch.code().as_str(), "projected_record_schema_mismatch");
        assert!(matches!(
            mismatch.path(),
            [SdkDiagnosticPathSegment::ContractField(field)]
                if field.as_str() == "declared_schema_identity"
        ));
        assert!(mismatch.details().is_empty());

        let detached = SdkExecutionDiagnostic::projected_snapshot_detached();
        assert_eq!(detached.category(), SdkDiagnosticCategory::InvalidInput);
        assert_eq!(detached.code().as_str(), "projected_snapshot_detached");
        assert!(detached.path().is_empty());
        assert!(detached.details().is_empty());
    }
}
