//! Redacted lowering into the binding-neutral SDK execution diagnostic.

use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticDetailValue, DiagnosticPathSegment};
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::sdk_diagnostic::{
    SdkCommitFailureOutcome, SdkDiagnosticDetailValue, SdkDiagnosticMessage, SdkDiagnosticName,
    SdkDiagnosticPathSegment, SdkExecutionDiagnostic, SdkProviderOperation,
    SdkQueryDiagnosticIdentity, SdkQueryDiagnosticPathKind,
};
use type_bridge_core_lib::version::VersionError;

use crate::_schema::SchemaError;
use crate::error::{ClassifiedCommitError, CommitFailureCertainty, OrmError};
use crate::hooks::HookError;
use crate::match_request::result_validation::exactly_one_cardinality_error;
use crate::match_request::selected_result_executor::released_plan_execution_error;
use crate::match_request::{MatchError, MatchErrorDetailValue, MatchErrorPathSegment};

pub(crate) fn lower_orm_error(
    error: &OrmError,
    provider_operation: SdkProviderOperation,
) -> SdkExecutionDiagnostic {
    crate::execution_phases::annotate(orm_diagnostic(error, provider_operation))
}

/// Freeze the clock once, while the writer still owns the transaction.
/// Keep the original ORM error whenever no phase facts had to be added.
pub(crate) fn capture_write_failure(error: OrmError) -> (OrmError, SdkExecutionDiagnostic) {
    let base = orm_diagnostic(&error, SdkProviderOperation::Write);
    let cause = crate::execution_phases::annotate(base.clone());
    let error = if cause == base {
        error
    } else {
        OrmError::ExecutionDiagnostic(Box::new(cause.clone()))
    };
    (error, cause)
}

fn orm_diagnostic(
    error: &OrmError,
    provider_operation: SdkProviderOperation,
) -> SdkExecutionDiagnostic {
    if let OrmError::ExecutionDiagnostic(diagnostic) = error {
        return (**diagnostic).clone();
    }
    let base = lower_orm_error_base(error, provider_operation);
    match error.failure() {
        Some(failure) if failure.names_unknown_schema() => {
            SdkExecutionDiagnostic::from_failure(&failure, Default::default())
        }
        Some(failure) => base.with_failure(&failure, Default::default()),
        None => base,
    }
}

fn lower_orm_error_base(
    error: &OrmError,
    provider_operation: SdkProviderOperation,
) -> SdkExecutionDiagnostic {
    match error {
        OrmError::ExecutionDiagnostic(error) => (**error).clone(),
        OrmError::Match(error) => lower_match_error(error),
        OrmError::UnsupportedVersion(error) => match error {
            VersionError::Probe(_) | VersionError::Parse(_) => {
                SdkExecutionDiagnostic::provider_failure(provider_operation)
            }
            VersionError::Unsupported { .. }
            | VersionError::BandMismatch { .. }
            | VersionError::EmbeddedUnavailable { .. }
            | VersionError::ProtocolRefused { .. } => SdkExecutionDiagnostic::new(
                ErrorCode::PROVIDER_VERSION_UNSUPPORTED,
                sdk_message("The provider version is outside the supported execution window"),
            ),
        },
        OrmError::Connection(_) | OrmError::QueryExecution(_) => {
            let diagnostic = SdkExecutionDiagnostic::provider_failure(provider_operation);
            match error.provider_code() {
                Some(code) => diagnostic.with_provider_code(&code),
                None => diagnostic,
            }
        }
        // The runtime retains the operation and structural server code in this redacted carrier.
        OrmError::Transaction(message)
            if message.starts_with("Failed to open transaction: [SRV3]") =>
        {
            SdkExecutionDiagnostic::from_code(ErrorCode::DATABASE_NOT_FOUND)
        }
        OrmError::Transaction(_) => SdkExecutionDiagnostic::new(
            ErrorCode::TRANSACTION_STATE_INVALID,
            sdk_message("The transaction state does not permit the requested operation"),
        ),
        OrmError::Hydration { .. } => stored_value_diagnostic(
            ErrorCode::PROVIDER_HYDRATION_FAILED,
            "Provider evidence could not be hydrated as the projected model",
        ),
        OrmError::NotFound(_) => SdkExecutionDiagnostic::new(
            ErrorCode::THING_NOT_FOUND,
            sdk_message("No exact projected thing exists for the supplied identity"),
        ),
        OrmError::InvalidFilter(_) => SdkExecutionDiagnostic::new(
            ErrorCode::INVALID_OPERATION_INPUT,
            sdk_message("The operation input does not satisfy the projected model contract"),
        ),
        OrmError::DescriptorValidation { .. }
        | OrmError::DescriptorConflict { .. }
        | OrmError::DescriptorNotFound(_) => stored_value_diagnostic(
            ErrorCode::RUNTIME_PROJECTION_MISMATCH,
            "Runtime descriptor state does not match the installed projection",
        ),
        OrmError::Compilation(_) | OrmError::Serialization(_) => {
            SdkExecutionDiagnostic::internal_failure()
        }
        OrmError::Schema(error) => match error {
            SchemaError::Validation { .. } | SchemaError::Conflict { .. } => {
                stored_value_diagnostic(
                    ErrorCode::SCHEMA_AUTHORITY_MISMATCH,
                    "Schema authority does not match the installed runtime projection",
                )
            }
        },
        OrmError::Hook(error) => match error {
            HookError::Rejected { .. } => SdkExecutionDiagnostic::new(
                ErrorCode::OPERATION_REJECTED,
                sdk_message("The operation was rejected before provider completion"),
            ),
            HookError::Internal { .. } => SdkExecutionDiagnostic::internal_failure(),
        },
    }
}

