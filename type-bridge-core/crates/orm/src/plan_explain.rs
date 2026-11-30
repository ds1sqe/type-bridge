//! Inspection of the same provider program used by staged execution.

use serde::{Deserialize, Serialize};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::TypeId;
use type_bridge_contract::query_plan::{Operation, QueryPlan};

/// Exact provider statements and bounded metadata for a built plan.
///
/// Caller values carried by `given` rows are never included. Embedded plan
/// constants are part of the program and appear exactly as execution sends them.
/// Inputs inlined for TypeDB regex operators use placeholders naming the column.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanExplanation {
    /// Canonical shape fingerprint, excluding transported caller values.
    pub fingerprint: type_bridge_contract::fingerprint::Fingerprint,
    /// Plan wire format.
    pub format: String,
    /// Capabilities the receiver must advertise.
    pub required_capabilities: Vec<String>,
    /// Terminal operation.
    pub operation: Operation,
    /// Binding names and schema-derived possible types.
    pub bindings: Vec<ExplainedBinding>,
    /// Public input declarations; never input values.
    pub inputs: Vec<ExplainedInput>,
    /// Transported input size, including internal snapshot inputs.
    pub given: ExplainedGiven,
    /// TypeQL pipelines in execution order, with inlined input literals redacted.
    pub statements: Vec<String>,
    /// Read statements charged by execution.
    pub read_statements: usize,
    /// Write statements charged by execution.
    pub write_statements: usize,
}

/// One binding's identity and possible thing types; scalar bindings have none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExplainedBinding {
    /// Dense binding identity.
    pub id: u16,
    /// Provider variable, without the dollar prefix.
    pub variable: String,
    /// Schema-derived types, including admitted subtypes.
    pub possible_types: Vec<TypeId>,
}

/// One public input declaration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExplainedInput {
    /// Public variable name.
    pub public_name: String,
    /// Canonical scalar type name.
    pub value_type: String,
    /// Whether a row may omit the value.
    pub optional: bool,
}

/// Value-free summary of the native `given` transport.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExplainedGiven {
    /// Number of transported rows; zero when the program has no inputs.
    pub row_count: usize,
    /// Canonical JSON byte length of transported rows; zero without inputs.
    pub canonical_bytes: usize,
}

impl PlanExplanation {
    /// Encode the common SDK shape with the bounded canonical contract codec.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, Diagnostic> {
        type_bridge_contract::codec::to_canonical_json(self)
    }
}

/// Explain a trusted bound plan through the execution renderer and limits.
pub fn explain(plan: &QueryPlan) -> Result<PlanExplanation, Diagnostic> {
    let query = crate::query_plan_exec::staged_query(plan, true)?;
    describe_query(plan, &query)
}

