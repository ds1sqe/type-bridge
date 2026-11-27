//! The one TypeBridge error.
//!
//! Every fallible call returns [`Error`]: a code from the core code table,
//! the code's category, a message, a typed path and details, and for a
//! failed commit the provider outcome. Python, TypeScript and C report the
//! same codes and categories.

use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::fmt;

pub use type_bridge_contract::error_code::{CommitFailure, ErrorCategory, ErrorCode};
use type_bridge_contract::failure::Failure;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticPathSegment, SdkExecutionDiagnostic,
    SdkProjectionEvidenceSlotPresence, SdkQueryDiagnosticPathKind,
};
use type_bridge_orm::match_request::MatchError;

/// One typed value from a structured engine or remote diagnostic.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ErrorDetail {
    /// One process clock and ordered execution phase timestamps.
    ExecutionTimeline(type_bridge_contract::execution_timeline::ExecutionTimeline),
    /// Textual context.
    Text(String),
    /// A signed integer.
    Long(i64),
    /// A boolean fact.
    Boolean(bool),
    /// An ordered list of text values.
    TextList(Vec<String>),
    /// One bounded canonical query or contract identity.
    QueryIdentity(String),
    /// An ordered bounded list of canonical query or contract identities.
    QueryIdentityList(Vec<String>),
}

/// Stable structural locations within a typed query request or result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum QueryDiagnosticPathKind {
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

/// One typed segment from a structured engine or remote diagnostic path.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ErrorPathSegment {
    /// A named public operation argument.
    Argument(String),
    /// A named field in the rejected contract.
    Field(String),
    /// An indexed member in the rejected contract.
    Index(u64),
    /// A schema or query identifier.
    Identifier(String),
    /// A structural typed-query request or result location.
    Query(QueryDiagnosticPathKind),
    /// A plan-local typed-query binding ordinal.
    QueryBinding(u16),
    /// A descriptor-qualified binding-facing query field.
    QueryField {
        /// Kind-qualified registry descriptor identity.
        owner: String,
        /// Binding-facing field name.
        name: String,
    },
    /// A descriptor-qualified query role.
    QueryRole {
        /// Kind-qualified registry descriptor identity.
        owner: String,
        /// Binding-facing role name.
        name: String,
    },
    /// A plan-local typed-query role-edge ordinal.
    QueryRoleEdge(u16),
    /// A zero-based positional query output slot.
    QueryOutputSlot(u64),
    /// A declared generated query output member.
    QueryOutputName(String),
    /// An object field retained from an authenticated contract diagnostic.
    ContractField(String),
    /// An identity retained from an authenticated contract diagnostic.
    ContractIdentity(String),
}

/// Where a refused generated-model value came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ModelValidationPhase {
    /// The caller supplied it.
    Input,
    /// The database returned it.
    Hydration,
}

/// A TypeBridge refusal or failure.
///
/// [`Self::category`] and [`Self::code`] are stable; [`Self::message`] is
/// diagnostic text. [`Self::retry_safe`] is false only when a commit outcome
/// is unknown: safe to retry does not mean likely to succeed. `Display`
/// prints `code: message`.
pub struct Error(Box<Inner>);

/// Boxed so `Result<T, Error>` stays one pointer wide.
struct Inner {
    code: ErrorCode,
    message: String,
    path: Vec<ErrorPathSegment>,
    details: BTreeMap<String, ErrorDetail>,
    failure: Option<Failure>,
    commit_failure: Option<CommitFailure>,
    source: Option<Box<dyn StdError + Send + Sync + 'static>>,
}

impl Error {
    /// The code's category.
    #[must_use]
    pub fn category(&self) -> ErrorCategory {
        self.0.code.category()
    }