/// Construct the stable cross-binding diagnostic for an explicitly closed
/// generated-query resource.
///
/// The helper is binding-neutral so Rust, Node, Python, and native adapters do
/// not invent different categories, codes, or messages for the same lifecycle
/// fence.
#[doc(hidden)]
#[must_use]
pub fn query_resource_closed_diagnostic() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::QUERY_RESOURCE_CLOSED,
        sdk_message("The generated query resource is closed"),
    )
}

/// A query rejection with only a classified commit error reports the commit as a write.
pub(crate) fn lower_commit_error(error: &ClassifiedCommitError) -> SdkExecutionDiagnostic {
    if let ClassifiedCommitError::Orm(OrmError::ExecutionDiagnostic(cause)) = error {
        return (**cause).clone();
    }
    if let Some(failure) = error.failure() {
        return SdkExecutionDiagnostic::from_failure(&failure, Default::default());
    }
    let outcome = match error {
        ClassifiedCommitError::Driver {
            certainty: CommitFailureCertainty::DefinitelyAborted,
            ..
        } => SdkCommitFailureOutcome::DefinitelyAborted,
        ClassifiedCommitError::Driver {
            certainty: CommitFailureCertainty::Unknown,
            ..
        }
        | ClassifiedCommitError::Orm(_) => SdkCommitFailureOutcome::Unknown,
    };
    SdkExecutionDiagnostic::commit_failure(outcome)
}

/// Lower one ORM execution failure into the stable redacted SDK diagnostic.
///
/// This hidden cross-binding seam intentionally consumes and discards the
/// provider cause so ABI implementations cannot accidentally expose it.
#[doc(hidden)]
#[must_use]
pub fn lower_execution_error(
    error: OrmError,
    provider_operation: SdkProviderOperation,
) -> SdkExecutionDiagnostic {
    lower_orm_error(&error, provider_operation)
}

/// Lower one classified commit failure into the stable redacted SDK diagnostic.
///
/// The returned value retains commit certainty but never provider text.
#[doc(hidden)]
#[must_use]
pub fn lower_classified_commit_error(error: ClassifiedCommitError) -> SdkExecutionDiagnostic {
    lower_commit_error(&error)
}

/// Lower one canonical typed-query failure without collapsing its stable
/// category, code, typed path, or admissible deterministic details.
///
/// Provider/category messages are discarded. Detail keys that may contain
/// parser causes, credentials, query values, endpoints, or other free text are
/// omitted rather than flattened into the SDK diagnostic.
#[doc(hidden)]
#[must_use]
pub fn lower_match_error(error: &MatchError) -> SdkExecutionDiagnostic {
    let mut diagnostic = if error.code().as_str() == "generated_token_package_mismatch" {
        SdkExecutionDiagnostic::generated_token_package_mismatch()
    } else {
        // A query refusal reads its code's table text.
        SdkExecutionDiagnostic::from_code(error.code())
    };
    for segment in error.path().segments() {
        let Some(segment) = lower_match_path(segment) else {
            return SdkExecutionDiagnostic::internal_failure();
        };
        diagnostic = diagnostic
            .try_at(segment)
            .expect("canonical match paths fit the SDK path ceiling");
    }
    for (key, value) in error.details() {
        let Ok(key) = SdkDiagnosticName::new(key.clone()) else {
            continue;
        };
        let Some(value) = lower_match_detail(error.code().as_str(), key.as_str(), value) else {
            continue;
        };
        diagnostic = diagnostic
            .try_with_detail(key, value)
            .expect("canonical match details fit the SDK detail ceiling");
    }
    diagnostic
}

