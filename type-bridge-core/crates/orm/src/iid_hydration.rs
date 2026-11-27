//! Literal-IID hydration of a selected thing column in the current transaction.

use crate::error::OrmError;
use crate::plan_lowering::{ast, failure, local_variable};
use crate::query_plan_exec::{failure_context, lower, lower_redacted, plan_diagnostic_error};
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
    let base = if plan.remote_inspection() {
        crate::query_plan_exec::remote_statement_display(lower(plan)?.query)?
    } else if !plan.retains_authored_literals() {
        ast(tql::render_remote_inspection(lower(plan)?.query))?
    } else {
        ast(tql::render(&lower_redacted(plan)?.query))?
    };
    Ok(format!("{{{INPUT_NAME}}}\n{base}"))
}

/// Build a checked literal identity constraint for a bound thing variable.
pub(crate) fn literal_anchor(variable: &str, iid: &str) -> Result<tql::Pattern, Diagnostic> {
    ast(tql::thing(variable, vec![ast(tql::iid(iid))?]))
}

/// Combine a nonempty set of checked identity constraints into a single predicate.
pub(crate) fn membership_predicate(
    mut anchors: Vec<tql::Pattern>,
    limits: type_bridge_contract::limits::StructuralLimits,
) -> Result<Option<tql::Pattern>, Diagnostic> {
    if anchors.is_empty() {
        return Ok(None);
    }
    let mut nodes = anchors.len();
    let mut depth = 1;
    let width = limits.boolean_terms;
    while anchors.len() > 1 {
        if width < 2 || depth >= limits.predicate_depth {
            return Err(failure(
                DiagnosticCategory::ResourceLimit,
                "query_plan_pattern_depth_limit",
                "the configured predicate depth or branch width cannot express this IID membership",
            ));
        }
        let mut parents = Vec::with_capacity(anchors.len().div_ceil(width));
        let mut children = anchors.into_iter();
        while let Some(first) = children.next() {
            if children.len() == 0 {
                parents.push(first);
                break;
            }
            let mut branches = vec![vec![first]];
            branches.extend(children.by_ref().take(width - 1).map(|anchor| vec![anchor]));
            nodes = nodes.saturating_add(1);
            parents.push(tql::or(branches));
        }
        anchors = parents;
        depth += 1;
    }
    if nodes > limits.predicate_nodes {
        return Err(failure(
            DiagnosticCategory::ResourceLimit,
            "query_plan_pattern_node_limit",
            "the IID membership exceeds the configured predicate node ceiling",
        ));
    }
    Ok(anchors.pop())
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
    let predicate = membership_predicate(anchors, plan.limits().structural)?.ok_or_else(|| {
        failure(
            DiagnosticCategory::InvalidContract,
            "query_stage_hydration_empty",
            "an empty selection has no hydration statement",
        )
    })?;
    let anchor_query =
        tql::pipeline_with_functions(Vec::new(), vec![tql::match_stage(vec![predicate])]);
    let base_query = lower(plan)?.query;
    check_statement_nodes(
        plan,
        plan.predicate_nodes()
            .saturating_add(anchor_query.pattern_nodes().saturating_sub(1)),
    )?;
    let anchor = ast(tql::render(&anchor_query))?;
    let base = ast(tql::render(&base_query))?;
    let mut query = StagedQuery::new(format!("{anchor}\n{base}"), false)
        .canonical()
        .with_failure_context(failure_context(plan));
    query.redacted_typeql = Some(template(plan)?);
    query.value_bearing_inputs.insert(INPUT_NAME.to_owned());
    query.fingerprint = Some(plan.shape_fingerprint()?.digest().to_hex());
    Ok(query)
}

fn render_chunk(
    plan: &QueryPlan,
    remaining: &[type_bridge_contract::id::Iid],
    remaining_bytes: u64,
) -> Result<(usize, StagedQuery), Diagnostic> {
    let take = remaining
        .len()
        .min(plan.limits().structural.boolean_terms)
        .min(plan.limits().structural.input_rows);
    let ceiling = (plan.limits().codec.max_bytes as u64).min(remaining_bytes);
    let (take, query, _) = fit_rendered_chunk(
        take,
        ceiling,
        |e: &Diagnostic| structural_split(e.code().as_str()),
        |take| -> Result<_, Diagnostic> {
            let query = render(plan, &remaining[..take])?;
            let bytes = query.typeql.len();
            Ok((query, bytes))
        },
    )?;
    Ok((take, query))
}