    /// The stable code, such as [`ErrorCode::QUERY_PLAN_DURATION_RANGE`].
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        self.0.code
    }

    /// Diagnostic text; a raw query's text is the provider's, verbatim.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// Where in the operation the refusal happened.
    #[must_use]
    pub fn path(&self) -> &[ErrorPathSegment] {
        &self.0.path
    }

    /// Deterministic typed context, by name.
    #[must_use]
    pub const fn details(&self) -> &BTreeMap<String, ErrorDetail> {
        &self.0.details
    }

    /// The value-free provider outcome of a failed query or commit.
    #[must_use]
    pub const fn failure(&self) -> Option<&Failure> {
        self.0.failure.as_ref()
    }

    /// How a failed commit ended, when this error is about a commit.
    #[must_use]
    pub const fn commit_failure(&self) -> Option<CommitFailure> {
        self.0.commit_failure
    }

    /// Whether repeating the whole transaction cannot duplicate a commit:
    /// false only when a commit outcome is unknown. Deterministic
    /// rejections fail again unchanged.
    #[must_use]
    pub fn retry_safe(&self) -> bool {
        // A raw refusal after an unknown commit names that outcome in its
        // `commit_outcome` detail without being a commit failure itself.
        self.0.commit_failure != Some(CommitFailure::OutcomeUnknown)
            && !matches!(self.0.details.get("commit_outcome"), Some(ErrorDetail::Text(outcome)) if outcome == "unknown")
    }

    /// One application-owned remote transport failure.
    ///
    /// A `code` the code table does not know is reported as
    /// `remote_code_unknown`, with the given code in detail `remote_code`.
    /// `commit_outcome_unknown` (a lost reply) and
    /// `commit_definitely_aborted` (a refused commit) carry their commit
    /// outcome.
    #[must_use]
    pub fn remote(
        code: &str,
        message: impl Into<String>,
        source: Option<Box<dyn StdError + Send + Sync + 'static>>,
    ) -> Self {
        let mut details = BTreeMap::new();
        let known = remote_code(code, &mut details);
        let mut error = Self::coded(known, Vec::new(), message, source);
        error.0.details = details;
        error.0.commit_failure = match known {
            ErrorCode::COMMIT_OUTCOME_UNKNOWN => Some(CommitFailure::OutcomeUnknown),
            ErrorCode::COMMIT_DEFINITELY_ABORTED => Some(CommitFailure::Rejected),
            _ => None,
        };
        error
    }

    /// A Rust-side refusal with its code, a flat generated path and text.
    pub(crate) fn coded(
        code: ErrorCode,
        path: Vec<String>,
        message: impl Into<String>,
        source: Option<Box<dyn StdError + Send + Sync + 'static>>,
    ) -> Self {
        let mut typed = Vec::with_capacity(path.len());
        for segment in &path {
            append_generated_path_segment(&mut typed, segment);
        }
        Self(Box::new(Inner {
            code,
            message: message.into(),
            path: typed,
            details: BTreeMap::new(),
            failure: None,
            commit_failure: None,
            source,
        }))
    }

    /// A generated-model refusal. A value the database returned that breaks
    /// an input rule is `stored_value_constraint_violation`, naming the rule.
    pub(crate) fn model_validation(
        phase: ModelValidationPhase,
        code: ErrorCode,
        path: Vec<String>,
        message: impl Into<String>,
        source: Option<Box<dyn StdError + Send + Sync + 'static>>,
    ) -> Self {
        if phase == ModelValidationPhase::Hydration
            && code.category() == ErrorCategory::InvalidInput
        {
            let stored = ErrorCode::STORED_VALUE_CONSTRAINT_VIOLATION;
            let mut error = Self::coded(stored, path, stored.message(), source);
            error
                .0
                .details
                .insert("rule".into(), ErrorDetail::Text(code.as_str().to_owned()));
            return error;
        }
        Self::coded(code, path, message, source)
    }

    /// A refusal whose code another component reports as text.
    pub(crate) fn named(
        code: &str,
        message: impl Into<String>,
        source: Option<Box<dyn StdError + Send + Sync + 'static>>,
    ) -> Self {
        let mut details = BTreeMap::new();
        let known = known_code(code, &mut details);
        let mut error = Self::coded(known, Vec::new(), message, source);
        error.0.details.extend(details);
        error
    }

    /// A generated-model refusal whose code a validator reports as text.
    pub(crate) fn model_validation_named(
        phase: ModelValidationPhase,
        code: &str,
        path: Vec<String>,
        message: impl Into<String>,
        source: Option<Box<dyn StdError + Send + Sync + 'static>>,
    ) -> Self {
        let mut details = BTreeMap::new();
        let known = known_code(code, &mut details);
        let mut error = Self::model_validation(phase, known, path, message, source);
        error.0.details.extend(details);
        error
    }

    /// The generated validators' dotted field path: a core diagnostic's
    /// path flattened as `type.tag[1]`, else this error's own names.
    pub(crate) fn generated_field_path(&self) -> String {
        let flat: Vec<String> = match StdError::source(self)
            .and_then(|source| source.downcast_ref::<SdkExecutionDiagnostic>())
        {
            Some(diagnostic) => diagnostic.path().iter().map(flatten_sdk_path).collect(),
            None => self
                .0
                .path
                .iter()
                .filter_map(|segment| match segment {
                    ErrorPathSegment::Index(index) => Some(format!("[{index}]")),
                    ErrorPathSegment::Argument(name)
                    | ErrorPathSegment::Field(name)
                    | ErrorPathSegment::Identifier(name) => Some(name.clone()),
                    _ => None,
                })
                .collect(),
        };
        let mut path = String::new();
        for segment in flat {
            if !segment.starts_with('[') && !path.is_empty() {
                path.push('.');
            }
            path.push_str(&segment);
        }
        path
    }

    /// The error for a core execution diagnostic, as every SDK reports it.
    pub(crate) fn from_sdk(diagnostic: SdkExecutionDiagnostic) -> Self {
        Self::from_sdk_with_path(diagnostic, typed_sdk_path, known_code)
    }

    /// A server's refusal: a code the table lacks is `remote_code_unknown`,
    /// as for [`Self::remote`].
    pub(crate) fn from_remote_sdk(diagnostic: SdkExecutionDiagnostic) -> Self {
        Self::from_sdk_with_path(diagnostic, typed_sdk_path, remote_code)
    }

    /// A projected batch diagnostic; its argument segments stay arguments.
    pub(crate) fn from_projected_batch(diagnostic: SdkExecutionDiagnostic) -> Self {
        Self::from_sdk_with_path(diagnostic, typed_projected_batch_path, known_code)
    }

    fn from_sdk_with_path(
        diagnostic: SdkExecutionDiagnostic,
        path: fn(&SdkDiagnosticPathSegment) -> ErrorPathSegment,
        table_code: fn(&str, &mut BTreeMap<String, ErrorDetail>) -> ErrorCode,
    ) -> Self {
        let mut details: BTreeMap<String, ErrorDetail> = diagnostic
            .error_details()
            .map(|(name, value)| (name.as_str().to_owned(), flatten_sdk_detail(value)))
            .collect();
        let raw_code = diagnostic.code().as_str().to_owned();
        Self(Box::new(Inner {
            code: table_code(&raw_code, &mut details),
            message: diagnostic.error_message().to_owned(),
            path: diagnostic.path().iter().map(path).collect(),
            details,
            failure: diagnostic.failure().cloned(),
            commit_failure: diagnostic.commit_failure_kind(),
            source: Some(Box::new(diagnostic)),
        }))
    }

    /// The error for a core contract diagnostic.
    pub(crate) fn from_contract_diagnostic(
        diagnostic: type_bridge_contract::diagnostic::Diagnostic,
    ) -> Self {
        use type_bridge_contract::diagnostic::{DiagnosticDetailValue, DiagnosticPathSegment};
        let mut details: BTreeMap<String, ErrorDetail> = diagnostic
            .details()
            .iter()
            .map(|(name, value)| {
                let value = match value {
                    DiagnosticDetailValue::Text(value) => ErrorDetail::Text(value.clone()),
                    DiagnosticDetailValue::Long(value) => ErrorDetail::Long(*value),
                    DiagnosticDetailValue::Boolean(value) => ErrorDetail::Boolean(*value),
                    DiagnosticDetailValue::TextList(values) => {
                        ErrorDetail::TextList(values.clone())
                    }
                };
                (name.clone(), value)
            })
            .collect();
        let path = diagnostic
            .path()
            .segments()
            .iter()
            .map(|segment| match segment {
                DiagnosticPathSegment::Field(value) => ErrorPathSegment::Field(value.clone()),
                DiagnosticPathSegment::Index(value) => ErrorPathSegment::Index(*value),
                DiagnosticPathSegment::Identifier(value) => {
                    ErrorPathSegment::Identifier(value.clone())
                }
            })
            .collect();
        let raw_code = diagnostic.code().as_str().to_owned();
        Self(Box::new(Inner {
            code: known_code(&raw_code, &mut details),
            message: diagnostic.message().to_owned(),
            path,
            details,
            failure: None,
            commit_failure: None,
            source: Some(Box::new(diagnostic)),
        }))
    }

    /// The error for a failed raw query: TypeDB's text, verbatim; its code
    /// as detail `provider_code`; a failed raw commit's outcome.
    pub(crate) fn from_raw(error: type_bridge_orm::session::raw::RawQueryError) -> Self {
        // The core's raw error form names the details; read them from it.
        let form = error.error_json();
        let details = form["details"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, detail)| {
                let value = &detail["value"];
                let text = || value.as_str().unwrap_or_default().to_owned();
                let detail = match detail["kind"].as_str() {
                    Some("count" | "byte_count") => text()
                        .parse::<i64>()
                        .map_or_else(|_| ErrorDetail::Text(text()), ErrorDetail::Long),
                    Some("boolean") => ErrorDetail::Boolean(value.as_bool().unwrap_or_default()),
                    Some("query_identity") => ErrorDetail::QueryIdentity(text()),
                    _ => ErrorDetail::Text(text()),
                };
                (name.clone(), detail)
            })
            .collect();
        Self(Box::new(Inner {
            code: error.error_code(),
            message: error.message.clone(),
            path: Vec::new(),
            details,
            failure: None,
            commit_failure: error.commit_failure(),
            source: Some(Box::new(error)),
        }))
    }

    /// A projected CRUD failure, as its core diagnostic reports it.
    pub(crate) fn from_projected_crud(
        error: type_bridge_orm::ProjectedCrudCompatibilityFailure,
    ) -> Self {
        Self::from_sdk(error.diagnostic().clone())
    }

    /// A failed commit, naming how it ended.
    pub(crate) fn from_commit(error: type_bridge_orm::session::staged::CommitError) -> Self {
        let mut commit = if error.remote_refusal().is_some() {
            Self::from_remote_sdk(error.diagnostic())
        } else {
            Self::from_sdk(error.diagnostic())
        };
        commit.0.source = Some(Box::new(error));
        commit
    }

    /// A staging or pending-answer refusal.
    pub(crate) fn from_pending(error: type_bridge_orm::session::staged::PendingError) -> Self {
        use type_bridge_orm::session::staged::PendingError;
        match error {
            PendingError::InvalidPlan(diagnostic) | PendingError::NotAllowedInKind(diagnostic) => {
                Self::from_contract_diagnostic(*diagnostic)
            }
            // A refused pending answer carries the server's refusal.
            PendingError::Refused { diagnostic, .. } => Self::from_remote_sdk(*diagnostic),
            error => Self::from_sdk(
                error
                    .sdk_diagnostic()
                    .expect("every other pending failure has an SDK diagnostic"),
            ),
        }
    }

    pub(crate) fn from_match(error: MatchError) -> Self {
        Self::from_sdk(type_bridge_orm::lower_match_error(&error))
    }

    /// An ORM failure of a write, a connection or a local check.
    pub(crate) fn from_orm(error: type_bridge_orm::OrmError) -> Self {
        use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
        let operation = if matches!(error, type_bridge_orm::OrmError::Connection(_)) {
            SdkProviderOperation::Connect
        } else {
            SdkProviderOperation::Write
        };
        Self::from_orm_at(error, operation)
    }

    /// An ORM failure of a provider `operation`, which names it in detail
    /// `operation`.
    pub(crate) fn from_orm_at(
        error: type_bridge_orm::OrmError,
        operation: type_bridge_contract::sdk_diagnostic::SdkProviderOperation,
    ) -> Self {
        Self::from_sdk(type_bridge_orm::lower_execution_error(error, operation))
    }

    pub(crate) fn from_hook(error: crate::hooks::HookError) -> Self {
        let code = match error {
            crate::hooks::HookError::Rejected { .. } => ErrorCode::LIFECYCLE_HOOK_REJECTED,
            crate::hooks::HookError::Internal { .. } => ErrorCode::LIFECYCLE_HOOK_FAILED,
        };
        Self::coded(code, Vec::new(), error.to_string(), Some(Box::new(error)))
    }

    pub(crate) fn projection_evidence_rejection(
        presence: SdkProjectionEvidenceSlotPresence,
    ) -> Self {
        Self::from_projected_batch(
            SdkExecutionDiagnostic::classify_detached_semantic_schema_fingerprint_rejection(
                presence,
            ),
        )
    }

    /// Place this refusal under row `ordinal` of a projected batch.
    pub(crate) fn with_projected_batch_row(mut self, ordinal: u64) -> Self {
        self.0.path.splice(
            0..0,
            [
                ErrorPathSegment::Argument("rows".to_owned()),
                ErrorPathSegment::Index(ordinal),
            ],
        );
        self
    }
}