/// Lower one authenticated remote-query diagnostic into the stable SDK
/// diagnostic without retaining its dynamic message or arbitrary text.
///
/// Internal model-executor codes first regain their released compatibility
/// surface. Other canonical codes, category-equivalent query classification,
/// typed paths, numeric/Boolean details, and closed identity details survive.
/// Invalid path identities or bounded SDK collection overflow fail closed as
/// an internal diagnostic instead of publishing a structurally incomplete
/// error.
#[doc(hidden)]
#[must_use]
pub fn lower_remote_query_diagnostic(error: Diagnostic) -> SdkExecutionDiagnostic {
    if error.code().as_str() == "query_model_exactly_one" {
        let Some(actual) = error.details().get("actual").and_then(|value| match value {
            DiagnosticDetailValue::Long(value) => usize::try_from(*value).ok(),
            DiagnosticDetailValue::Text(_)
            | DiagnosticDetailValue::Boolean(_)
            | DiagnosticDetailValue::TextList(_) => None,
        }) else {
            return SdkExecutionDiagnostic::internal_failure();
        };
        let Some(error) = exactly_one_cardinality_error(actual) else {
            return SdkExecutionDiagnostic::internal_failure();
        };
        return lower_match_error(&error);
    }

    if error.code().as_str().starts_with("query_model_") {
        return lower_match_error(&released_plan_execution_error(&error));
    }

    let mut diagnostic = SdkExecutionDiagnostic::from_code(error.code());
    for segment in error.path().segments() {
        let segment = match segment {
            DiagnosticPathSegment::Field(value) => {
                let Ok(value) = SdkQueryDiagnosticIdentity::new(value.clone()) else {
                    return SdkExecutionDiagnostic::internal_failure();
                };
                SdkDiagnosticPathSegment::ContractField(value)
            }
            DiagnosticPathSegment::Index(index) => SdkDiagnosticPathSegment::Index(*index),
            DiagnosticPathSegment::Identifier(value) => {
                let Ok(value) = SdkQueryDiagnosticIdentity::new(value.clone()) else {
                    return SdkExecutionDiagnostic::internal_failure();
                };
                SdkDiagnosticPathSegment::ContractIdentity(value)
            }
        };
        let Ok(next) = diagnostic.try_at(segment) else {
            return SdkExecutionDiagnostic::internal_failure();
        };
        diagnostic = next;
    }
    with_contract_details(diagnostic, &error)
}

/// Copy a contract refusal's admissible details onto its SDK diagnostic.
///
/// Free text, such as a parser cause or a query value, is omitted. Details
/// that do not fit the SDK ceiling fail closed as an internal diagnostic.
#[doc(hidden)]
#[must_use]
pub fn with_contract_details(
    mut diagnostic: SdkExecutionDiagnostic,
    error: &Diagnostic,
) -> SdkExecutionDiagnostic {
    for (key, value) in error.details() {
        let Ok(name) = SdkDiagnosticName::new(key.clone()) else {
            continue;
        };
        let Some(value) = lower_remote_detail(error.code().as_str(), name.as_str(), value) else {
            continue;
        };
        let Ok(next) = diagnostic.try_with_detail(name, value) else {
            return SdkExecutionDiagnostic::internal_failure();
        };
        diagnostic = next;
    }
    diagnostic
}

fn lower_remote_detail(
    code: &str,
    key: &str,
    value: &DiagnosticDetailValue,
) -> Option<SdkDiagnosticDetailValue> {
    match value {
        DiagnosticDetailValue::Long(value) => {
            if matches!(key, "actual" | "maximum") && type_bridge_contract::execution_limits::message(code).is_some() {
                return type_bridge_contract::execution_limits::measurement_value(code, u64::try_from(*value).ok()?);
            }
            Some(SdkDiagnosticDetailValue::Signed(*value))
        }
        DiagnosticDetailValue::Boolean(value) => {
            Some(SdkDiagnosticDetailValue::Boolean(*value))
        }
        DiagnosticDetailValue::Text(value) if key == "reason" && matches!(value.as_str(),"nonce" | "request") => {
            SdkQueryDiagnosticIdentity::new(value.clone()).ok().map(SdkDiagnosticDetailValue::QueryIdentity)
        }
        DiagnosticDetailValue::Text(value) if is_admissible_remote_identity_detail(key) => {
            SdkQueryDiagnosticIdentity::new(value.clone())
                .ok()
                .map(SdkDiagnosticDetailValue::QueryIdentity)
        }
        DiagnosticDetailValue::TextList(values)
            if is_admissible_remote_identity_list_detail(key)
                && values.len()
                    <= type_bridge_contract::sdk_diagnostic::MAX_SDK_QUERY_DIAGNOSTIC_IDENTITY_LIST =>
        {
            values
                .iter()
                .cloned()
                .map(SdkQueryDiagnosticIdentity::new)
                .collect::<Result<Vec<_>, _>>()
                .ok()
                .map(SdkDiagnosticDetailValue::QueryIdentityList)
        }
        DiagnosticDetailValue::Text(_) | DiagnosticDetailValue::TextList(_) => None,
    }
}

