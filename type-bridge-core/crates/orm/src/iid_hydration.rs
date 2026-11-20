//! Literal-IID hydration of a selected thing column in the current transaction.

use crate::error::OrmError;
use crate::plan_lowering::{ast, failure, local_variable};
use crate::query_plan_exec::{failure_context, lower, plan_diagnostic_error};
use crate::session::backend::{AnswerLimits, QueryResult, TransactionOps};
use crate::session::staged::{StagedQuery, bounded};
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory};
use type_bridge_contract::query_plan::{QueryPlan, Stage};
use type_bridge_contract::query_remote::StagedPlan;
use type_bridge_core_lib::__internal as tql;

fn evidence_error(message: &'static str) -> Diagnostic {
    failure(
        DiagnosticCategory::Integrity,
        "query_stage_hydration_answer",
        message,
    )
}

const INPUT_NAME: &str = "hydration_iids";

pub(crate) fn template(plan: &QueryPlan) -> Result<String, Diagnostic> {
    let base = ast(tql::render(&lower(plan)?.query))?;
    Ok(format!("{{{INPUT_NAME}}}\n{base}"))
}

/// Build a checked literal identity constraint for a bound thing variable.
pub(crate) fn literal_anchor(variable: &str, iid: &str) -> Result<tql::Pattern, Diagnostic> {
    ast(tql::thing(variable, vec![ast(tql::iid(iid))?]))
}

/// Combine a nonempty set of checked identity constraints into a single predicate.
pub(crate) fn membership_predicate(mut anchors: Vec<tql::Pattern>) -> Option<tql::Pattern> {
    match anchors.len() {
        0 => None,
        1 => anchors.pop(),
        _ => Some(tql::or(
            anchors.into_iter().map(|anchor| vec![anchor]).collect(),
        )),
    }
}

/// Render an IID-fed fetch and its structural trace from the same template.
pub(crate) fn render(
    plan: &QueryPlan,
    iids: &[type_bridge_contract::id::Iid],
) -> Result<StagedQuery, Diagnostic> {
    let Some(Stage::Fetch(document)) = plan.pipeline().last() else {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "query_stage_hydration_template",
            "expected a terminal document fetch",
        ));
    };
    let variable = local_variable(plan.bindings(), document.thing)?;
    let anchors = iids
        .iter()
        .map(|iid| literal_anchor(variable, iid.as_str()))
        .collect::<Result<_, _>>()?;
    let predicate = membership_predicate(anchors).ok_or_else(|| {
        failure(
            DiagnosticCategory::InvalidContract,
            "query_stage_hydration_empty",
            "an empty selection has no hydration statement",
        )
    })?;
    let anchor = ast(tql::render(&tql::pipeline_with_functions(
        Vec::new(),
        vec![tql::match_stage(vec![predicate])],
    )))?;
    let template = template(plan)?;
    // The placeholder denotes a whole match stage, so its name and location
    // stay stable when a chunk contains a different number of IIDs.
    let mut query = StagedQuery::new(template.replacen("{hydration_iids}", &anchor, 1), false)
        .canonical()
        .with_failure_context(failure_context(plan));
    query.redacted_typeql = Some(if plan.remote_inspection() {
        let base = ast(tql::render_remote_inspection(lower(plan)?.query))?;
        format!("{{{INPUT_NAME}}}\n{base}")
    } else {
        template
    });
    query.value_bearing_inputs.insert(INPUT_NAME.to_owned());
    query.fingerprint = Some(plan.shape_fingerprint()?.digest().to_hex());
    Ok(query)
}

fn render_chunk(
    plan: &QueryPlan,
    remaining: &[type_bridge_contract::id::Iid],
    remaining_bytes: u64,
) -> Result<(usize, StagedQuery), Diagnostic> {
    let mut take = remaining
        .len()
        .min(plan.limits().structural.boolean_terms)
        .min(plan.limits().structural.input_rows)
        .max(1);
    loop {
        let query = render(plan, &remaining[..take])?;
        if take == 1
            || (query.typeql.len() <= plan.limits().codec.max_bytes
                && query.typeql.len() as u64 <= remaining_bytes)
        {
            return Ok((take, query));
        }
        take = take.div_ceil(2);
    }
}

pub(crate) fn check_statement_size(
    plan: &QueryPlan,
    query: &StagedQuery,
) -> Result<(), type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic> {
    if query.typeql.len() > plan.limits().codec.max_bytes {
        return Err(crate::projected_batch_executor::resource_limit(
            type_bridge_contract::execution_limits::STATEMENT_SIZE_LIMIT,
            "One hydration IID exceeds the provider statement size ceiling",
            "plan_bytes",
            query.typeql.len() as u64,
            plan.limits().codec.max_bytes as u64,
        ));
    }
    Ok(())
}

/// Aggregate traffic of each selection and statement count for the transaction.
pub(crate) struct HydrationBudget {
    policy: crate::QueryExecutionResourceLimits,
    selections: std::collections::BTreeMap<usize, crate::projected_batch_executor::ExecutionLedger>,
    statements: usize,
}

impl HydrationBudget {
    pub(crate) fn new(
        policy: crate::QueryExecutionResourceLimits,
        static_statements: usize,
    ) -> Self {
        Self {
            policy,
            selections: Default::default(),
            statements: static_statements,
        }
    }