impl Error {
    /// The code a validator or transport reported, in the table or not.
    pub(crate) fn reported_code(&self) -> &str {
        match (
            self.0.details.get("remote_code"),
            self.0.details.get("code"),
        ) {
            (Some(ErrorDetail::Text(code)), _) | (_, Some(ErrorDetail::Text(code))) => code,
            _ => self.0.code.as_str(),
        }
    }
}

#[cfg(test)]
impl Error {
    /// Whether this refuses `code` at `phase`: a stored value breaking an
    /// input rule is `stored_value_constraint_violation` naming the rule.
    pub(crate) fn is_model_refusal(&self, phase: ModelValidationPhase, code: &str) -> bool {
        let input = ErrorCode::find(code)
            .is_some_and(|known| known.category() == ErrorCategory::InvalidInput);
        if phase == ModelValidationPhase::Hydration && input {
            self.0.code == ErrorCode::STORED_VALUE_CONSTRAINT_VIOLATION
                && self.0.details.get("rule") == Some(&ErrorDetail::Text(code.to_owned()))
        } else {
            self.reported_code() == code
        }
    }

    /// The path as flat segments: a field's indexes stay on its name
    /// (`children[2]`); other indexes are their own `[index]` segment.
    pub(crate) fn flat_path(&self) -> Vec<String> {
        let mut flat: Vec<String> = Vec::new();
        let mut after_field = false;
        for segment in &self.0.path {
            match segment {
                ErrorPathSegment::Index(index) if after_field => {
                    flat.last_mut()
                        .expect("a field precedes")
                        .push_str(&format!("[{index}]"));
                }
                ErrorPathSegment::Index(index) => flat.push(format!("[{index}]")),
                ErrorPathSegment::Field(name) => {
                    flat.push(name.clone());
                    after_field = true;
                    continue;
                }
                ErrorPathSegment::Argument(name) | ErrorPathSegment::Identifier(name) => {
                    flat.push(name.clone());
                }
                _ => {}
            }
            after_field = matches!(segment, ErrorPathSegment::Index(_)) && after_field;
        }
        flat
    }