fn is_admissible_remote_identity_detail(key: &str) -> bool {
    matches!(
        key,
        "actual"
            | "actual_category"
            | "actual_type_label"
            | "actual_value_type"
            | "binding"
            | "capability"
            | "concrete"
            | "declared"
            | "descriptor"
            | "expected"
            | "field_name"
            | "field_owner"
            | "format"
            | "identity_kind"
            | "limit"
            | "source"
            | "operation"
            | "remote_code"
            | "result_kind"
            | "scope"
            | "subject"
    )
}

fn is_admissible_remote_identity_list_detail(key: &str) -> bool {
    matches!(
        key,
        "allowed"
            | "allowed_type_domains"
            | "expected"
            | "missing"
            | "required"
            | "unexpected_fields"
            | "unreachable_bindings"
    )
}

fn lower_match_path(segment: &MatchErrorPathSegment) -> Option<SdkDiagnosticPathSegment> {
    Some(match segment {
        MatchErrorPathSegment::Request => {
            SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Request)
        }
        MatchErrorPathSegment::Plan => {
            SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Plan)
        }
        MatchErrorPathSegment::Operation => {
            SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Operation)
        }
        MatchErrorPathSegment::Predicate => {
            SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Predicate)
        }
        MatchErrorPathSegment::Output => {
            SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Output)
        }
        MatchErrorPathSegment::ProviderEvidence => {
            SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::ProviderEvidence)
        }
        MatchErrorPathSegment::Result => {
            SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Result)
        }
        MatchErrorPathSegment::Binding(binding) => {
            SdkDiagnosticPathSegment::QueryBinding(binding.get())
        }
        MatchErrorPathSegment::Field(field) => SdkDiagnosticPathSegment::QueryField {
            owner: SdkQueryDiagnosticIdentity::new(field.owner.as_str()).ok()?,
            name: SdkQueryDiagnosticIdentity::new(field.name.clone()).ok()?,
        },
        MatchErrorPathSegment::Role(role) => SdkDiagnosticPathSegment::QueryRole {
            owner: SdkQueryDiagnosticIdentity::new(role.owner.as_str()).ok()?,
            name: SdkQueryDiagnosticIdentity::new(role.name.clone()).ok()?,
        },
        MatchErrorPathSegment::RoleEdge(edge) => {
            SdkDiagnosticPathSegment::QueryRoleEdge(edge.get())
        }
        MatchErrorPathSegment::OutputSlot(slot) => {
            SdkDiagnosticPathSegment::QueryOutputSlot(u64::try_from(*slot).ok()?)
        }
        MatchErrorPathSegment::OutputName(name) => SdkDiagnosticPathSegment::QueryOutputName(
            SdkQueryDiagnosticIdentity::new(name.clone()).ok()?,
        ),
        MatchErrorPathSegment::Index(index) => {
            SdkDiagnosticPathSegment::Index(u64::try_from(*index).ok()?)
        }
    })
}

fn lower_match_detail(
    code: &str,
    key: &str,
    value: &MatchErrorDetailValue,
) -> Option<SdkDiagnosticDetailValue> {
    match value {
        MatchErrorDetailValue::Unsigned(value) => {
            if matches!(key, "actual" | "maximum")
                && let Some(measured) =
                    type_bridge_contract::execution_limits::measurement_value(code, *value)
            {
                return Some(measured);
            }
            if key.ends_with("_bytes") {
                Some(SdkDiagnosticDetailValue::ByteCount(*value))
            } else {
                Some(SdkDiagnosticDetailValue::Count(*value))
            }
        }
        MatchErrorDetailValue::Signed(value) => Some(SdkDiagnosticDetailValue::Signed(*value)),
        MatchErrorDetailValue::Boolean(value) => Some(SdkDiagnosticDetailValue::Boolean(*value)),
        MatchErrorDetailValue::Text(value) if is_admissible_query_identity_detail(key) => {
            SdkQueryDiagnosticIdentity::new(value.clone())
                .ok()
                .map(SdkDiagnosticDetailValue::QueryIdentity)
        }
        MatchErrorDetailValue::TextList(values)
            if is_admissible_query_identity_list_detail(key) =>
        {
            if values.len()
                > type_bridge_contract::sdk_diagnostic::MAX_SDK_QUERY_DIAGNOSTIC_IDENTITY_LIST
            {
                return None;
            }
            values
                .iter()
                .cloned()
                .map(SdkQueryDiagnosticIdentity::new)
                .collect::<Result<Vec<_>, _>>()
                .ok()
                .map(SdkDiagnosticDetailValue::QueryIdentityList)
        }
        MatchErrorDetailValue::Text(_) | MatchErrorDetailValue::TextList(_) => None,
    }
}