pub(crate) fn describe_query(
    plan: &QueryPlan,
    query: &crate::session::staged::StagedQuery,
) -> Result<PlanExplanation, Diagnostic> {
    let mut statements = Vec::new();
    if query.snapshot.is_some() {
        statements.push(
            query
                .redacted_snapshot
                .as_deref()
                .unwrap_or("<redacted statement>")
                .to_owned(),
        );
    }
    statements.push(
        query
            .redacted_typeql
            .as_deref()
            .unwrap_or("<redacted statement>")
            .to_owned(),
    );
    let (read_statements, write_statements) = plan.statement_counts();
    let given = match &query.rows {
        Some(rows) => ExplainedGiven {
            row_count: rows.rows.len(),
            canonical_bytes: type_bridge_contract::codec::to_canonical_json(&rows.rows)?.len(),
        },
        None => ExplainedGiven {
            row_count: 0,
            canonical_bytes: 0,
        },
    };
    Ok(PlanExplanation {
        fingerprint: plan.shape_fingerprint()?,
        format: plan.format().to_owned(),
        required_capabilities: plan
            .required_capabilities()
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        operation: plan.operation(),
        bindings: plan
            .bindings()
            .iter()
            .map(|binding| ExplainedBinding {
                id: binding.id().get(),
                variable: binding.variable().as_str().to_owned(),
                possible_types: plan
                    .binding_types(binding.id())
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect(),
            })
            .collect(),
        inputs: plan
            .inputs()
            .iter()
            .map(|input| ExplainedInput {
                public_name: input.public_name().as_str().to_owned(),
                value_type: match input.value_type() {
                    type_bridge_contract::value::ValueTypeTag::Long => "integer",
                    domain => domain.as_str(),
                }
                .to_owned(),
                optional: input.optional(),
            })
            .collect(),
        given,
        statements,
        read_statements,
        write_statements,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_counts_stay_one_read_and_one_write_and_an_unordered_limit_is_refused() {
        let plan = crate::query_plan_exec::race::delete_doctors_returning();
        assert_eq!(plan.statement_counts(), (1, 1));
        let explanation = explain(&plan).unwrap();
        assert_eq!(
            (explanation.read_statements, explanation.write_statements),
            plan.statement_counts()
        );
        let mut wire = serde_json::to_value(&plan).unwrap();
        wire["pipeline"].as_array_mut().unwrap().push(
            serde_json::to_value(type_bridge_contract::query_plan::Stage::Limit { rows: 1 })
                .unwrap(),
        );
        let error = type_bridge_contract::query_plan::decode_query_plan(
            &type_bridge_contract::codec::to_canonical_json(&wire).unwrap(),
            &crate::query_plan_exec::race::schema(),
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "query_plan_unordered_truncation");
    }

    #[test]
    fn explanation_fingerprint_is_independent_of_caller_values() {
        let first = crate::query_plan_exec::race::purchase("short", "I1", "A1");
        let second = crate::query_plan_exec::race::purchase("other", "I2", "A2");
        let explained = explain(&first).unwrap().fingerprint;
        assert_eq!(explained, explain(&second).unwrap().fingerprint);
        assert_ne!(
            explained.digest(),
            first.fingerprint().unwrap().as_fingerprint().digest()
        );
        assert_ne!(
            explained.digest(),
            second.fingerprint().unwrap().as_fingerprint().digest()
        );
    }

    #[test]
    fn decoded_regex_inputs_and_unattributed_constants_are_hidden() {
        use type_bridge_contract::migration_assertion::ValueComparator;
        for comparator in [
            ValueComparator::StartsWith,
            ValueComparator::EndsWith,
            ValueComparator::Like,
        ] {
            let plan = crate::query_plan_exec::race::string_read(
                comparator,
                &["REGEX_SECRET_A", "REGEX_SECRET_B"],
            );
            let mut wire = serde_json::to_value(&plan).unwrap();
            let mut constant = wire["pipeline"][0]["patterns"][2].clone();
            constant["right"] = serde_json::json!({
                "kind": "literal", "value": {"kind": "string", "value": "PLAN_CONSTANT_VISIBLE"}
            });
            wire["pipeline"][0]["patterns"]
                .as_array_mut()
                .unwrap()
                .push(constant);
            let plan = type_bridge_contract::query_plan::decode_query_plan(
                &type_bridge_contract::codec::to_canonical_json(&wire).unwrap(),
                &crate::query_plan_exec::race::schema(),
            )
            .unwrap();
            let explanation = explain(&plan).unwrap();
            let text = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();
            assert!(!text.contains("REGEX_SECRET"));
            assert!(text.contains("{value_"));
            assert!(!text.contains("PLAN_CONSTANT_VISIBLE"));
            let executed = crate::query_plan_exec::staged_query(&plan, true).unwrap();
            assert!(executed.typeql.contains("REGEX_SECRET_A"));
            assert!(executed.typeql.contains("REGEX_SECRET_B"));
        }
    }
    #[test]
    fn public_explain_retains_lower_spans_without_polluting_program_inspection() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        use tracing_subscriber::{
            Layer,
            layer::{Context, SubscriberExt},
        };
        struct LowerSpans(Arc<AtomicUsize>);
        impl<S: tracing::Subscriber> Layer<S> for LowerSpans {
            fn on_new_span(
                &self,
                attributes: &tracing::span::Attributes<'_>,
                _: &tracing::Id,
                _: Context<'_, S>,
            ) {
                if attributes.metadata().name() == "type_bridge.plan.lower" {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = tracing_subscriber::registry().with(LowerSpans(Arc::clone(&count)));
        tracing::dispatcher::with_default(&crate::debug::scoped(subscriber), || {
            let plan = crate::query_plan_exec::race::purchase("buyer", "item", "account");
            crate::execution_program::ExecutionProgram::Bound(std::slice::from_ref(&plan))
                .explain()
                .unwrap();
            assert_eq!(count.load(Ordering::SeqCst), 0);
            explain(&plan).unwrap();
            assert_eq!(count.load(Ordering::SeqCst), 1);
        });
    }
}