    /// The refused rule: a stored value's `rule`, else the reported code.
    pub(crate) fn rule(&self) -> &str {
        match self.0.details.get("rule") {
            Some(ErrorDetail::Text(rule)) => rule,
            _ => self.reported_code(),
        }
    }
}

/// The table code for a locally raised `code`. Every code TypeBridge
/// raises is in the table (a source scan checks it); one that is not is a
/// TypeBridge bug, reported as `internal_failure` with the code in detail
/// `code`.
fn known_code(code: &str, details: &mut BTreeMap<String, ErrorDetail>) -> ErrorCode {
    ErrorCode::find(code).unwrap_or_else(|| {
        details.insert("code".into(), ErrorDetail::Text(code.to_owned()));
        ErrorCode::INTERNAL_FAILURE
    })
}

/// The table code for a `code` a server or an application transport sent;
/// one the table lacks is `remote_code_unknown`, with the code in detail
/// `remote_code`.
fn remote_code(code: &str, details: &mut BTreeMap<String, ErrorDetail>) -> ErrorCode {
    ErrorCode::find(code).unwrap_or_else(|| {
        details.insert("remote_code".into(), ErrorDetail::Text(code.to_owned()));
        ErrorCode::REMOTE_CODE_UNKNOWN
    })
}

impl From<type_bridge_orm::session::staged::CommitError> for Error {
    fn from(error: type_bridge_orm::session::staged::CommitError) -> Self {
        Self::from_commit(error)
    }
}