fn is_admissible_query_identity_detail(key: &str) -> bool {
    matches!(
        key,
        "actual"
            | "actual_category"
            | "actual_type_label"
            | "actual_value_type"
            | "binding"
            | "capability"
            | "concrete"
            | "declared"
            | "descriptor"
            | "expected"
            | "field_name"
            | "field_owner"
            | "identity_kind"
            | "limit"
            | "scope"
            | "source"
    )
}

fn is_admissible_query_identity_list_detail(key: &str) -> bool {
    matches!(
        key,
        "allowed_type_domains" | "missing" | "unexpected_fields" | "unreachable_bindings"
    )
}

/// Map a plan-answer diagnostic to a match error under its code.
pub(crate) fn plan_answer_error(diagnostic: Diagnostic) -> OrmError {
    crate::match_request::MatchError::new(diagnostic.code(), diagnostic.message()).into()
}

fn stored_value_diagnostic(code: ErrorCode, message: &'static str) -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(code, sdk_message(message)).stored_value()
}

fn sdk_message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static ORM SDK diagnostic message is valid")
}

#[cfg(test)]
mod tests {
    use type_bridge_contract::error_code::ErrorCategory;
    use type_bridge_contract::sdk_diagnostic::{
        SdkDiagnosticDetailValue, SdkQueryDiagnosticPathKind,
    };
    use type_bridge_core_lib::version::Version;

    use super::*;

    #[test]
    fn transaction_lifecycle_errors_keep_the_frozen_category_and_redaction() {
        const SECRET: &str = "transaction-provider-secret";
        let diagnostic = lower_execution_error(
            OrmError::Transaction(SECRET.to_owned()),
            SdkProviderOperation::Read,
        );
        assert_eq!(diagnostic.category(), ErrorCategory::Transaction);
        assert_eq!(diagnostic.code().as_str(), "transaction_state_invalid");
        assert!(!format!("{diagnostic:?} {diagnostic}").contains(SECRET));
    }

    #[test]
    fn only_an_open_rejected_with_srv3_reports_a_missing_database() {
        for (message, code) in [
            (
                "Failed to open transaction: [SRV3] TypeDB operation failed",
                ErrorCode::DATABASE_NOT_FOUND,
            ),
            (
                "Failed to open transaction: [SRV3] Database does not exist",
                ErrorCode::DATABASE_NOT_FOUND,
            ),
            (
                "Failed to open transaction: [SRV4] TypeDB operation failed",
                ErrorCode::TRANSACTION_STATE_INVALID,
            ),
            (
                "Rollback failed: [SRV3] TypeDB operation failed",
                ErrorCode::TRANSACTION_STATE_INVALID,
            ),
        ] {
            let diagnostic = lower_execution_error(
                OrmError::Transaction(message.into()),
                SdkProviderOperation::Read,
            );
            assert_eq!(diagnostic.code(), code);
        }
    }

    #[cfg(feature = "typedb")]
    #[test]
    fn a_server_refused_connection_operation_keeps_only_the_server_code() {
        let lower = |error| lower_execution_error(error, SdkProviderOperation::Write);
        let refused = lower(OrmError::Connection(
            "Database delete failed: [DBD2] TypeDB operation failed".into(),
        ));
        assert_eq!(refused.code().as_str(), "provider_operation_failed");
        assert!(refused.failure().is_none());
        let detail = |diagnostic: &SdkExecutionDiagnostic| {
            diagnostic
                .details()
                .iter()
                .find(|(key, _)| key.as_str() == "provider_code")
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            detail(&refused),
            Some(SdkDiagnosticDetailValue::ProviderCode(
                type_bridge_contract::failure::Code::new("DBD2").unwrap()
            ))
        );
        assert_eq!(refused.details().len(), 2);
        for error in [
            OrmError::Connection(
                "Database delete failed: [CXN39] TypeDB transport failed: timeout".into(),
            ),
            OrmError::Connection(
                "Database delete failed: [DBD2] TypeDB operation failed SECRET_SENTINEL".into(),
            ),
            OrmError::Connection("SECRET_SENTINEL [DBD2] TypeDB operation failed".into()),
            OrmError::QueryExecution(
                "Database delete failed: [DBD2] TypeDB operation failed".into(),
            ),
        ] {
            let diagnostic = lower(error);
            assert_eq!(diagnostic.code().as_str(), "provider_operation_failed");
            assert_eq!(detail(&diagnostic), None, "{diagnostic:?}");
            assert!(!format!("{diagnostic:?} {diagnostic}").contains("SECRET_SENTINEL"));
        }
    }