/// Halve an admitted nonempty batch until its rendered physical statement fits.
/// A single indivisible item is returned with its measured cost so the caller
/// can report the relevant ledger dimension.
pub(crate) fn fit_rendered_chunk<T, E>(
    mut take: usize,
    ceiling: u64,
    retry: impl Fn(&E) -> bool,
    mut render: impl FnMut(usize) -> Result<(T, usize), E>,
) -> Result<(usize, T, usize), E> {
    debug_assert!(take > 0);
    loop {
        let (item, bytes) = match render(take) {
            Err(error) if take > 1 && retry(&error) => {
                take /= 2;
                continue;
            }
            result => result?,
        };
        if take == 1 || bytes as u64 <= ceiling {
            return Ok((take, item, bytes));
        }
        take = take.div_ceil(2);
    }
}

pub(crate) fn structural_split(code: &str) -> bool {
    matches!(
        code,
        "query_plan_pattern_depth_limit" | "query_plan_pattern_node_limit"
    )
}

fn check_statement_nodes(plan: &QueryPlan, nodes: usize) -> Result<(), Diagnostic> {
    if nodes > plan.limits().structural.predicate_nodes {
        return Err(failure(
            DiagnosticCategory::ResourceLimit,
            "query_plan_pattern_node_limit",
            "the rendered statement exceeds its predicate node ceiling",
        ));
    }
    Ok(())
}

/// Returning deletion emits separate capture and mutation statements. Each
/// physical statement must independently fit the provider ceiling.
pub(crate) fn mutation_bytes(plan: &QueryPlan) -> Result<usize, Diagnostic> {
    let lowered = lower(plan)?;
    check_statement_nodes(plan, lowered.query.pattern_nodes())?;
    if let Some(snapshot) = &lowered.snapshot {
        check_statement_nodes(plan, snapshot.pattern_nodes())?;
    }
    let mutation = ast(tql::render(&lowered.query))?.len();
    let capture = lowered
        .snapshot
        .as_ref()
        .map(|query| ast(tql::render(query)))
        .transpose()?
        .map_or(0, |text| text.len());
    Ok(mutation.max(capture))
}

pub(crate) fn check_statement_size(
    plan: &QueryPlan,
    query: &StagedQuery,
) -> Result<(), type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic> {
    if query.typeql.len() > plan.limits().codec.max_bytes {
        return Err(crate::projected_batch_executor::resource_limit(
            type_bridge_contract::error_code::ErrorCode::STATEMENT_SIZE_LIMIT,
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
                if diagnostic.code()
                    == type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT
                {
                    crate::match_request::MatchError::new(
                        crate::match_request::MatchErrorCategory::ResourceLimit,
                        type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str(),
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
    fn hydration_splits_by_total_statement_nodes_and_depth() {
        use crate::query_plan_exec::race;
        let base = race::purchase_fetch();
        let ids = (0..200)
            .map(|i| type_bridge_contract::id::Iid::new(format!("0x{i:02x}")).unwrap())
            .collect::<Vec<_>>();
        for (nodes, depth) in [(100, 16), (100, 1)] {
            let mut limits = base.limits();
            limits.structural.predicate_nodes = nodes;
            limits.structural.predicate_depth = depth;
            let plan = type_bridge_contract::query_plan::decode_query_plan_with_limits(
                &base.canonical_bytes().unwrap(),
                &race::schema(),
                limits,
            )
            .unwrap();
            let mut remaining = ids.as_slice();
            while !remaining.is_empty() {
                let (take, query) = render_chunk(&plan, remaining, u64::MAX).unwrap();
                assert!(take > 0 && take <= nodes);
                if depth == 1 {
                    assert_eq!(take, 1);
                }
                let physical = tql::parse(&query.typeql).unwrap();
                assert!(physical.pattern_nodes() <= nodes);
                remaining = &remaining[take..];
            }
        }
    }

    #[test]
    fn exact_contract_budget_retains_each_singleton_hydration() {
        use crate::query_plan_exec::race;
        let original = race::purchase_fetch();
        let mut limits = original.limits();
        limits.structural.predicate_nodes = original.predicate_nodes();
        let plan = type_bridge_contract::query_plan::decode_query_plan_with_limits(
            &original.canonical_bytes().unwrap(),
            &race::schema(),
            limits,
        )
        .unwrap();
        let ids = ["0x10", "0x11"].map(|s| type_bridge_contract::id::Iid::new(s).unwrap());
        for start in 0..ids.len() {
            let (take, query) = render_chunk(&plan, &ids[start..], u64::MAX).unwrap();
            assert_eq!(take, 1);
            assert_eq!(
                query.typeql,
                render(&original, &ids[start..start + 1]).unwrap().typeql
            );
        }
    }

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