    pub(crate) async fn execute(
        &mut self,
        entry: &StagedPlan,
        source_index: usize,
        selection: &type_bridge_contract::query_remote::StagedAnswer,
        provider: &mut dyn TransactionOps,
        limits: AnswerLimits,
    ) -> Result<QueryResult, OrmError> {
        let dependency = entry.hydration().expect("hydration entry");
        let ledger = self.selections.entry(source_index).or_insert_with(|| {
            let policy = crate::QueryExecutionResourceLimits {
                bytes: dependency
                    .provider_bytes
                    .unwrap_or(u64::MAX)
                    .min(self.policy.bytes),
                ..self.policy
            };
            crate::projected_batch_executor::ExecutionLedger::new(policy, 0)
        });
        execute(
            entry,
            selection,
            provider,
            limits,
            ledger,
            &mut self.statements,
        )
        .await
    }
}

async fn execute(
    entry: &StagedPlan,
    selection: &type_bridge_contract::query_remote::StagedAnswer,
    provider: &mut dyn TransactionOps,
    limits: AnswerLimits,
    ledger: &mut crate::projected_batch_executor::ExecutionLedger,
    read_count: &mut usize,
) -> Result<QueryResult, OrmError> {
    let plan = entry.plan();
    let ids = entry
        .hydration_iids(selection)
        .map_err(plan_diagnostic_error)?;
    let mut remaining = ids.as_slice();
    let mut documents = Vec::new();
    let answer_limits = &limits.answer;
    while !remaining.is_empty() {
        let (take, query) = render_chunk(plan, remaining, ledger.remaining_bytes())
            .map_err(plan_diagnostic_error)?;
        let sdk_error = |diagnostic| OrmError::ExecutionDiagnostic(Box::new(diagnostic));
        check_statement_size(plan, &query).map_err(sdk_error)?;
        *read_count += 1;
        ledger
            .charge_preflight(
                crate::projected_batch_executor::native_request_bytes(&query).map_err(sdk_error)?,
                u32::try_from(*read_count).unwrap_or(u32::MAX),
            )
            .map_err(|diagnostic| {
                if diagnostic.code().as_str()
                    == type_bridge_contract::execution_limits::STATEMENT_COUNT_LIMIT
                {
                    crate::match_request::MatchError::new(
                        crate::match_request::MatchErrorCategory::ResourceLimit,
                        type_bridge_contract::execution_limits::STATEMENT_COUNT_LIMIT,
                        "Model hydration exceeds the provider statement ceiling",
                    )
                    .measurement(
                        type_bridge_contract::execution_limits::scope::PROVIDER_STATEMENT,
                        *read_count as u64,
                        u64::from(ledger.statement_limit()),
                    )
                    .into()
                } else {
                    sdk_error(diagnostic)
                }
            })?;
        let mut chunk_limits = limits.clone();
        chunk_limits.answer.max_bytes = chunk_limits.answer.max_bytes.min(ledger.remaining_bytes());
        chunk_limits.answer.max_items = chunk_limits.answer.max_items.min(ledger.remaining_items());
        let (answer, stats) = bounded(
            answer_limits,
            query.execute_counted(provider, chunk_limits, Some(plan)),
        )
        .await?;
        ledger.record_reply(stats).map_err(sdk_error)?;
        let QueryResult::Documents(chunk) = answer else {
            return Err(plan_diagnostic_error(evidence_error(
                "hydration requires a document result",
            )));
        };
        let with_players =
            matches!(plan.pipeline().last(), Some(Stage::Fetch(fetch)) if !fetch.roles.is_empty());
        let mut by_id = std::collections::BTreeMap::<_, Vec<_>>::new();
        for document in chunk {
            let id = document
                .get("_iid")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    plan_diagnostic_error(evidence_error("hydration document requires a root IID"))
                })?
                .to_owned();
            let rows = by_id.entry(id).or_default();
            if !with_players && !rows.is_empty() {
                return Err(plan_diagnostic_error(evidence_error(
                    "hydration returned a repeated root IID",
                )));
            }
            rows.push(document);
        }
        for iid in &remaining[..take] {
            documents.extend(by_id.remove(iid.as_str()).ok_or_else(|| {
                plan_diagnostic_error(evidence_error("hydration missed a selected root IID"))
            })?);
        }
        if !by_id.is_empty() {
            return Err(plan_diagnostic_error(evidence_error(
                "hydration returned an unselected root IID",
            )));
        }
        remaining = &remaining[take..];
    }
    Ok(QueryResult::Documents(documents))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_budget_halves_the_chunk_until_the_rendered_query_fits() {
        let plan = crate::query_plan_exec::race::purchase_fetch();
        let ids: Vec<_> = (0..8)
            .map(|i| type_bridge_contract::id::Iid::new(format!("0x{i:02x}")).unwrap())
            .collect();
        let expected = render(&plan, &ids[..2]).unwrap();
        let (count, query) = render_chunk(&plan, &ids, expected.typeql.len() as u64).unwrap();
        assert_eq!(count, 2);
        assert_eq!(query.typeql, expected.typeql);
        assert_eq!(query.redacted_typeql, expected.redacted_typeql);
    }
}