    #[test]
    fn version_probe_and_parse_failures_are_redacted_provider_failures() {
        const SECRET: &str = "https://user:password@provider.invalid/v1/version";
        for error in [
            VersionError::Probe(SECRET.to_owned()),
            VersionError::Parse(SECRET.to_owned()),
        ] {
            let diagnostic = lower_execution_error(
                OrmError::UnsupportedVersion(error),
                SdkProviderOperation::Schema,
            );
            assert_eq!(diagnostic.category(), ErrorCategory::Provider);
            assert_eq!(diagnostic.code().as_str(), "provider_operation_failed");
            assert_eq!(
                diagnostic.details().values().next(),
                Some(&SdkDiagnosticDetailValue::ProviderOperation(
                    SdkProviderOperation::Schema
                ))
            );
            assert!(!format!("{diagnostic:?} {diagnostic}").contains(SECRET));
        }
    }

    #[test]
    fn true_version_incompatibility_remains_unsupported() {
        let diagnostic = lower_execution_error(
            OrmError::UnsupportedVersion(VersionError::Unsupported {
                component: "server",
                found: Version::new(4, 0, 0),
            }),
            SdkProviderOperation::Connect,
        );
        assert_eq!(diagnostic.category(), ErrorCategory::UnsupportedCapability);
        assert_eq!(diagnostic.code().as_str(), "provider_version_unsupported");
    }

    #[test]
    fn budget_measurements_have_equal_native_and_proxy_types() {
        use type_bridge_contract::execution_limits::{diagnostic, scope};
        for code in [
            ErrorCode::REQUEST_BYTE_LIMIT,
            ErrorCode::RESPONSE_BYTE_LIMIT,
            ErrorCode::PROCESSED_ITEM_LIMIT,
            ErrorCode::STATEMENT_COUNT_LIMIT,
        ] {
            let native = lower_match_error(&MatchError::new(code, "limit").measurement(
                scope::ANSWER_STREAM,
                7,
                6,
            ));
            let remote =
                lower_remote_query_diagnostic(diagnostic(code, scope::ANSWER_STREAM, 7, 6));
            for key in ["scope", "actual", "maximum"] {
                let key = SdkDiagnosticName::new(key).unwrap();
                assert_eq!(native.details()[&key], remote.details()[&key]);
            }
        }
    }

    #[test]
    fn match_errors_take_the_code_table_category_and_text() {
        for code in [
            ErrorCode::QUERY_PLAN_DURATION_RANGE,
            ErrorCode::NOT_UNIQUE,
            ErrorCode::PROVIDER_CANCELLED,
            ErrorCode::REQUEST_TOKEN_MISMATCH,
        ] {
            let diagnostic =
                lower_match_error(&MatchError::new(code, "dynamic message is discarded"));
            assert_eq!(diagnostic.code(), code);
            assert_eq!(diagnostic.category(), code.category());
            assert_eq!(diagnostic.message().as_str(), code.message());
            assert!(diagnostic.details().is_empty());
        }
    }

