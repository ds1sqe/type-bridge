//! Stable execution budget dimensions shared by all transports and bindings.

/// Bytes supplied to an execution request.
pub const REQUEST_BYTE_LIMIT: &str = "request_byte_limit";
/// Bytes consumed by an execution reply.
pub const RESPONSE_BYTE_LIMIT: &str = "response_byte_limit";
/// Items processed by execution.
pub const PROCESSED_ITEM_LIMIT: &str = "processed_item_limit";
/// Statements admitted for execution.
pub const STATEMENT_COUNT_LIMIT: &str = "statement_count_limit";

/// One indivisible input or plan cannot fit in a single statement.
pub const STATEMENT_SIZE_LIMIT: &str = "statement_size_limit";

use crate::diagnostic::{Diagnostic, DiagnosticCategory};
use crate::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticName, SdkExecutionDiagnostic, SdkQueryDiagnosticIdentity,
};

/// The public message for an execution budget code.
pub fn message(code: &str) -> Option<&'static str> {
    match code {
        REQUEST_BYTE_LIMIT => Some("Request byte limit exceeded"),
        RESPONSE_BYTE_LIMIT => Some("Response byte limit exceeded"),
        PROCESSED_ITEM_LIMIT => Some("Processed item limit exceeded"),
        STATEMENT_COUNT_LIMIT => Some("Statement count limit exceeded"),
        _ => None,
    }
}

/// Build the bounded wire diagnostic for an execution refusal.
///
/// # Panics
/// Panics if the code is not an execution-budget dimension.
pub fn diagnostic(
    code: &'static str,
    scope: &'static str,
    actual: u64,
    maximum: u64,
) -> Diagnostic {
    Diagnostic::stable(
        DiagnosticCategory::ResourceLimit,
        code,
        message(code).expect("execution limit code"),
    )
    .with_detail("scope", scope)
    .with_detail("actual", i64::try_from(actual).unwrap_or(i64::MAX))
    .with_detail("maximum", i64::try_from(maximum).unwrap_or(i64::MAX))
}

/// Typed counter shared by native and wire diagnostic adapters.
pub fn measurement_value(code: &str, value: u64) -> Option<SdkDiagnosticDetailValue> {
    match code {
        REQUEST_BYTE_LIMIT | RESPONSE_BYTE_LIMIT => {
            Some(SdkDiagnosticDetailValue::ByteCount(value))
        }
        PROCESSED_ITEM_LIMIT | STATEMENT_COUNT_LIMIT => {
            Some(SdkDiagnosticDetailValue::Count(value))
        }
        _ => None,
    }
}

/// Attach measured execution counters and a producer-defined scope to an SDK refusal.
///
/// # Panics
/// Panics if the producer supplies an invalid scope identifier.
pub fn with_measurement(
    diagnostic: SdkExecutionDiagnostic,
    scope: &'static str,
    actual: u64,
    maximum: u64,
) -> SdkExecutionDiagnostic {
    let actual = measurement_value(diagnostic.code().as_str(), actual).expect("execution budget");
    let maximum = measurement_value(diagnostic.code().as_str(), maximum).expect("execution budget");
    let name = |key| SdkDiagnosticName::new(key).expect("static detail name");
    diagnostic
        .try_with_detail(
            name("scope"),
            SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new(scope).expect("static execution scope"),
            ),
        )
        .and_then(|d| d.try_with_detail(name("actual"), actual))
        .and_then(|d| d.try_with_detail(name("maximum"), maximum))
        .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
}

/// Execution byte counters carried by an unchecked raw-query refusal.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RawByteMeasurement {
    /// Which side of the raw HTTP exchange exceeded its ceiling.
    pub scope: RawByteScope,
    /// Observed byte count at refusal.
    pub actual: u64,
    /// Admitted byte ceiling.
    pub maximum: u64,
    /// Whether collection stopped before the whole size was known.
    #[serde(default)]
    pub actual_is_lower_bound: bool,
}

/// Closed scopes for raw execution byte limits.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawByteScope {
    /// Request body submitted for unchecked execution.
    HttpRequest,
    /// Encoded answer from unchecked execution.
    RawReply,
}

/// Stable locations where execution budgets are measured.
pub mod scope {
    /// Caller-specific signed reply ceiling.
    pub const CALLER_REPLY: &str = "caller_reply";
    /// Provider answers consumed.
    pub const ANSWER_STREAM: &str = "answer_stream";
    /// Diagnostic evidence retained.
    pub const ASSERTION_EVIDENCE: &str = "assertion_evidence";
    /// Authenticated response bytes.
    pub const AUTHENTICATED_SNAPSHOT: &str = "authenticated_snapshot";
    /// Cumulative usage across the batch, including request and reply bytes on one ledger.
    pub const BATCH_EXECUTION: &str = "batch_execution";
    /// Logical batch admission.
    pub const BATCH_INPUT: &str = "batch_input";
    /// Cumulative projected CRUD usage.
    pub const CRUD_EXECUTION: &str = "crud_execution";
    /// Encoded deletion request.
    pub const DELETION_REQUEST: &str = "deletion_request";
    /// Hexadecimal plan bytes before decoding.
    pub const EMBEDDED_PLAN_HEX: &str = "embedded_plan_hex";
    /// Fetched documents used for hydration.
    pub const FETCH_DOCUMENTS: &str = "fetch_documents";
    /// Encoded filter request.
    pub const FILTER_INPUT: &str = "filter_input";
    /// HTTP response body.
    pub const HTTP_REPLY: &str = "http_reply";
    /// HTTP request body, including framing.
    pub const HTTP_REQUEST: &str = "http_request";
    /// Statements for a group of model fetches.
    pub const MODEL_FETCH_GROUP: &str = "model_fetch_group";
    /// Provider connection and version evidence.
    pub const PROVIDER_CONNECTION: &str = "provider_connection";
    /// Encoded provider request.
    pub const PROVIDER_REQUEST: &str = "provider_request";
    /// Provider statement dispatches.
    pub const PROVIDER_STATEMENT: &str = "provider_statement";
    /// Encoded raw answer bytes.
    pub const RAW_REPLY: &str = "raw_reply";
    /// Read statement admission.
    pub const READ_STATEMENTS: &str = "read_statements";
    /// Encoded signed reply.
    pub const SIGNED_REPLY: &str = "signed_reply";
    /// Nested model execution.
    pub const STAGED_MODEL_STACK: &str = "staged_model_stack";
    /// Encoded staged request.
    pub const STAGED_REQUEST: &str = "staged_request";
    /// Rows or bytes of one indivisible unit or plan.
    pub const STATEMENT_SPLIT: &str = "statement_split";
    /// Write statement admission.
    pub const WRITE_STATEMENTS: &str = "write_statements";
}
