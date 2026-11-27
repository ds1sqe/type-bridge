//! Stable released diagnostics for native typed model execution.
use super::result_validation::exactly_one_cardinality_error;
use super::{DescriptorId, FieldId, MatchError, MatchErrorPath, MatchErrorPathSegment};
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticDetailValue};
use type_bridge_contract::error_code::ErrorCategory;
use type_bridge_contract::error_code::ErrorCode;

/// Preserve released match errors across native plan and shared hydration diagnostics.
///
/// Direct execution and authenticated remote execution must both cross this
/// compatibility map before a language binding observes the failure.
pub(crate) fn released_plan_execution_error(diagnostic: &Diagnostic) -> MatchError {
    if diagnostic.code().as_str() == "query_model_exactly_one" {
        let actual = diagnostic
            .details()
            .get("actual")
            .and_then(|value| match value {
                DiagnosticDetailValue::Long(value) => usize::try_from(*value).ok(),
                DiagnosticDetailValue::Text(_)
                | DiagnosticDetailValue::Boolean(_)
                | DiagnosticDetailValue::TextList(_) => None,
            })
            .unwrap_or(usize::MAX);
        return exactly_one_cardinality_error(actual).unwrap_or_else(|| {
            MatchError::new(
                ErrorCode::RESULT_OPERATION_MISMATCH,
                "adapted exactly-one result lost its cardinality proof",
            )
            .at(MatchErrorPathSegment::Result)
        });
    }

    let (code, mapped_message) = released_execution_diagnostic(diagnostic);
    let path = released_execution_path(diagnostic);
    let message = match (code, path.segments()) {
        (_, [MatchErrorPathSegment::ProviderEvidence])
            if code.category() == ErrorCategory::ResultDecode =>
        {
            "provider evidence failed canonical typed match decoding"
        }
        (
            ErrorCode::PROCESSED_ITEM_COUNTER_OVERFLOW
            | ErrorCode::PROCESSED_ITEM_LIMIT
            | ErrorCode::ANSWER_BYTE_COUNTER_OVERFLOW
            | ErrorCode::RESPONSE_BYTE_LIMIT,
            _,
        ) => "provider resource limits prevented complete typed match evidence",
        _ => mapped_message,
    };
    let mut error = MatchError::new(code, message).with_path(path);
    // Keep what a refusal says about its limit.
    for key in [
        "limit",
        "maximum",
        "source",
        "actual",
        "scope",
        "actual_is_lower_bound",
    ] {
        error = match diagnostic.details().get(key) {
            Some(DiagnosticDetailValue::Boolean(value)) => error.with_detail(key, *value),
            Some(DiagnosticDetailValue::Text(value)) => error.with_detail(key, value.clone()),
            Some(DiagnosticDetailValue::Long(value)) => match u64::try_from(*value) {
                Ok(value) => error.with_detail(key, value),
                Err(_) => error,
            },
            _ => error,
        };
    }
    error
}

fn released_execution_path(diagnostic: &Diagnostic) -> MatchErrorPath {
    let segments = match diagnostic.code().as_str() {
        "query_model_regex" => vec![MatchErrorPathSegment::Predicate],
        "query_model_rows_collection" => vec![MatchErrorPathSegment::Operation],
        "query_plan_result_stack"
        | "query_plan_result_state"
        | "query_plan_result_operation"
        | "query_model_contract_missing"
        | "query_model_provider_plan_missing"
        | "query_model_provider_plan_mismatch"
        | "query_model_tuple_plan"
        | "query_model_page_total_plan" => vec![MatchErrorPathSegment::Result],
        "query_model_predicate_equal_type"
        | "query_model_predicate_order_type"
        | "query_model_predicate_string_type" => vec![MatchErrorPathSegment::Result],
        "query_model_order_non_scalar"
        | "query_model_order_missing"
        | "query_model_order_value_type" => {
            let owner = diagnostic.details().get("field_owner").and_then(|value| {
                if let DiagnosticDetailValue::Text(value) = value {
                    Some(value.clone())
                } else {
                    None
                }
            });
            let name = diagnostic.details().get("field_name").and_then(|value| {
                if let DiagnosticDetailValue::Text(value) = value {
                    Some(value.clone())
                } else {
                    None
                }
            });
            match (owner, name) {
                (Some(owner), Some(name)) => vec![
                    MatchErrorPathSegment::Result,
                    MatchErrorPathSegment::Field(FieldId::new(DescriptorId::new(owner), name)),
                ],
                _ => vec![MatchErrorPathSegment::Result],
            }
        }
        _ => vec![MatchErrorPathSegment::ProviderEvidence],
    };
    MatchErrorPath::from_segments(segments)
}

