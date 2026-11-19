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
    let value = match diagnostic.code().as_str() {
        REQUEST_BYTE_LIMIT | RESPONSE_BYTE_LIMIT => SdkDiagnosticDetailValue::ByteCount,
        _ => SdkDiagnosticDetailValue::Count,
    };
    let name = |key| SdkDiagnosticName::new(key).expect("static detail name");
    diagnostic
        .try_with_detail(
            name("scope"),
            SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new(scope).expect("static execution scope"),
            ),
        )
        .and_then(|d| d.try_with_detail(name("actual"), value(actual)))
        .and_then(|d| d.try_with_detail(name("maximum"), value(maximum)))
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
