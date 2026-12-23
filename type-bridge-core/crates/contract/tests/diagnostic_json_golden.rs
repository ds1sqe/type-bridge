//! The Rust half of `tests/contracts/diagnostic-json.json`: the contract
//! serializers produce each case Rust can build on its own.

use std::path::PathBuf;

use serde_json::Value;
use type_bridge_contract::codec::from_canonical_json;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::CommitFailure;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::failure::{Failure, LockKind, Phase, Reason};
use type_bridge_contract::sdk_diagnostic::{
    FailureContext, SdkCommitFailureOutcome, SdkDiagnosticDetailValue, SdkDiagnosticMessage,
    SdkDiagnosticName, SdkDiagnosticPathSegment, SdkExecutionDiagnostic,
};

fn case(id: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/contracts/diagnostic-json.json");
    let corpus: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    corpus["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == id)
        .unwrap_or_else(|| panic!("golden has no case {id}"))
        .clone()
}

fn golden(id: &str) -> Value {
    case(id)["diagnostic"].clone()
}

/// The error form an SDK error is built from.
fn golden_error(id: &str) -> Value {
    case(id)["error"].clone()
}

fn error_json(diagnostic: &SdkExecutionDiagnostic) -> Value {
    serde_json::to_value(diagnostic.error_json()).unwrap()
}

fn sdk_json(diagnostic: &SdkExecutionDiagnostic) -> Value {
    serde_json::to_value(diagnostic.host_json()).unwrap()
}

#[test]
fn canonical_limit_refusal_matches_the_golden() {
    let refusal = Diagnostic::new(ErrorCode::CANONICAL_JSON_TOO_DEEP, "nested too deeply");
    let diagnostic = SdkExecutionDiagnostic::from_canonical_limit(&refusal, true).unwrap();
    assert_eq!(sdk_json(&diagnostic), golden("canonical_limit.depth"));
    assert_eq!(
        error_json(&diagnostic),
        golden_error("canonical_limit.depth")
    );
    let other = Diagnostic::new(ErrorCode::MALFORMED_CANONICAL_JSON, "not JSON");
    assert!(SdkExecutionDiagnostic::from_canonical_limit(&other, true).is_none());
}

#[test]
fn integer_details_are_decimal_strings_at_their_extremes() {
    let name = |value: &str| SdkDiagnosticName::new(value).unwrap();
    let diagnostic = SdkExecutionDiagnostic::new(
        ErrorCode::BATCH_ITEM_LIMIT,
        SdkDiagnosticMessage::new("Fixture integer range").unwrap(),
    )
    .try_with_path_prefix([
        SdkDiagnosticPathSegment::Argument(name("rows")),
        SdkDiagnosticPathSegment::Index(4_095),
        SdkDiagnosticPathSegment::QueryBinding(u16::MAX),
        SdkDiagnosticPathSegment::QueryOutputSlot(3),
    ])
    .and_then(|d| d.try_with_detail(name("count"), SdkDiagnosticDetailValue::Count(u64::MAX)))
    .and_then(|d| d.try_with_detail(name("bytes"), SdkDiagnosticDetailValue::ByteCount(u64::MAX)))
    .and_then(|d| {
        d.try_with_detail(
            name("signed_min"),
            SdkDiagnosticDetailValue::Signed(i64::MIN),
        )
    })
    .and_then(|d| {
        d.try_with_detail(
            name("signed_max"),
            SdkDiagnosticDetailValue::Signed(i64::MAX),
        )
    })
    .unwrap();
    assert_eq!(sdk_json(&diagnostic), golden("integer_range.extremes"));
    assert_eq!(
        error_json(&diagnostic),
        golden_error("integer_range.extremes")
    );
}

#[test]
fn contract_diagnostic_serde_form_matches_the_golden() {
    let error = from_canonical_json::<Value>(b"{").unwrap_err();
    assert_eq!(
        serde_json::to_value(&error).unwrap(),
        golden("contract.malformed_canonical_json")
    );
    assert_eq!(
        error.error_json(),
        golden_error("contract.malformed_canonical_json")
    );
}

#[test]
fn count_root_refusal_carries_its_own_text() {
    let diagnostic = SdkExecutionDiagnostic::from_code(ErrorCode::REDUCE_COUNT_BINDING_MISMATCH);
    assert_eq!(error_json(&diagnostic), golden_error("error.count_root"));
}

#[test]
fn a_plan_validation_code_reports_invalid_plan() {
    let diagnostic = Diagnostic::new(
        ErrorCode::QUERY_PLAN_DURATION_RANGE,
        "durations are not totally ordered; compare a derived numeric value or use equality",
    );
    assert_eq!(
        diagnostic.error_json(),
        golden_error("error.duration_range")
    );
}

#[test]
fn commit_failures_are_classified_in_the_error_form() {
    let unknown = SdkExecutionDiagnostic::commit_failure(SdkCommitFailureOutcome::Unknown);
    assert_eq!(
        error_json(&unknown),
        golden_error("error.commit_outcome_unknown")
    );
    assert!(!unknown.retry_safe());
    let conflict = SdkExecutionDiagnostic::from_failure(
        &Failure::Rejected {
            phase: Phase::Commit,
            reason: Reason::Conflict {
                lock: LockKind::Exclusive,
            },
            op_index: Some(2),
        },
        FailureContext::default(),
    );
    assert_eq!(error_json(&conflict), golden_error("error.commit_conflict"));
    assert_eq!(
        conflict.commit_failure_kind(),
        Some(CommitFailure::Conflict)
    );

    for cause in [unknown, conflict] {
        let carried = Diagnostic::from_execution(cause.clone());
        assert_eq!(carried.error_json(), error_json(&cause));
        // Persisted contract text cannot authorize a retry or prove a commit.
        let plain = Diagnostic::new(cause.code(), cause.error_message());
        let wire = serde_json::to_value(&carried).unwrap();
        assert_eq!(wire, serde_json::to_value(&plain).unwrap());
        let decoded: Diagnostic = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, plain);
        assert!(decoded.execution_cause().is_none());
        assert!(decoded.error_json()["commit_failure"].is_null());
    }
}