pub(super) fn released_execution_diagnostic(diagnostic: &Diagnostic) -> (ErrorCode, &'static str) {
    match diagnostic.code().as_str() {
        "query_plan_hydration_ordered_role" => (
            ErrorCode::QUERY_PLAN_HYDRATION_ORDERED_ROLE,
            "populated ordered roles require provider fetch ordinals",
        ),
        "hydrated_thing_limit" => (
            ErrorCode::HYDRATED_THING_LIMIT,
            "plan answer exceeded its semantic resource ceiling",
        ),
        "hydrated_attribute_value_limit" => (
            ErrorCode::HYDRATED_ATTRIBUTE_VALUE_LIMIT,
            "plan answer exceeded its semantic resource ceiling",
        ),
        "collected_concept_limit" => (
            ErrorCode::COLLECTED_CONCEPT_LIMIT,
            "plan answer exceeded its semantic resource ceiling",
        ),
        "hydrated_role_player_limit" => (
            ErrorCode::HYDRATED_ROLE_PLAYER_LIMIT,
            "plan answer exceeded its semantic resource ceiling",
        ),
        "reduction_overflow" => (
            ErrorCode::REDUCTION_OVERFLOW,
            "integer sum left the canonical long domain",
        ),
        "reduction_input_bound" => (
            ErrorCode::REDUCTION_INPUT_BOUND,
            "integer sum exceeds its exact native input bound",
        ),
        "statement_count_limit" => (
            ErrorCode::STATEMENT_COUNT_LIMIT,
            "match execution exceeded its statement ceiling",
        ),
        "provider_cancelled" => (
            ErrorCode::PROVIDER_CANCELLED,
            "provider answer processing was cancelled",
        ),
        "transaction_deadline_exceeded" => (
            ErrorCode::TRANSACTION_DEADLINE_EXCEEDED,
            "provider transaction deadline expired",
        ),
        "processed_item_counter_overflow" => (
            ErrorCode::PROCESSED_ITEM_COUNTER_OVERFLOW,
            "processed provider item counter overflowed",
        ),
        "processed_item_limit" => (
            ErrorCode::PROCESSED_ITEM_LIMIT,
            "provider answer exceeded the processed-item ceiling",
        ),
        "answer_byte_counter_overflow" => (
            ErrorCode::ANSWER_BYTE_COUNTER_OVERFLOW,
            "provider answer byte counter overflowed",
        ),
        "response_byte_limit" => (
            ErrorCode::RESPONSE_BYTE_LIMIT,
            "provider answer exceeded the response-byte ceiling",
        ),
        "query_model_item_limit" => (
            ErrorCode::PROCESSED_ITEM_LIMIT,
            "provider answer exceeded the processed-item ceiling",
        ),
        "query_model_byte_limit" => (
            ErrorCode::RESPONSE_BYTE_LIMIT,
            "provider answer exceeded the response-byte ceiling",
        ),
        "query_model_collection_limit" => (
            ErrorCode::COLLECTED_CONCEPT_LIMIT,
            "provider result exceeded the collected-concept ceiling",
        ),
        "query_model_graph_limit" | "query_model_hydration_limit" => (
            ErrorCode::HYDRATED_THING_LIMIT,
            "provider result exceeded the hydrated-thing ceiling",
        ),
        "query_model_attribute_limit" => (
            ErrorCode::HYDRATED_ATTRIBUTE_VALUE_LIMIT,
            "provider result exceeded the hydrated attribute-value ceiling",
        ),
        "query_model_role_player_limit" => (
            ErrorCode::HYDRATED_ROLE_PLAYER_LIMIT,
            "provider result exceeded the hydrated role-player ceiling",
        ),
        "query_model_solution_limit" => (
            ErrorCode::PROCESSED_ITEM_LIMIT,
            "provider solution ceiling was reached before result completeness was proven",
        ),
        "query_model_complete_rows_exceeded" => (
            ErrorCode::ROW_WINDOW_EXCEEDED,
            "provider returned more distinct rows than the validated window permits",
        ),
        "query_model_count_overflow" => (
            ErrorCode::PROCESSED_ITEM_COUNTER_OVERFLOW,
            "processed provider item counter overflowed",
        ),
        "query_plan_result_stack"
        | "query_plan_result_state"
        | "query_plan_result_operation"
        | "query_model_contract_missing"
        | "query_model_provider_plan_missing"
        | "query_model_provider_plan_mismatch"
        | "query_model_tuple_plan" => (
            ErrorCode::RESULT_OPERATION_MISMATCH,
            "adapted V2 result variant does not match the validated released operation",
        ),
        "query_model_rows_collection" => (
            ErrorCode::UNSUPPORTED_COLLECTION_SLOT,
            "selected-row execution does not support collected output slots",
        ),
        "query_model_page_total_plan" => (
            ErrorCode::PAGE_OPERATION_MISMATCH,
            "typed page plan does not belong to a PageBy operation",
        ),
        "query_model_provider_not_exhausted" => (
            ErrorCode::PROVIDER_STREAM_NOT_EXHAUSTED,
            "provider stopped before the bounded typed statement reached its terminal frame",
        ),
        "query_model_solution_kind" => (
            ErrorCode::SOLUTION_ANSWER_KIND,
            "selected solution scan returned a document instead of a row",
        ),
        "query_plan_result_rows"
        | "query_remote_answer_kind"
        | "query_remote_answer_concept"
        | "query_model_solution_malformed"
        | "query_model_predicate_evidence"
        | "query_model_role_edge_evidence" => (
            ErrorCode::MALFORMED_SOLUTION_ROW,
            "provider solution row does not match the typed evidence shape",
        ),
        "query_model_solution_binding" => (
            ErrorCode::MISSING_PROVIDER_BINDING,
            "provider solution omitted a required positive binding",
        ),
        "query_model_solution_unknown_binding" => (
            ErrorCode::UNKNOWN_PROVIDER_BINDING,
            "provider solution contains an unknown binding",
        ),
        "query_model_solution_duplicate_binding" => (
            ErrorCode::DUPLICATE_PROVIDER_BINDING,
            "provider solution assigns one binding more than once",
        ),
        "query_model_solution_malformed_iid" => (
            ErrorCode::MALFORMED_PROVIDER_CONCEPT_ID,
            "provider solution contains a malformed provider IID",
        ),
        "query_model_unstable_provider_order" => (
            ErrorCode::UNSTABLE_PROVIDER_ORDER,
            "provider solutions violate the validator-derived stable order",
        ),
        "query_model_order_non_scalar" => (
            ErrorCode::NON_SCALAR_ORDER_EVIDENCE,
            "provider returned multiple values for a validated scalar order field",
        ),
        "query_model_order_missing" => (
            ErrorCode::MISSING_ORDER_VALUE,
            "provider omitted a value required by stable ordering",
        ),
        "query_model_order_value_type" => (
            ErrorCode::ORDER_VALUE_TYPE_MISMATCH,
            "provider order values are not mutually comparable",
        ),
        "query_model_predicate_equal_type" => (
            ErrorCode::PREDICATE_VALUE_TYPE_MISMATCH,
            "provider predicate values do not have the same validated type",
        ),
        "query_model_predicate_order_type" => (
            ErrorCode::PREDICATE_VALUE_TYPE_MISMATCH,
            "provider predicate values are not order-compatible",
        ),
        "query_model_predicate_string_type" => (
            ErrorCode::PREDICATE_VALUE_TYPE_MISMATCH,
            "provider predicate values do not support the validated string operator",
        ),
        "query_model_regex" => (
            ErrorCode::INVALID_REGEX_PATTERN,
            "validated request contains an invalid regular expression",
        ),
        "query_model_tuple_evidence" => (
            ErrorCode::MALFORMED_TUPLE_ROW,
            "provider tuple proof row does not match the typed evidence shape",
        ),
        "query_model_root_kind" => (
            ErrorCode::ROOT_ANSWER_KIND,
            "distinct-root scan returned a document instead of a row",
        ),
        "query_model_root_binding" => (
            ErrorCode::ROOT_BINDING_MISMATCH,
            "distinct-root row contains the wrong binding",
        ),
        "query_plan_result_count" | "query_plan_result_exists" | "query_model_root_malformed" => (
            ErrorCode::MALFORMED_ROOT_ROW,
            "distinct-root row does not match the typed evidence shape",
        ),
        "query_model_page_kind" => (
            ErrorCode::PAGE_REMATCH_ANSWER_KIND,
            "page re-match returned a row instead of a hydrated document",
        ),
        "query_model_page_document" => (
            ErrorCode::MALFORMED_PAGE_REMATCH_DOCUMENT,
            "page re-match document does not match the typed evidence shape",
        ),
        "query_model_page_binding" => (
            ErrorCode::MALFORMED_PAGE_REMATCH_BINDING,
            "page re-match omitted a required positive binding",
        ),
        "query_plan_result_window" | "query_model_page_root_set" => (
            ErrorCode::SELECTED_ROOT_SET_MISMATCH,
            "page re-match root set does not exactly equal root selection",
        ),
        "query_model_page_unexpected_root" => (
            ErrorCode::UNEXPECTED_HYDRATED_ROOT,
            "page re-match returned a root outside the selected root set",
        ),
        "query_model_page_total_length" => (
            ErrorCode::PAGE_TOTAL_LENGTH_MISMATCH,
            "provider page length is inconsistent with its same-snapshot total and window",
        ),
        "query_model_hydration_missing" => (
            ErrorCode::MISSING_HYDRATED_CONCEPT,
            "batched hydration omitted a requested binding/IID pair",
        ),
        "query_model_hydration_unexpected" => (
            ErrorCode::UNEXPECTED_HYDRATED_CONCEPT,
            "batched hydration returned an unrequested binding/IID pair",
        ),
        "query_model_hydration_value_type" | "query_model_hydration_value_order" => (
            ErrorCode::HYDRATED_ATTRIBUTE_VALUE_TYPE,
            "TypeDB wildcard attribute value has the wrong value type",
        ),
        "query_model_hydration_attributes" => (
            ErrorCode::MALFORMED_HYDRATED_ATTRIBUTES,
            "TypeDB wildcard hydration attributes are malformed",
        ),
        "query_plan_hydration_roles" | "query_model_hydration_roles" => (
            ErrorCode::MALFORMED_HYDRATED_ROLES,
            "TypeDB nested role hydration is malformed",
        ),
        "query_model_hydration_role_player" => (
            ErrorCode::MALFORMED_HYDRATED_ROLE_PLAYER,
            "TypeDB nested hydration role player is malformed",
        ),
        "query_plan_result_documents"
        | "query_plan_result_type"
        | "query_plan_hydration_document"
        | "query_plan_hydration_fetch"
        | "query_plan_hydration_iid"
        | "query_plan_hydration_type"
        | "query_model_hydration_document"
        | "query_model_hydration_binding"
        | "query_model_hydration_iid"
        | "query_model_hydration_descriptor"
        | "query_model_hydration_kind" => (
            ErrorCode::MALFORMED_HYDRATION_DOCUMENT,
            "hydration document does not match the typed evidence shape",
        ),
        "query_plan_hydration_conflict" | "query_model_hydration_conflict" => (
            ErrorCode::DUPLICATE_HYDRATED_CONCEPT,
            "batched hydration returned contradictory evidence for one provider concept",
        ),
        "query_model_hydration_authority" | "query_model_hydration_state" => (
            ErrorCode::MALFORMED_HYDRATION_DOCUMENT,
            "hydration document does not match the typed evidence shape",
        ),
        "query_plan_result_reduction"
        | "query_model_reduction_descriptor"
        | "query_model_reduction_group" => (
            ErrorCode::MALFORMED_REDUCTION_ROW,
            "provider reduction evidence references an unexpected concrete descriptor",
        ),
        _ if diagnostic.code().as_str().starts_with("query_model_") => (
            ErrorCode::UNMAPPED_MODEL_EXECUTION_DIAGNOSTIC,
            "model execution emitted a diagnostic without a released compatibility mapping",
        ),
        _ if diagnostic.category()
            == type_bridge_contract::error_code::ErrorCategory::ResourceLimit =>
        {
            (
                ErrorCode::PROCESSED_ITEM_LIMIT,
                "provider answer exceeded the processed-item ceiling",
            )
        }
        _ => (
            ErrorCode::MALFORMED_SOLUTION_ROW,
            "provider evidence does not match the validated request",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use type_bridge_contract::error_code::ErrorCode;
    #[test]
    fn diagnostic_manifest_covers_every_native_model_result_code() {
        let manifest: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../tests/contracts/typed_query/diagnostic-migration.json"
        ))
        .unwrap();
        let rows = manifest["match_codes"]
            .as_array()
            .unwrap()
            .iter()
            .chain(manifest["new_codes"].as_array().unwrap().iter())
            .collect::<Vec<_>>();
        let source = concat!(
            include_str!("plan_result.rs"),
            include_str!("plan_fetch_stack.rs"),
            include_str!("plan_hydration.rs")
        );
        for code in crate::match_request::emitted_codes(source).filter(|code| {
            code.as_str().starts_with("query_plan_result_")
                || code.as_str().starts_with("query_plan_hydration_")
                || *code == ErrorCode::REDUCTION_OVERFLOW
                || *code == ErrorCode::REDUCTION_INPUT_BOUND
        }) {
            let entry = rows
                .iter()
                .find(|entry| {
                    entry["core_codes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|value| value.as_str() == Some(code.as_str()))
                })
                .unwrap_or_else(|| panic!("missing diagnostic migration for {code}"));
            let diagnostic = crate::plan_lowering::failure(code, "mapping probe");
            let (released, _) = released_execution_diagnostic(&diagnostic);
            assert_eq!(entry["new_code"], released.as_str());
            assert_eq!(entry["category"], released.category().as_str());
        }
        for entry in &rows {
            assert_eq!(
                if entry["old_code"] == "solution_scan_limit" {
                    type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT.as_str()
                } else {
                    entry["old_code"].as_str().unwrap()
                },
                entry["new_code"],
                "released match codes remain stable"
            );
        }
        for entry in manifest["transport_codes"].as_array().unwrap() {
            if let Some(reason) = entry.get("reason").and_then(serde_json::Value::as_str) {
                assert_eq!(entry["new_code"], "query_remote_binding_mismatch");
                assert_eq!(
                    reason,
                    if entry["old_code"] == "query_remote_v2_nonce_mismatch" {
                        "nonce"
                    } else {
                        "request"
                    }
                );
                continue;
            }
            let old = entry["old_code"].as_str().unwrap();
            let expected = match old {
                "query_remote_v2_item_limit" => {
                    type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT
                        .as_str()
                        .to_owned()
                }
                "query_remote_v2_statement_limit" => {
                    type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT
                        .as_str()
                        .to_owned()
                }
                "query_remote_v2_envelope_too_large" => {
                    type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT
                        .as_str()
                        .to_owned()
                }
                _ => old.replace("query_remote_v2_", "query_remote_"),
            };
            assert_eq!(entry["new_code"], expected);
        }
    }
}