    #[test]
    fn schema_function_given_capability_retains_direct_sdk_structure() {
        let diagnostic = lower_match_error(
            &MatchError::new(
                ErrorCode::SCHEMA_FUNCTION_GIVEN_ROWS_UNSUPPORTED,
                "dynamic provider context is discarded",
            )
            .at(MatchErrorPathSegment::Operation)
            .with_detail("capability", "query.input.given-rows"),
        );

        assert_eq!(diagnostic.category(), ErrorCategory::UnsupportedCapability);
        assert_eq!(
            diagnostic.code().as_str(),
            "schema_function_given_rows_unsupported"
        );
        assert_eq!(
            diagnostic.path(),
            &[SdkDiagnosticPathSegment::Query(
                SdkQueryDiagnosticPathKind::Operation
            )]
        );
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("capability").unwrap()),
            Some(&SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new("query.input.given-rows").unwrap()
            ))
        );
    }

    #[test]
    fn in_flight_cancellation_is_cancelled_while_timeout_remains_resource_limit() {
        for (code, category) in [
            (ErrorCode::PROVIDER_CANCELLED, ErrorCategory::Cancelled),
            (
                ErrorCode::TRANSACTION_DEADLINE_EXCEEDED,
                ErrorCategory::ResourceLimit,
            ),
        ] {
            let diagnostic = lower_match_error(
                &MatchError::new(code, "dynamic provider context is discarded")
                    .at(MatchErrorPathSegment::ProviderEvidence),
            );
            assert_eq!(diagnostic.category(), category);
            assert_eq!(diagnostic.code(), code);
            assert_eq!(
                diagnostic.path(),
                &[SdkDiagnosticPathSegment::Query(
                    SdkQueryDiagnosticPathKind::ProviderEvidence
                )]
            );
        }
    }

    #[test]
    fn authenticated_remote_exactly_one_uses_the_released_cardinality_surface() {
        for (actual, code) in [(0_i64, "no_result"), (2_i64, "not_unique")] {
            let error = Diagnostic::new(
                ErrorCode::QUERY_MODEL_EXACTLY_ONE,
                "internal model execution detail",
            )
            .with_detail("actual", actual);

            let diagnostic = lower_remote_query_diagnostic(error);
            assert_eq!(diagnostic.category(), ErrorCategory::Cardinality);
            assert_eq!(diagnostic.code().as_str(), code);
            assert_eq!(
                diagnostic.message().as_str(),
                type_bridge_contract::error_code::ErrorCode::find(code)
                    .unwrap()
                    .message()
            );
            assert_eq!(
                diagnostic.path(),
                &[SdkDiagnosticPathSegment::Query(
                    SdkQueryDiagnosticPathKind::Result
                )]
            );
            assert_eq!(
                diagnostic
                    .details()
                    .get(&SdkDiagnosticName::new("actual").unwrap()),
                Some(&SdkDiagnosticDetailValue::Count(actual as u64))
            );
        }
    }

    #[test]
    fn authenticated_remote_model_limit_uses_the_released_resource_surface() {
        let error = Diagnostic::new(
            ErrorCode::QUERY_MODEL_ROLE_PLAYER_LIMIT,
            "internal model execution detail",
        );

        let diagnostic = lower_remote_query_diagnostic(error);
        assert_eq!(diagnostic.category(), ErrorCategory::ResourceLimit);
        assert_eq!(diagnostic.code().as_str(), "hydrated_role_player_limit");
        assert_eq!(
            diagnostic.path(),
            &[SdkDiagnosticPathSegment::Query(
                SdkQueryDiagnosticPathKind::ProviderEvidence
            )]
        );
    }

    #[test]
    fn malformed_remote_exactly_one_proof_fails_closed() {
        for error in [
            Diagnostic::new(
                ErrorCode::QUERY_MODEL_EXACTLY_ONE,
                "missing cardinality detail",
            ),
            Diagnostic::new(
                ErrorCode::QUERY_MODEL_EXACTLY_ONE,
                "impossible exactly-one success",
            )
            .with_detail("actual", 1_i64),
        ] {
            let diagnostic = lower_remote_query_diagnostic(error);
            assert_eq!(diagnostic.category(), ErrorCategory::Internal);
            assert_eq!(diagnostic.code().as_str(), "internal_failure");
        }
    }

    #[test]
    fn authenticated_remote_diagnostic_preserves_structure_and_redacts_free_text() {
        const SECRET: &str = "https://user:password@remote.invalid/private";
        let error = Diagnostic::new(ErrorCode::QUERY_REMOTE_EVIDENCE_MISMATCH, SECRET)
            .with_path(
                type_bridge_contract::diagnostic::DiagnosticPath::from_segments([
                    DiagnosticPathSegment::Field("outcome".to_owned()),
                    DiagnosticPathSegment::Index(2),
                    DiagnosticPathSegment::Identifier("person".to_owned()),
                ]),
            )
            .with_detail("attempt", 7_i64)
            .with_detail("expected", vec!["person".to_owned(), "employee".to_owned()])
            .with_detail("retryable", false)
            .with_detail("subject", "person")
            .with_detail("cause", SECRET);

        let diagnostic = lower_remote_query_diagnostic(error);
        assert_eq!(diagnostic.category(), ErrorCategory::Integrity);
        assert_eq!(diagnostic.code().as_str(), "query_remote_evidence_mismatch");
        assert_eq!(
            diagnostic.path(),
            &[
                SdkDiagnosticPathSegment::ContractField(
                    SdkQueryDiagnosticIdentity::new("outcome").unwrap()
                ),
                SdkDiagnosticPathSegment::Index(2),
                SdkDiagnosticPathSegment::ContractIdentity(
                    SdkQueryDiagnosticIdentity::new("person").unwrap()
                ),
            ]
        );
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("attempt").unwrap()),
            Some(&SdkDiagnosticDetailValue::Signed(7))
        );
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("subject").unwrap()),
            Some(&SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new("person").unwrap()
            ))
        );
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("expected").unwrap()),
            Some(&SdkDiagnosticDetailValue::QueryIdentityList(vec![
                SdkQueryDiagnosticIdentity::new("person").unwrap(),
                SdkQueryDiagnosticIdentity::new("employee").unwrap(),
            ]))
        );
        assert!(
            !diagnostic
                .details()
                .contains_key(&SdkDiagnosticName::new("cause").unwrap())
        );
        assert!(!format!("{diagnostic:?} {diagnostic}").contains(SECRET));
    }

    #[test]
    fn match_lowering_preserves_structural_path_and_admissible_details_only() {
        const SECRET: &str = "https://user:password@provider.invalid/private";
        let field = crate::match_request::FieldId::new(
            crate::match_request::DescriptorId::new("entity:person"),
            "display-name",
        );
        let role = crate::match_request::RoleId::new(
            crate::match_request::DescriptorId::new("relation:membership"),
            "member",
        );
        let error = MatchError::new(ErrorCode::HYDRATED_RESULT_MISMATCH, SECRET)
            .with_path(crate::match_request::MatchErrorPath::from_segments([
                MatchErrorPathSegment::Request,
                MatchErrorPathSegment::Plan,
                MatchErrorPathSegment::Operation,
                MatchErrorPathSegment::Predicate,
                MatchErrorPathSegment::Output,
                MatchErrorPathSegment::ProviderEvidence,
                MatchErrorPathSegment::Result,
                MatchErrorPathSegment::Binding(crate::match_request::BindingId::new(2)),
                MatchErrorPathSegment::Field(field),
                MatchErrorPathSegment::Role(role),
                MatchErrorPathSegment::RoleEdge(crate::match_request::RoleEdgeId::new(4)),
                MatchErrorPathSegment::OutputSlot(3),
                MatchErrorPathSegment::OutputName("people".to_owned()),
                MatchErrorPathSegment::Index(9),
            ]))
            .with_detail("actual", "entity:employee")
            .with_detail("answer_bytes", 17_u64)
            .with_detail("delta", MatchErrorDetailValue::Signed(-3))
            .with_detail("complete", true)
            .with_detail("missing", vec!["email".to_owned(), "identifier".to_owned()])
            .with_detail("cause", SECRET)
            .with_detail("endpoint", SECRET)
            .with_detail("credential", SECRET)
            .with_detail("arbitrary_text", "must-not-cross");

        let diagnostic = lower_match_error(&error);
        assert_eq!(diagnostic.code().as_str(), "hydrated_result_mismatch");
        assert_eq!(
            diagnostic.path(),
            &[
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Request),
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Plan),
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Operation),
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Predicate),
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Output),
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::ProviderEvidence),
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::Result),
                SdkDiagnosticPathSegment::QueryBinding(2),
                SdkDiagnosticPathSegment::QueryField {
                    owner: SdkQueryDiagnosticIdentity::new("entity:person").unwrap(),
                    name: SdkQueryDiagnosticIdentity::new("display-name").unwrap(),
                },
                SdkDiagnosticPathSegment::QueryRole {
                    owner: SdkQueryDiagnosticIdentity::new("relation:membership").unwrap(),
                    name: SdkQueryDiagnosticIdentity::new("member").unwrap(),
                },
                SdkDiagnosticPathSegment::QueryRoleEdge(4),
                SdkDiagnosticPathSegment::QueryOutputSlot(3),
                SdkDiagnosticPathSegment::QueryOutputName(
                    SdkQueryDiagnosticIdentity::new("people").unwrap(),
                ),
                SdkDiagnosticPathSegment::Index(9),
            ]
        );
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("answer_bytes").unwrap()),
            Some(&SdkDiagnosticDetailValue::ByteCount(17))
        );
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("delta").unwrap()),
            Some(&SdkDiagnosticDetailValue::Signed(-3))
        );
        for excluded in ["cause", "endpoint", "credential", "arbitrary_text"] {
            assert!(
                !diagnostic
                    .details()
                    .contains_key(&SdkDiagnosticName::new(excluded).unwrap())
            );
        }
        assert!(!format!("{diagnostic:?} {diagnostic}").contains(SECRET));
        assert!(!format!("{diagnostic:?}").contains("must-not-cross"));
    }
}