impl From<type_bridge_orm::session::staged::PendingError> for Error {
    fn from(error: type_bridge_orm::session::staged::PendingError) -> Self {
        Self::from_pending(error)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Error")
            .field("category", &self.category())
            .field("code", &self.0.code)
            .field("message", &self.0.message)
            .field("path", &self.0.path)
            .field("details", &self.0.details)
            .field("failure", &self.0.failure)
            .field("commit_failure", &self.0.commit_failure)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.0.code, self.0.message)
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.0
            .source
            .as_deref()
            .map(|source| source as &(dyn StdError + 'static))
    }
}

fn flatten_sdk_path(segment: &SdkDiagnosticPathSegment) -> String {
    match segment {
        SdkDiagnosticPathSegment::Argument(value) => value.as_str().to_owned(),
        SdkDiagnosticPathSegment::Index(value) => format!("[{value}]"),
        SdkDiagnosticPathSegment::Type(_) => "type".into(),
        SdkDiagnosticPathSegment::Field(value) => value.attribute().label().as_str().to_owned(),
        SdkDiagnosticPathSegment::Role(value) => value.label().as_str().to_owned(),
        SdkDiagnosticPathSegment::Query(value) => value.as_str().to_owned(),
        SdkDiagnosticPathSegment::QueryBinding(value) => format!("binding[{value}]"),
        SdkDiagnosticPathSegment::QueryField { owner, name } => {
            format!("{}.{}", owner.as_str(), name.as_str())
        }
        SdkDiagnosticPathSegment::QueryRole { owner, name } => {
            format!("{}.{}", owner.as_str(), name.as_str())
        }
        SdkDiagnosticPathSegment::QueryRoleEdge(value) => format!("role_edge[{value}]"),
        SdkDiagnosticPathSegment::QueryOutputSlot(value) => format!("output[{value}]"),
        SdkDiagnosticPathSegment::QueryOutputName(value)
        | SdkDiagnosticPathSegment::ContractField(value)
        | SdkDiagnosticPathSegment::ContractIdentity(value) => value.as_str().to_owned(),
        _ => "diagnostic".into(),
    }
}

fn typed_sdk_path(segment: &SdkDiagnosticPathSegment) -> ErrorPathSegment {
    match segment {
        SdkDiagnosticPathSegment::Argument(value) => {
            ErrorPathSegment::Field(value.as_str().to_owned())
        }
        SdkDiagnosticPathSegment::Index(value) => ErrorPathSegment::Index(*value),
        SdkDiagnosticPathSegment::Type(value) => ErrorPathSegment::Identifier(format!(
            "{}:{}",
            match value.kind() {
                type_bridge_contract::id::TypeKind::Entity => "entity",
                type_bridge_contract::id::TypeKind::Relation => "relation",
                type_bridge_contract::id::TypeKind::Attribute => "attribute",
                type_bridge_contract::id::TypeKind::Struct => "struct",
            },
            value.label().as_str()
        )),
        SdkDiagnosticPathSegment::Field(value) => ErrorPathSegment::Identifier(format!(
            "{}:{}",
            value.owner().label().as_str(),
            value.attribute().label().as_str()
        )),
        SdkDiagnosticPathSegment::Role(value) => ErrorPathSegment::Identifier(format!(
            "{}:{}",
            value.declaring_relation().as_str(),
            value.label().as_str()
        )),
        SdkDiagnosticPathSegment::Query(value) => {
            ErrorPathSegment::Query(acceptance_path_kind(*value))
        }
        SdkDiagnosticPathSegment::QueryBinding(value) => ErrorPathSegment::QueryBinding(*value),
        SdkDiagnosticPathSegment::QueryField { owner, name } => ErrorPathSegment::QueryField {
            owner: owner.as_str().to_owned(),
            name: name.as_str().to_owned(),
        },
        SdkDiagnosticPathSegment::QueryRole { owner, name } => ErrorPathSegment::QueryRole {
            owner: owner.as_str().to_owned(),
            name: name.as_str().to_owned(),
        },
        SdkDiagnosticPathSegment::QueryRoleEdge(value) => ErrorPathSegment::QueryRoleEdge(*value),
        SdkDiagnosticPathSegment::QueryOutputSlot(value) => {
            ErrorPathSegment::QueryOutputSlot(*value)
        }
        SdkDiagnosticPathSegment::QueryOutputName(value) => {
            ErrorPathSegment::QueryOutputName(value.as_str().to_owned())
        }
        SdkDiagnosticPathSegment::ContractField(value) => {
            ErrorPathSegment::ContractField(value.as_str().to_owned())
        }
        SdkDiagnosticPathSegment::ContractIdentity(value) => {
            ErrorPathSegment::ContractIdentity(value.as_str().to_owned())
        }
        _ => ErrorPathSegment::Identifier("diagnostic".into()),
    }
}

fn typed_projected_batch_path(segment: &SdkDiagnosticPathSegment) -> ErrorPathSegment {
    match segment {
        SdkDiagnosticPathSegment::Argument(value) => {
            ErrorPathSegment::Argument(value.as_str().to_owned())
        }
        other => typed_sdk_path(other),
    }
}

fn append_generated_path_segment(path: &mut Vec<ErrorPathSegment>, segment: &str) {
    let Some(first_index) = segment.find('[') else {
        path.push(ErrorPathSegment::Field(segment.to_owned()));
        return;
    };
    let mut parsed = Vec::new();
    if first_index > 0 {
        parsed.push(ErrorPathSegment::Field(segment[..first_index].to_owned()));
    }
    let mut remainder = &segment[first_index..];
    while remainder.starts_with('[') {
        let Some(end) = remainder.find(']') else {
            path.push(ErrorPathSegment::Field(segment.to_owned()));
            return;
        };
        let Ok(index) = remainder[1..end].parse::<u64>() else {
            path.push(ErrorPathSegment::Field(segment.to_owned()));
            return;
        };
        parsed.push(ErrorPathSegment::Index(index));
        remainder = &remainder[end + 1..];
    }
    if !remainder.is_empty() || parsed.is_empty() {
        path.push(ErrorPathSegment::Field(segment.to_owned()));
    } else {
        path.extend(parsed);
    }
}

fn flatten_sdk_detail(value: &SdkDiagnosticDetailValue) -> ErrorDetail {
    match value {
        SdkDiagnosticDetailValue::ExecutionTimeline(value) => {
            ErrorDetail::ExecutionTimeline(value.clone())
        }
        SdkDiagnosticDetailValue::Boolean(value) => ErrorDetail::Boolean(*value),
        SdkDiagnosticDetailValue::Count(value) | SdkDiagnosticDetailValue::ByteCount(value) => {
            i64::try_from(*value)
                .map_or_else(|_| ErrorDetail::Text(value.to_string()), ErrorDetail::Long)
        }
        SdkDiagnosticDetailValue::Capability(value) => ErrorDetail::Text(value.as_str().to_owned()),
        SdkDiagnosticDetailValue::ValueType(value) => ErrorDetail::Text(value.as_str().to_owned()),
        SdkDiagnosticDetailValue::Type(value) => {
            ErrorDetail::Text(value.label().as_str().to_owned())
        }
        SdkDiagnosticDetailValue::Field(value) => {
            ErrorDetail::Text(value.attribute().label().as_str().to_owned())
        }
        SdkDiagnosticDetailValue::Role(value) => {
            ErrorDetail::Text(value.label().as_str().to_owned())
        }
        SdkDiagnosticDetailValue::Fingerprint(value) => ErrorDetail::Text(value.digest().to_hex()),
        SdkDiagnosticDetailValue::ProviderOperation(value) => {
            ErrorDetail::Text(value.as_str().to_owned())
        }
        SdkDiagnosticDetailValue::CommitOutcome(value) => {
            ErrorDetail::Text(value.as_str().to_owned())
        }
        SdkDiagnosticDetailValue::Signed(value) => ErrorDetail::Long(*value),
        SdkDiagnosticDetailValue::Code(value) => ErrorDetail::Text(value.as_str().to_owned()),
        SdkDiagnosticDetailValue::QueryIdentity(value) => {
            ErrorDetail::QueryIdentity(value.as_str().to_owned())
        }
        SdkDiagnosticDetailValue::QueryIdentityList(values) => ErrorDetail::QueryIdentityList(
            values
                .iter()
                .map(|value| value.as_str().to_owned())
                .collect(),
        ),
        _ => ErrorDetail::Text("diagnostic".into()),
    }
}

const fn acceptance_path_kind(value: SdkQueryDiagnosticPathKind) -> QueryDiagnosticPathKind {
    match value {
        SdkQueryDiagnosticPathKind::Request => QueryDiagnosticPathKind::Request,
        SdkQueryDiagnosticPathKind::Plan => QueryDiagnosticPathKind::Plan,
        SdkQueryDiagnosticPathKind::Operation => QueryDiagnosticPathKind::Operation,
        SdkQueryDiagnosticPathKind::Predicate => QueryDiagnosticPathKind::Predicate,
        SdkQueryDiagnosticPathKind::Output => QueryDiagnosticPathKind::Output,
        SdkQueryDiagnosticPathKind::ProviderEvidence => QueryDiagnosticPathKind::ProviderEvidence,
        SdkQueryDiagnosticPathKind::Result => QueryDiagnosticPathKind::Result,
        _ => QueryDiagnosticPathKind::Result,
    }
}

/// Convenience Result type for the TypeBridge client.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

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
        let diagnostic = SdkExecutionDiagnostic::internal_failure()
            .try_with_detail(
                type_bridge_contract::sdk_diagnostic::SdkDiagnosticName::new("execution_timeline")
                    .unwrap(),
                SdkDiagnosticDetailValue::ExecutionTimeline(timeline.clone()),
            )
            .unwrap();
        let error = Error::from_sdk(diagnostic);
        assert_eq!(
            error.details().get("execution_timeline"),
            Some(&ErrorDetail::ExecutionTimeline(timeline))
        );
    }

    #[test]
    fn a_commit_failure_names_its_outcome_and_hides_provider_text() {
        for (certainty, expected) in [
            (
                type_bridge_orm::CommitFailureCertainty::DefinitelyAborted,
                CommitFailure::Rejected,
            ),
            (
                type_bridge_orm::CommitFailureCertainty::Unknown,
                CommitFailure::OutcomeUnknown,
            ),
        ] {
            let diagnostic = type_bridge_orm::lower_classified_commit_error(
                type_bridge_orm::ClassifiedCommitError::Driver {
                    certainty,
                    message: "SECRET_SENTINEL".into(),
                },
            );
            let error = Error::from_orm(type_bridge_orm::OrmError::ExecutionDiagnostic(Box::new(
                diagnostic.clone(),
            )));
            assert_eq!(error.category(), ErrorCategory::Transaction);
            assert_eq!(error.code(), diagnostic.code().as_str());
            assert_eq!(error.commit_failure(), Some(expected));
            assert_eq!(
                error.retry_safe(),
                expected != CommitFailure::OutcomeUnknown
            );
            assert!(!error.details().contains_key("commit_outcome"));
            assert!(!format!("{error} {error:?}").contains("SECRET_SENTINEL"));
        }
    }

    #[test]
    fn a_typed_conflict_is_a_commit_conflict() {
        use type_bridge_contract::failure::{LockKind, Phase, Reason};
        let failure = Failure::Rejected {
            phase: Phase::Commit,
            reason: Reason::Conflict {
                lock: LockKind::Exclusive,
            },
            op_index: Some(3),
        };
        let error = Error::from_sdk(SdkExecutionDiagnostic::from_failure(
            &failure,
            Default::default(),
        ));
        assert_eq!(error.failure(), Some(&failure));
        assert_eq!(error.commit_failure(), Some(CommitFailure::Conflict));
        assert_eq!(error.category(), ErrorCategory::Transaction);
        assert!(error.retry_safe());
    }

    #[test]
    fn a_stored_value_names_the_input_rule_it_broke() {
        let input = Error::model_validation(
            ModelValidationPhase::Input,
            ErrorCode::WRONG_SCALAR_DOMAIN,
            vec!["score".into()],
            "wrong domain",
            None,
        );
        assert_eq!(input.code(), ErrorCode::WRONG_SCALAR_DOMAIN);
        assert_eq!(input.category(), ErrorCategory::InvalidInput);
        let stored = Error::model_validation(
            ModelValidationPhase::Hydration,
            ErrorCode::WRONG_SCALAR_DOMAIN,
            vec!["score".into()],
            "wrong domain",
            None,
        );
        assert_eq!(stored.code(), ErrorCode::STORED_VALUE_CONSTRAINT_VIOLATION);
        assert_eq!(stored.category(), ErrorCategory::Integrity);
        assert_eq!(
            stored.details().get("rule"),
            Some(&ErrorDetail::Text("wrong_scalar_domain".into()))
        );
        assert_eq!(stored.path(), [ErrorPathSegment::Field("score".into())]);
    }

    #[test]
    fn a_remote_code_outside_the_table_is_kept_as_a_detail() {
        let known = Error::remote("resource_in_use", "busy", None);
        assert_eq!(known.code(), ErrorCode::RESOURCE_IN_USE);
        assert!(known.details().is_empty());
        let unknown = Error::remote("remote_transport", "connection reset", None);
        assert_eq!(unknown.code(), ErrorCode::REMOTE_CODE_UNKNOWN);
        assert_eq!(unknown.category(), ErrorCategory::Provider);
        assert_eq!(
            unknown.details().get("remote_code"),
            Some(&ErrorDetail::Text("remote_transport".into()))
        );
        assert_eq!(unknown.message(), "connection reset");
        assert_eq!(unknown.to_string(), "remote_code_unknown: connection reset");
        assert_eq!(unknown.commit_failure(), None);
        let lost = Error::remote("commit_outcome_unknown", "reply lost", None);
        assert_eq!(lost.commit_failure(), Some(CommitFailure::OutcomeUnknown));
        assert!(!lost.retry_safe());
        let refused = Error::remote("commit_definitely_aborted", "STC2", None);
        assert_eq!(refused.commit_failure(), Some(CommitFailure::Rejected));
        assert!(refused.retry_safe());
    }

    #[test]
    fn a_server_refusal_under_an_unknown_code_is_remote_code_unknown() {
        use type_bridge_contract::sdk_diagnostic::{SdkDiagnosticCode, SdkDiagnosticMessage};
        let refusal = SdkExecutionDiagnostic::transaction_failure(
            SdkDiagnosticCode::new("application_policy_refusal").unwrap(),
            SdkDiagnosticMessage::new("The server refused the staged transaction").unwrap(),
        );
        let error = Error::from_pending(type_bridge_orm::session::staged::PendingError::Refused {
            op_index: None,
            diagnostic: Box::new(refusal.clone()),
        });
        assert_eq!(error.code(), ErrorCode::REMOTE_CODE_UNKNOWN);
        assert_eq!(
            error.details().get("remote_code"),
            Some(&ErrorDetail::Text("application_policy_refusal".into()))
        );
        // The same unknown code raised locally is a TypeBridge bug.
        assert_eq!(Error::from_sdk(refusal).code(), ErrorCode::INTERNAL_FAILURE);
    }

    #[test]
    fn a_raw_refusal_after_an_unknown_commit_is_not_retry_safe() {
        let error = Error::from_raw(type_bridge_orm::session::raw::RawQueryError {
            details: None,
            code: "raw_transaction_closed".into(),
            message: "closed".into(),
            status: 400,
            provider_code: None,
            commit_outcome: None,
            outcome_unknown: true,
        });
        assert_eq!(error.code(), ErrorCode::RAW_TRANSACTION_CLOSED);
        assert_eq!(error.commit_failure(), None);
        assert!(!error.retry_safe());
    }

    #[test]
    fn a_local_code_outside_the_table_is_an_internal_failure() {
        let error = Error::named("not_a_table_code", "bug", None);
        assert_eq!(error.code(), ErrorCode::INTERNAL_FAILURE);
        assert_eq!(
            error.details().get("code"),
            Some(&ErrorDetail::Text("not_a_table_code".into()))
        );
        assert!(!error.details().contains_key("remote_code"));
    }

    #[test]
    fn an_sdk_refusal_keeps_its_own_text_and_a_query_refusal_its_code_text() {
        use type_bridge_contract::sdk_diagnostic::{
            SdkDiagnosticCode, SdkDiagnosticMessage, SdkQueryDiagnosticCategory,
        };
        let own = Error::from_sdk(SdkExecutionDiagnostic::invalid_input(
            SdkDiagnosticCode::new("thing_deleted").unwrap(),
            SdkDiagnosticMessage::new("A deleted snapshot, as the site words it").unwrap(),
        ));
        assert_eq!(own.message(), "A deleted snapshot, as the site words it");
        let query = Error::from_sdk(SdkExecutionDiagnostic::query_failure(
            SdkQueryDiagnosticCategory::InvalidPlan,
            SdkDiagnosticCode::new("query_plan_duration_range").unwrap(),
        ));
        assert_eq!(
            query.message(),
            ErrorCode::QUERY_PLAN_DURATION_RANGE.message()
        );
    }
}

#[cfg(all(test, feature = "typedb"))]
#[path = "../../../../tests/support/typed_failure_live.rs"]
mod typed_failure_live;
#[cfg(all(test, feature = "typedb"))]
#[tokio::test]
#[ignore = "requires an owned TypeDB 3.13.6 container and failure-smoke environment"]
async fn live_provider_failures_reach_rust_error() {
    for (case, error) in typed_failure_live::observations("tb_failure_rust").await {
        let error = Error::from_sdk(typed_failure_live::diagnostic(error));
        let failure = error.failure().expect("typed failure retained by SDK");
        assert_eq!(error.retry_safe(), case != "paused");
        assert_eq!(failure.retry_safe(), case != "paused");
        assert!(!format!("{error} {error:?}").contains("SECRET_SENTINEL"));
        println!("{case}: {}", failure.host_json());
    }
}
