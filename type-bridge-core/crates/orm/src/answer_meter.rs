//! One per-item byte and row budget for provider and semantic answer readers.
use crate::error::OrmError;
use crate::match_request::{MatchError, MatchErrorPathSegment};
use crate::session::backend::{AnswerItem, BoundedAnswerLimits};
use type_bridge_contract::error_code::ErrorCode;

pub(crate) struct AnswerMeter {
    items: u64,
    bytes: u64,
    max_items: u64,
    max_bytes: u64,
}

impl AnswerMeter {
    pub(crate) fn new(limits: &BoundedAnswerLimits) -> Self {
        Self {
            items: 0,
            bytes: 0,
            max_items: limits.max_items,
            max_bytes: limits.max_bytes,
        }
    }

    pub(crate) fn accept(&mut self, item: &AnswerItem) -> Result<(), OrmError> {
        let value = match item {
            AnswerItem::Row(value) | AnswerItem::Document(value) => value,
        };
        self.accept_value(value)
    }

    pub(crate) fn accept_value(&mut self, value: &serde_json::Value) -> Result<(), OrmError> {
        let nested = value.as_object().map_or(0, |fields| {
            fields
                .iter()
                .filter(|(key, _)| {
                    key.starts_with("_members_")
                        || (key.starts_with("_role_") && key.ends_with("_players"))
                })
                .filter_map(|(_, value)| value.as_array())
                .map(|values| values.len() as u64)
                .sum::<u64>()
        });
        let items = self
            .items
            .checked_add(1_u64.saturating_add(nested))
            .ok_or_else(|| {
                limit(
                    ErrorCode::PROCESSED_ITEM_COUNTER_OVERFLOW,
                    "processed provider item counter overflowed",
                    u64::MAX,
                    self.max_items,
                )
            })?;
        if items > self.max_items {
            return Err(limit(
                type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT,
                "provider answer exceeded the processed-item ceiling",
                items,
                self.max_items,
            ));
        }
        let bytes = self
            .bytes
            .checked_add(
                u64::try_from(serde_json::to_vec(value)?.len()).map_err(|_| {
                    limit(
                        ErrorCode::ANSWER_BYTE_COUNTER_OVERFLOW,
                        "encoded provider answer length exceeds the counter range",
                        u64::MAX,
                        self.max_bytes,
                    )
                })?,
            )
            .ok_or_else(|| {
                limit(
                    ErrorCode::ANSWER_BYTE_COUNTER_OVERFLOW,
                    "provider answer byte counter overflowed",
                    u64::MAX,
                    self.max_bytes,
                )
            })?;
        if bytes > self.max_bytes {
            return Err(limit(
                type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT,
                "provider answer exceeded the response-byte ceiling",
                bytes,
                self.max_bytes,
            ));
        }
        self.items = items;
        self.bytes = bytes;
        Ok(())
    }

    pub(crate) fn items(&self) -> u64 {
        self.items
    }
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

fn limit(code: ErrorCode, message: &'static str, actual: u64, maximum: u64) -> OrmError {
    let error = MatchError::new(code, message);
    let error = if type_bridge_contract::execution_limits::message(code.as_str()).is_some() {
        error.with_detail(
            "scope",
            type_bridge_contract::execution_limits::scope::ANSWER_STREAM,
        )
    } else {
        error
    };
    error
        .at(MatchErrorPathSegment::ProviderEvidence)
        .with_detail("actual", actual)
        .with_detail("maximum", maximum)
        .into()
}

/// Repeat semantic metering after the provider's independent raw-stream bounds.
pub(crate) fn meter_result(
    result: &crate::session::backend::QueryResult,
    limits: &BoundedAnswerLimits,
) -> Result<(), OrmError> {
    use crate::session::backend::QueryResult;
    let items = match result {
        QueryResult::Rows(items) | QueryResult::Documents(items) => items,
        QueryResult::Ok => return Ok(()),
    };
    let mut meter = AnswerMeter::new(limits);
    for item in items {
        meter.accept_value(item)?;
    }
    tracing::debug!(target: "type_bridge.plan", items = meter.items(), bytes = meter.bytes(), "type_bridge.plan.answer");
    Ok(())
}

/// Semantic dimensions of thing-fetch documents, shared by direct and staged plans.
pub(crate) struct PlanMeter {
    totals: [u64; 4],
    limits: [u64; 4],
}

impl PlanMeter {
    pub(crate) fn new(limits: &crate::session::backend::AnswerLimits) -> Self {
        Self {
            totals: [0; 4],
            limits: [
                limits.max_graph_nodes,
                limits.max_attribute_values,
                limits.max_collection_members,
                limits.max_role_players,
            ],
        }
    }

    pub(crate) fn accept(
        &mut self,
        answer: &type_bridge_contract::query_remote::StagedAnswer,
    ) -> Result<(), OrmError> {
        let codes = [
            ErrorCode::HYDRATED_THING_LIMIT,
            ErrorCode::HYDRATED_ATTRIBUTE_VALUE_LIMIT,
            ErrorCode::COLLECTED_CONCEPT_LIMIT,
            ErrorCode::HYDRATED_ROLE_PLAYER_LIMIT,
        ];
        for (index, count) in answer.resource_counts().into_iter().enumerate() {
            self.totals[index] = self.totals[index].saturating_add(count);
            if self.totals[index] > self.limits[index] {
                return Err(limit(
                    codes[index],
                    "plan answer exceeded its semantic resource ceiling",
                    self.totals[index],
                    self.limits[index],
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod plan_tests {
    use super::*;
    use crate::session::backend::AnswerLimits;
    use serde_json::json;
    use type_bridge_contract::query_remote::StagedAnswer;

    #[test]
    fn semantic_dimensions_are_aggregate_and_zero_means_no_values() {
        let answer: StagedAnswer = serde_json::from_value(json!({"kind":"documents", "documents":[{
            "_iid":{"kind":"scalar", "value":{"kind":"string", "value":"0x01"}},
            "attributes":{"kind":"document", "fields":{"name":{"kind":"list", "values":[{"kind":"string", "value":"Ada"}, {"kind":"string", "value":"Grace"}]}}},
            "_role_0_players":{"kind":"documents","documents":[{
                "_iid":{"kind":"scalar", "value":{"kind":"string", "value":"0x02"}},
                "_type":{"kind":"scalar", "value":{"kind":"string", "value":"person"}},
                "attributes":{"kind":"document", "fields":{"name":{"kind":"scalar", "value":{"kind":"string", "value":"Lin"}}}}
            }]}
        }]})).unwrap();
        for index in 0..4 {
            let mut meter = PlanMeter::new(&AnswerLimits::default());
            meter.limits[index] = 0;
            assert!(meter.accept(&answer).is_err());
        }
        let mut meter = PlanMeter::new(&AnswerLimits::default());
        meter.limits = [2, 3, 4, 1];
        meter.accept(&answer).unwrap();
        assert_eq!(meter.totals, [2, 3, 4, 1]);
        assert!(meter.accept(&answer).is_err());
    }
}
