//! Lowering and answer resolution for trusted `query-plan/v3` programs.
//!
//! A plain plan lowers to one TypeQL pipeline: a `given` stage carrying
//! every input row when the plan declares inputs, the plan's stages in
//! order, and the projection its operation needs. Plan constants render as
//! literals; caller values reach TypeDB only through `given`. A write's
//! `Matched` answer is the number of rows its pipeline produced, counted from
//! the same answer stream, so a conditional write needs no extra query.
//! Opt-in deletion snapshots first run a read-only capture pipeline with the
//! same prefix and inputs, then delete within that same transaction.

use crate::execution_program::LowerOptions;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::query_remote::StagedReplyBudget;
use type_bridge_core_lib::__internal as tql;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId};
use type_bridge_contract::query_plan::{
    ArithOp, AttachItem, BuiltPlans, Builtin, DeleteItem, Expr, InsertThing, Operation, Pattern,
    QueryPlan, Set, Stage, ThingDocument, WriteReturns,
};
use type_bridge_contract::query_plan::{
    DocumentSource, InputColumn, InputRow, OrderDirection, QueryOperand, QueryOutput, QueryPattern,
};
use type_bridge_contract::query_remote::StagedAnswer;
use type_bridge_contract::query_remote::{RemoteFieldValue, RemoteValue};
use type_bridge_contract::sdk_diagnostic::FailureContext;
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};

use crate::execution_program::ExecutionProgram;

use crate::plan_lowering::{
    ast, given_rows_spec, local_variable, lower_functions, lower_operand,
    lower_scoped_patterns_with_values, reducer_keyword,
};
use crate::session::backend::{GivenRowsSpec, GivenValue, QueryResult};
use crate::session::staged::{PlanSource, StagedQuery};

/// The answer a committed plan resolves to.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PlanAnswer {
    /// Provider rows in provider order.
    Rows(Vec<serde_json::Value>),
    /// Schema-validated fetch documents in provider order.
    Documents(Vec<serde_json::Value>),
    /// Number of rows a read matched.
    ///
    /// The count is taken over the fully loaded answer stream, so the
    /// transaction's row and byte caps bound what can be counted: a read
    /// matching more rows than the cap fails instead of answering.
    Count(u64),
    /// Whether a read matched any row.
    Exists(bool),
    /// Number of rows the write pipeline produced. Zero means nothing was
    /// written, because every write stage runs once per incoming row.
    ///
    /// Like [`Self::Count`], the rows are fully loaded and counted: a write
    /// producing more rows than the transaction's row or byte cap aborts
    /// the commit, so nothing it wrote is kept.
    Matched(u64),
}

impl PlanAnswer {
    /// Decode scalar output columns in declared order for typed SDK tuples.
    /// Direct provider concepts and verified proxy values share this path.
    pub fn scalar_rows(
        &self,
        plan: &QueryPlan,
    ) -> Result<Vec<Vec<type_bridge_contract::value::CanonicalValue>>, Diagnostic> {
        self.scalar_cells(plan, true)?
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|value| value.ok_or_else(staged_answer_shape))
                    .collect()
            })
            .collect()
    }

    /// As [`Self::scalar_rows`], with an empty column as `None` (a reduction
    /// such as `max` over no rows answers nothing). A column whose value
    /// type the plan does not declare, such as a `sum`, is admitted as
    /// answered; the caller checks it against its own type.
    pub fn optional_scalar_rows(
        &self,
        plan: &QueryPlan,
    ) -> Result<Vec<Vec<Option<type_bridge_contract::value::CanonicalValue>>>, Diagnostic> {
        self.scalar_cells(plan, false)
    }

    fn scalar_cells(
        &self,
        plan: &QueryPlan,
        declared_only: bool,
    ) -> Result<Vec<Vec<Option<type_bridge_contract::value::CanonicalValue>>>, Diagnostic> {
        let (Self::Rows(rows), QueryOutput::Rows { columns }) = (self, plan.output()) else {
            return Err(staged_answer_shape());
        };
        let names = columns
            .iter()
            .map(|column| local_variable(plan.bindings(), *column))
            .collect::<Result<Vec<_>, _>>()?;
        rows.iter()
            .map(|row| {
                names
                    .iter()
                    .zip(columns)
                    .map(|(name, binding)| {
                        let value = row_value(row, name, plan.limits().codec)?;
                        match value {
                            RemoteValue::Value { value } | RemoteValue::Attribute { value, .. } => {
                                match plan.scalar_value_type(*binding) {
                                    Some(declared) if declared == value.value_type() => {
                                        Ok(Some(value))
                                    }
                                    None if !declared_only => Ok(Some(value)),
                                    _ => Err(staged_answer_shape()),
                                }
                            }
                            RemoteValue::Absent if !declared_only => Ok(None),
                            RemoteValue::Absent | RemoteValue::Thing { .. } => {
                                Err(staged_answer_shape())
                            }
                        }
                    })
                    .collect()
            })
            .collect()
    }

    /// Project this answer onto the staged wire evidence of `plan`.
    ///
    /// Rows carry one provider concept per output binding, keyed by the
    /// binding's variable. Fetch scalars use the validated schema domains.
    pub fn to_staged(&self, plan: &QueryPlan) -> Result<StagedAnswer, Diagnostic> {
        Ok(match self {
            Self::Count(value) => StagedAnswer::Count { value: *value },
            Self::Exists(value) => StagedAnswer::Exists { value: *value },
            Self::Matched(value) => StagedAnswer::Matched { value: *value },
            Self::Documents(documents) => StagedAnswer::Documents {
                documents: documents
                    .iter()
                    .map(|document| remote_document(document, plan))
                    .collect::<Result<_, _>>()?,
            },
            Self::Rows(rows) => {
                // A thing fetch answers documents under an empty row
                // output; projecting them as rows would drop every value.
                if matches!(plan.pipeline().last(), Some(Stage::Fetch(_))) {
                    return Err(staged_answer_shape());
                }
                let QueryOutput::Rows { columns } = plan.output() else {
                    return Err(staged_answer_shape());
                };
                let names = columns
                    .iter()
                    .map(|column| local_variable(plan.bindings(), *column))
                    .collect::<Result<Vec<_>, _>>()?;
                let rows = rows
                    .iter()
                    .map(|row| {
                        names
                            .iter()
                            .map(|name| remote_value(row, name, plan.limits().codec))
                            .collect()
                    })
                    .collect::<Result<_, _>>()?;
                StagedAnswer::Rows { rows }
            }
        })
    }

    /// Resolve one answer of a verified staged reply. Rows become
    /// objects keyed by the projected variable, holding the typed remote
    /// value; fetched documents retain their validated scalar domains.
    pub fn from_staged(answer: &StagedAnswer, plan: &QueryPlan) -> Result<Self, Diagnostic> {
        answer.validate_for(plan)?;
        Self::from_verified_staged(answer, plan)
    }

    pub(crate) fn from_verified_staged(
        answer: &StagedAnswer,
        plan: &QueryPlan,
    ) -> Result<Self, Diagnostic> {
        let fingerprint = plan.shape_fingerprint()?.digest().to_hex();
        let _span = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.answer", %fingerprint, transport = "proxy").entered();
        tracing::debug!(target: "type_bridge.plan", items = match answer { StagedAnswer::Rows { rows } => rows.len(), StagedAnswer::Documents { documents } => documents.len(), _ => 1 }, wire_bytes = serde_json::to_vec(answer).map_or(0, |bytes| bytes.len()), "type_bridge.plan.answer");
        Ok(match answer {
            StagedAnswer::Count { value } => Self::Count(*value),
            StagedAnswer::Exists { value } => Self::Exists(*value),
            StagedAnswer::Matched { value } => Self::Matched(*value),
            StagedAnswer::Documents { documents } => {
                plan.fetch_document_shape()
                    .ok_or_else(staged_answer_shape)?;
                Self::Documents(
                    documents
                        .iter()
                        .map(document_json)
                        .collect::<Result<_, _>>()?,
                )
            }
            StagedAnswer::Rows { rows } => {
                let QueryOutput::Rows { columns } = plan.output() else {
                    return Err(staged_answer_shape());
                };
                let names = columns
                    .iter()
                    .map(|column| local_variable(plan.bindings(), *column))
                    .collect::<Result<Vec<_>, _>>()?;
                Self::Rows(
                    rows.iter()
                        .map(|row| {
                            names
                                .iter()
                                .zip(row)
                                .map(|(name, value)| {
                                    // A value that cannot serialize is a malformed
                                    // answer, never a silent null.
                                    serde_json::to_value(value)
                                        .map(|value| (name.to_string(), value))
                                        .map_err(|_| staged_value_unserializable())
                                })
                                .collect::<Result<serde_json::Map<_, _>, _>>()
                                .map(serde_json::Value::Object)
                        })
                        .collect::<Result<_, _>>()?,
                )
            }
        })
    }
}

pub(crate) fn check_provider(
    plan: &QueryPlan,
    version: Option<type_bridge_core_lib::version::Version>,
) -> Result<(), Diagnostic> {
    use type_bridge_contract::query_plan::{CAP_NEGATED_GIVEN_IID, supports_negated_given_iid};
    if plan
        .required_capabilities()
        .iter()
        .any(|capability| capability.as_str() == CAP_NEGATED_GIVEN_IID)
        && !supports_negated_given_iid(
            version
                .as_ref()
                .and_then(type_bridge_core_lib::version::semantic_profile_id),
        )
    {
        return Err(Diagnostic::new(
            ErrorCode::QUERY_PLAN_NEGATED_GIVEN_IID_UNSUPPORTED,
            "This provider cannot safely execute nonliteral IID predicates under negation",
        )
        .with_detail("capability", CAP_NEGATED_GIVEN_IID));
    }
    Ok(())
}

impl<'a> ExecutionProgram<'a> {
    pub(crate) fn plans(&self) -> impl ExactSizeIterator<Item = &QueryPlan> {
        let (bound, staged) = match self {
            Self::Bound(plans) => (*plans, &[][..]),
            Self::Staged { entries, .. } => (&[][..], *entries),
        };
        (0..bound.len().max(staged.len()))
            .map(move |index| bound.get(index).unwrap_or_else(|| staged[index].plan()))
    }

    pub(crate) fn validate_dependencies(self) -> Result<(), Diagnostic> {
        if let Self::Staged { entries, schema } = self {
            type_bridge_contract::query_remote::validate_staged_result_refs(entries, schema)?;
        }
        Ok(())
    }

    pub(crate) fn prepare(
        self,
        options: LowerOptions,
        check: impl Fn() -> crate::error::Result<()>,
    ) -> crate::error::Result<PreparedPlanStack<'a>> {
        self.prepare_with(
            crate::execution_program::PlanInspector::Transport { options },
            true,
            check,
            plan_diagnostic_error,
        )
    }

    pub(crate) fn prepare_with<E>(
        self,
        inspector: crate::execution_program::PlanInspector,
        record_lowering: bool,
        check: impl Fn() -> Result<(), E>,
        diagnostic: impl Fn(Diagnostic) -> E,
    ) -> Result<PreparedPlanStack<'a>, E> {
        for plan in self.plans() {
            inspector.check(plan).map_err(&diagnostic)?;
        }
        match self {
            Self::Bound(plans) => {
                let queries = plans
                    .iter()
                    .map(|plan| {
                        check()?;
                        inspector
                            .render_query(plan, record_lowering)
                            .map_err(&diagnostic)
                    })
                    .collect::<Result<Vec<_>, E>>()?;
                Ok(PreparedPlanStack::Bound {
                    plans: plans.iter(),
                    queries: queries.into_iter(),
                })
            }
            Self::Staged { entries, schema } => {
                let prepared = entries
                    .iter()
                    .map(|entry| {
                        check()?;
                        if entry.result_refs().is_empty() && entry.hydration().is_none() {
                            let plan = entry.bound_plan(schema).map_err(&diagnostic)?;
                            let query = inspector
                                .render_query(&plan, record_lowering)
                                .map_err(&diagnostic)?;
                            Ok(Some((plan, query)))
                        } else {
                            #[cfg(type_bridge_test_plan_capture)]
                            if record_lowering && entry.hydration().is_some() {
                                crate::debug::plan_capture::record(entry.plan(), entry.hydration());
                            }
                            // Binding needs provider answers; the same prepared template
                            // is described now and bound by next() after that I/O.
                            Ok(None)
                        }
                    })
                    .collect::<Result<Vec<_>, E>>()?;
                Ok(PreparedPlanStack::Staged {
                    entries: entries.iter(),
                    prepared: prepared.into_iter(),
                    schema,
                })
            }
        }
    }
}

enum ExecutionPlan<'a> {
    Borrowed(&'a QueryPlan),
    Bound(Box<QueryPlan>),
}
impl AsRef<QueryPlan> for ExecutionPlan<'_> {
    fn as_ref(&self) -> &QueryPlan {
        match self {
            Self::Borrowed(plan) => plan,
            Self::Bound(plan) => plan,
        }
    }
}

pub(crate) enum PreparedPlanStack<'a> {
    Bound {
        plans: std::slice::Iter<'a, QueryPlan>,
        queries: std::vec::IntoIter<StagedQuery>,
    },
    Staged {
        entries: std::slice::Iter<'a, type_bridge_contract::query_remote::StagedPlan>,
        prepared: std::vec::IntoIter<Option<(QueryPlan, StagedQuery)>>,
        schema: &'a type_bridge_contract::schema::DeclaredSchema,
    },
}
impl<'a> PreparedPlanStack<'a> {
    fn statement_count(&self) -> usize {
        match self {
            Self::Bound { queries, .. } => queries
                .as_slice()
                .iter()
                .map(|query| 1 + usize::from(query.snapshot.is_some()))
                .sum(),
            Self::Staged { entries, .. } => entries
                .as_slice()
                .iter()
                .filter(|entry| entry.hydration().is_none())
                .map(|entry| {
                    let (reads, writes) = entry.plan().statement_counts();
                    reads + writes
                })
                .sum(),
        }
    }

    fn take_hydration(
        &mut self,
    ) -> Option<(&'a type_bridge_contract::query_remote::StagedPlan, usize)> {
        let Self::Staged {
            entries, prepared, ..
        } = self
        else {
            return None;
        };
        let dependency = entries.as_slice().first()?.hydration()?;
        let entry = entries.next().expect("inspected staged entry");
        let slot = prepared.next().expect("one prepared slot per entry");
        debug_assert!(slot.is_none());
        Some((entry, dependency.source_plan as usize))
    }

    fn next(
        &mut self,
        answers: &[StagedAnswer],
        options: LowerOptions,
    ) -> crate::error::Result<Option<(ExecutionPlan<'a>, StagedQuery)>> {
        match self {
            Self::Bound { plans, queries } => Ok(plans
                .next()
                .zip(queries.next())
                .map(|(plan, query)| (ExecutionPlan::Borrowed(plan), query))),
            Self::Staged {
                entries,
                prepared,
                schema,
            } => {
                let Some(entry) = entries.next() else {
                    return Ok(None);
                };
                let (plan, query) = if let Some(prepared) =
                    prepared.next().expect("one prepared slot per staged entry")
                {
                    prepared
                } else {
                    let source = entry.result_refs()[0].source_plan as usize;
                    let plan = entry
                        .bind_source_result(&answers[source], schema)
                        .map_err(plan_diagnostic_error)?;
                    let query = prepare_query(&plan, options)?;
                    (plan, query)
                };
                Ok(Some((ExecutionPlan::Bound(Box::new(plan)), query)))
            }
        }
    }
}

fn prepare_query(plan: &QueryPlan, options: LowerOptions) -> crate::error::Result<StagedQuery> {
    prepare_statement(plan, options, true).map_err(plan_diagnostic_error)
}

/// The transport choice for a prepared statement, shared with inspection.
/// Inspection suppresses lower-span capture so it cannot duplicate dispatched plans.
pub(crate) fn prepare_statement(
    plan: &QueryPlan,
    options: LowerOptions,
    record_lowering: bool,
) -> Result<StagedQuery, Diagnostic> {
    prepare_statement_with_source(plan, options, record_lowering, None)
}

pub(crate) fn prepare_statement_with_source(
    plan: &QueryPlan,
    options: LowerOptions,
    record_lowering: bool,
    source: Option<&PlanSource>,
) -> Result<StagedQuery, Diagnostic> {
    if record_lowering {
        crate::execution_program::lower_statement(plan, options, source, !options.given)
    } else {
        staged_query_inner(plan, options, None, source, !options.given)
    }
}

/// Execute validated plans in a caller-owned transaction of the appropriate kind.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_plans_counted<'a, const ALLOW_WRITES: bool>(
    provider: &'a mut dyn crate::session::backend::TransactionOps,
    options: LowerOptions,
    plans: &'a [QueryPlan],
    policy: crate::QueryExecutionResourceLimits,
    cancellation: &'a crate::session::backend::AnswerCancellation,
    deadline: crate::QueryExecutionDeadline,
    prepared: Option<Vec<StagedQuery>>,
) -> impl std::future::Future<
    Output = crate::error::Result<(Vec<PlanAnswer>, crate::session::backend::BoundedAnswerStats)>,
> + 'a {
    execute_plan_stack_counted::<ALLOW_WRITES>(
        provider,
        options,
        ExecutionProgram::Bound(plans),
        policy,
        cancellation,
        deadline,
        None,
        prepared.map(|queries| PreparedPlanStack::Bound {
            plans: plans.iter(),
            queries: queries.into_iter(),
        }),
    )
}

/// Refuse a program whose fixed (non-deferred) statements exceed the
/// ceiling, before any statement is sent.
pub(crate) fn check_fixed_statements(
    stack: ExecutionProgram<'_>,
    policy: crate::QueryExecutionResourceLimits,
) -> crate::error::Result<()> {
    let fixed_entries = match stack {
        ExecutionProgram::Bound(plans) => plans.len(),
        ExecutionProgram::Staged { entries, .. } => entries
            .iter()
            .filter(|entry| entry.hydration().is_none())
            .count(),
    };
    if fixed_entries > policy.statement_limit() as usize {
        return Err(crate::match_request::MatchError::new(
            type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
            "plan stack exceeds the provider-statement ceiling",
        )
        .measurement(
            type_bridge_contract::execution_limits::scope::PROVIDER_STATEMENT,
            fixed_entries as u64,
            u64::from(policy.statement_limit()),
        )
        .into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[allow(
    clippy::manual_async_fn,
    reason = "avoid duplicate async argument captures in manager futures"
)]
pub(crate) fn execute_plan_stack_counted<const ALLOW_WRITES: bool>(
    provider: &mut dyn crate::session::backend::TransactionOps,
    options: LowerOptions,
    stack: ExecutionProgram<'_>,
    policy: crate::QueryExecutionResourceLimits,
    cancellation: &crate::session::backend::AnswerCancellation,
    deadline: crate::QueryExecutionDeadline,
    mut reply_budget: Option<&mut StagedReplyBudget>,
    prepared: Option<PreparedPlanStack<'_>>,
) -> impl std::future::Future<
    Output = crate::error::Result<(Vec<PlanAnswer>, crate::session::backend::BoundedAnswerStats)>,
> {
    async move {
        use crate::session::backend::{BoundedAnswerReader, QueryResult};
        let limits = plan_answer_limits(policy, cancellation, deadline)?;
        let check = || BoundedAnswerReader::new(limits.answer.clone()).check_before_read();
        check()?;
        if !ALLOW_WRITES && stack.plans().any(QueryPlan::writes) {
            return Err(plan_execution_error(
                ErrorCode::QUERY_PLAN_READ_ONLY,
                "one-shot plan execution requires read-only plans",
            ));
        }
        check_fixed_statements(stack, policy)?;
        let mut prepared = if let Some(prepared) = prepared {
            prepared
        } else {
            stack.prepare(options, check)?
        };
        if let PreparedPlanStack::Bound { plans, queries } = &prepared
            && (plans.len() != queries.len()
                || (!ALLOW_WRITES && queries.as_slice().iter().any(|query| query.writes)))
        {
            return Err(plan_execution_error(
                ErrorCode::QUERY_PLAN_READ_ONLY,
                "Prepared captures must match the read-only plan stack",
            ));
        }
        let statements = prepared.statement_count();
        if statements > policy.statement_limit() as usize {
            return Err(crate::match_request::MatchError::new(
                type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
                "plan stack exceeds the provider-statement ceiling",
            )
            .measurement(
                type_bridge_contract::execution_limits::scope::PROVIDER_STATEMENT,
                statements as u64,
                u64::from(policy.statement_limit()),
            )
            .into());
        }
        crate::execution_program::trace_program(|| {
            prepared
                .describe()
                .map_err(|error| error.code().as_str().to_owned())
        });
        let mut meter = crate::answer_meter::AnswerMeter::new(&limits.answer);
        let mut semantic = crate::answer_meter::PlanMeter::new(&limits);
        let mut answers = Vec::with_capacity(stack.plans().len());
        let retain_wire = matches!(stack, ExecutionProgram::Staged { entries, .. } if entries.iter().any(|entry| !entry.result_refs().is_empty() || entry.hydration().is_some()));
        let mut wire_answers = if retain_wire {
            Vec::with_capacity(stack.plans().len())
        } else {
            Vec::new()
        };
        let mut hydration = crate::iid_hydration::HydrationBudget::new(policy, statements);
        loop {
            check()?;
            let (plan, result) = if let Some((entry, source)) = prepared.take_hydration() {
                let selection = wire_answers.get(source).ok_or_else(|| {
                    plan_execution_error(
                        ErrorCode::QUERY_STAGE_HYDRATION_ANSWER,
                        "hydration requires an earlier selection",
                    )
                })?;
                let result =
                    Box::pin(hydration.execute(entry, source, selection, provider, limits.clone()))
                        .await?;
                (ExecutionPlan::Borrowed(entry.plan()), result)
            } else {
                let Some((plan, query)) = prepared.next(&wire_answers, options)? else {
                    break;
                };
                let result = crate::session::staged::bounded(
                    &limits.answer,
                    query.execute(provider, limits.clone()),
                )
                .await?;
                (plan, result)
            };
            check()?;
            if let QueryResult::Rows(items) | QueryResult::Documents(items) = &result {
                for item in items {
                    meter.accept_value(item)?;
                }
            }
            let ResolvedPlanAnswer { wire, .. } =
                resolve_plan_with_wire(plan.as_ref(), result).map_err(plan_diagnostic_error)?;
            if let Some(budget) = reply_budget.as_deref_mut() {
                budget
                    .charge(&wire, policy.items)
                    .map_err(crate::match_request::selected_result_executor::adapter_match_error)?;
            }
            semantic.accept(&wire)?;
            answers.push(
                PlanAnswer::from_verified_staged(&wire, plan.as_ref())
                    .map_err(plan_diagnostic_error)?,
            );
            if retain_wire {
                wire_answers.push(wire);
            }
        }
        check()?;
        Ok((
            answers,
            crate::session::backend::BoundedAnswerStats {
                processed_items: meter.items(),
                response_bytes: meter.bytes(),
                stopped_early: false,
            },
        ))
    }
}

pub(crate) fn plan_answer_limits(
    policy: crate::QueryExecutionResourceLimits,
    cancellation: &crate::session::backend::AnswerCancellation,
    deadline: crate::QueryExecutionDeadline,
) -> crate::error::Result<crate::session::backend::AnswerLimits> {
    policy.validate().map_err(|_| invalid_answer_limits())?;
    Ok(crate::session::backend::AnswerLimits {
        answer: crate::session::backend::BoundedAnswerLimits {
            max_items: policy.items,
            max_bytes: policy.bytes,
            deadline: deadline
                .earliest(crate::QueryExecutionDeadline::for_limits(policy))
                .instant(),
            cancellation: cancellation.clone(),
        },
        max_graph_nodes: policy.graph_nodes,
        max_attribute_values: policy.attribute_values,
        max_collection_members: policy.collection_members,
        max_role_players: policy.role_players,
    })
}

pub(crate) fn invalid_answer_limits() -> crate::error::OrmError {
    plan_execution_error(
        ErrorCode::INVALID_ANSWER_LIMITS,
        "answer policy exceeds supported execution ceilings",
    )
}

fn plan_execution_error(code: ErrorCode, message: &'static str) -> crate::error::OrmError {
    crate::match_request::MatchError::new(code, message).into()
}

pub(crate) fn plan_diagnostic_error(diagnostic: Diagnostic) -> crate::error::OrmError {
    crate::execution_diagnostic::plan_answer_error(diagnostic)
}

/// A staged row value that does not serialize as JSON.
fn staged_value_unserializable() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::QUERY_REMOTE_ANSWER_INVALID,
        "a staged reply row value cannot be represented",
    )
}

/// An answer kind must match the validated plan.
/// Merge the answers of a split call. Distinct model selections use the IID
/// across chunks. Positional writes use the input correlation and aliases.
///
/// # Errors
/// Refuses incomplete, extra, mismatched or malformed bulk answers.
pub fn merge_plan_answers(
    plans: &BuiltPlans,
    answers: &[Arc<PlanAnswer>],
    correlations: &[Option<&type_bridge_contract::query_plan::BulkCorrelation>],
) -> Result<Arc<PlanAnswer>, Diagnostic> {
    let bad = || {
        Diagnostic::new(
            ErrorCode::QUERY_REMOTE_DOCUMENT_VALUE,
            "bulk answers do not match their input rows",
        )
    };
    let Some(chunks) = plans.bulk_chunks() else {
        return if answers.len() == 1 {
            Ok(Arc::clone(&answers[0]))
        } else {
            Err(bad())
        };
    };
    if chunks.len() == 0 {
        return match answers {
            [] => Ok(Arc::new(if plans.returns_documents() {
                PlanAnswer::Documents(vec![])
            } else {
                PlanAnswer::Matched(0)
            })),
            [answer]
                if matches!(answer.as_ref(), PlanAnswer::Documents(documents) if documents.is_empty())
                    && plans.returns_documents() =>
            {
                Ok(Arc::clone(answer))
            }
            [answer]
                if matches!(answer.as_ref(), PlanAnswer::Matched(0))
                    && !plans.returns_documents() =>
            {
                Ok(Arc::clone(answer))
            }
            _ => Err(bad()),
        };
    }
    if answers.len() != plans.plans().len() || chunks.len() != answers.len() {
        return Err(bad());
    }
    if !plans.returns_documents() {
        let mut total = 0u64;
        for (chunk, answer) in chunks.clone().zip(answers) {
            let PlanAnswer::Matched(count) = answer.as_ref() else {
                return Err(bad());
            };
            if *count != u64::try_from(chunk.positions.len()).map_err(|_| bad())? {
                return Err(bad());
            }
            total = total.checked_add(*count).ok_or_else(bad)?;
        }
        return Ok(Arc::new(PlanAnswer::Matched(total)));
    }
    // A distinct selection applies across field shapes and chunks as well.
    if plans
        .projection_plan()
        .pipeline()
        .contains(&Stage::Distinct)
    {
        let mut models = BTreeMap::new();
        for answer in answers {
            let PlanAnswer::Documents(documents) = answer.as_ref() else {
                return Err(bad());
            };
            for document in documents {
                let iid = document["_iid"].as_str().ok_or_else(bad)?;
                if models
                    .insert(iid, document)
                    .is_some_and(|previous| previous != document)
                {
                    return Err(bad());
                }
            }
        }
        return Ok(Arc::new(PlanAnswer::Documents(
            models.into_values().cloned().collect(),
        )));
    }
    let count = chunks
        .clone()
        .map(|chunk| chunk.positions.len())
        .sum::<usize>()
        + plans.bulk_aliases().len();
    let mut ordered = vec![None; count];
    for (index, ((_plan, chunk), answer)) in
        plans.plans().iter().zip(chunks).zip(answers).enumerate()
    {
        let PlanAnswer::Documents(documents) = answer.as_ref() else {
            return Err(bad());
        };
        let correlation = correlations
            .get(index)
            .and_then(|proof| *proof)
            .ok_or_else(bad)?;
        if correlation.indices().len() != chunk.positions.len() {
            return Err(bad());
        }
        for (position, source) in chunk.positions.iter().zip(correlation.indices()) {
            let target = ordered.get_mut(*position).ok_or_else(bad)?;
            if target.is_some() {
                return Err(bad());
            }
            *target = Some(documents.get(*source).ok_or_else(bad)?.clone());
        }
    }
    for (position, first) in plans.bulk_aliases() {
        let document = ordered.get(*first).cloned().flatten().ok_or_else(bad)?;
        let target = ordered.get_mut(*position).ok_or_else(bad)?;
        if target.replace(document).is_some() {
            return Err(bad());
        }
    }
    let documents = ordered
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(bad)?;
    Ok(Arc::new(PlanAnswer::Documents(documents)))
}

fn staged_answer_shape() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::QUERY_REMOTE_ANSWER_KIND,
        "answer kind does not match its validated plan",
    )
}

pub(crate) fn parse_plan_scalar(
    value: &serde_json::Value,
    domain: ValueTypeTag,
    limits: type_bridge_contract::limits::CodecLimits,
) -> Result<type_bridge_contract::value::CanonicalValue, Diagnostic> {
    if domain == ValueTypeTag::String
        && let Some(text) = value.as_str()
    {
        type_bridge_contract::value::CanonicalString::new_with_limits(text, limits)
            .map(type_bridge_contract::value::CanonicalValue::String)
    } else if domain == ValueTypeTag::DateTime
        && let Some(text) = value.as_str()
        && let Ok(datetime) = type_bridge_schema::parse_provider_datetime(text)
    {
        Ok(CanonicalValue::DateTime(datetime))
    } else {
        crate::migration_assertion::parse_provider_value(value, domain)
    }
}

pub(crate) fn remote_value(
    row: &serde_json::Value,
    variable: &str,
    limits: type_bridge_contract::limits::CodecLimits,
) -> Result<RemoteValue, Diagnostic> {
    use crate::migration_assertion::{provider_concept_kind, provider_value_type};
    let bad = || {
        Diagnostic::new(
            ErrorCode::QUERY_REMOTE_ANSWER_CONCEPT,
            "provider row evidence is not a typed concept",
        )
    };
    if let Some(value) = row.get(variable)
        && value.get("kind").is_some()
    {
        return type_bridge_contract::query_remote::decode_remote_value_with_limits(
            value.clone(),
            limits,
        );
    }
    let concept = match row.get(variable) {
        Some(serde_json::Value::Null) => return Ok(RemoteValue::Absent),
        Some(serde_json::Value::Object(concept)) => concept,
        _ => return Err(bad()),
    };
    let field = |name: &str| concept.get(name).and_then(|v| v.as_str()).ok_or_else(bad);
    let scalar = || {
        let tag = provider_value_type(field("value_type")?).ok_or_else(bad)?;
        parse_plan_scalar(concept.get("value").ok_or_else(bad)?, tag, limits)
    };
    let category = field("category")?;
    if matches!(category, "value" | "Value") {
        return Ok(RemoteValue::Value { value: scalar()? });
    }
    let kind = provider_concept_kind(category).ok_or_else(bad)?;
    let type_id = TypeId::new(kind, field("label")?).map_err(|_| bad())?;
    Ok(match kind {
        TypeKind::Attribute => RemoteValue::Attribute {
            type_id,
            value: scalar()?,
        },
        _ => RemoteValue::Thing {
            iid: field("iid")?.to_owned(),
            type_id,
        },
    })
}

pub(crate) fn row_value(
    row: &serde_json::Value,
    name: &str,
    limits: type_bridge_contract::limits::CodecLimits,
) -> Result<RemoteValue, Diagnostic> {
    let raw = row.get(name).ok_or_else(staged_answer_shape)?;
    if raw.get("kind").is_some() {
        serde_json::from_value(raw.clone()).map_err(|_| staged_answer_shape())
    } else {
        remote_value(row, name, limits)
    }
}

/// Lower one trusted plan into the official AST plus its `given` rows.
#[derive(Debug)]
pub(crate) struct LoweredPlan {
    pub(crate) query: tql::Query,
    pub(crate) snapshot: Option<tql::Query>,
    pub(crate) given: Option<GivenRowsSpec>,
    pub(crate) value_bearing_inputs: BTreeSet<String>,
    pub(crate) snapshot_value_bearing_inputs: BTreeSet<String>,
}

/// Lower with no server at hand: the newest line's optional form.
pub(crate) fn lower(plan: &QueryPlan) -> Result<LoweredPlan, Diagnostic> {
    lower_inner(plan, false, false, tql::OptionalForm::IsSet)
}

pub(crate) fn lower_redacted(plan: &QueryPlan) -> Result<LoweredPlan, Diagnostic> {
    lower_inner(plan, true, false, tql::OptionalForm::IsSet)
}

/// A unique, canonical IID per input row gives the same match multiplicity
/// as membership when no ordinal, payload, or identity variable is observed.
struct DeleteIidMembership<'a> {
    root: BindingId,
    ids: Vec<&'a str>,
}

impl<'a> DeleteIidMembership<'a> {
    fn from_plan(plan: &'a QueryPlan) -> Option<Self> {
        use type_bridge_contract::migration_assertion::ValueComparator;
        let (patterns, fetch, items) = match plan.pipeline() {
            [
                Stage::Match { patterns },
                Stage::Fetch(fetch),
                Stage::Delete { items },
            ] => (patterns, Some(fetch), items),
            [Stage::Match { patterns }, Stage::Delete { items }] => (patterns, None, items),
            _ => return None,
        };
        let [
            Pattern::Read(QueryPattern::Isa { binding: root, .. }),
            Pattern::Let {
                binding: identity,
                expr: Expr::Iid { binding },
            },
            Pattern::Read(QueryPattern::Value {
                comparator: ValueComparator::Equal,
                left: QueryOperand::Binding { binding: compared },
                right: QueryOperand::Input { column },
            }),
        ] = patterns.as_slice()
        else {
            return None;
        };
        let [input] = plan.inputs() else { return None };
        if root != binding
            || compared != identity
            || column.get() != 0
            || input.optional()
            || input.value_type() != ValueTypeTag::String
            || !matches!(items.as_slice(), [DeleteItem::Thing {binding}] if binding == root)
            || fetch.is_some_and(|f| f.thing != *root || !f.scalars.is_empty())
            || !matches!(plan.output(), QueryOutput::Rows { columns } if columns.is_empty())
        {
            return None;
        }
        let rows = plan.given_rows()?;
        if rows.is_empty() {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            let [Some(CanonicalValue::String(iid))] = row.values() else {
                return None;
            };
            let iid = iid.as_str();
            if !type_bridge_contract::id::is_canonical_thing_iid(iid)
                || iid.bytes().any(|b| b.is_ascii_uppercase())
                || !seen.insert(iid)
            {
                return None;
            }
            ids.push(iid);
        }
        Some(Self { root: *root, ids })
    }

    fn predicate(
        &self,
        plan: &QueryPlan,
        policy: &LiteralComparisonPolicy<'_>,
    ) -> Result<tql::Pattern, Diagnostic> {
        let variable = local_variable(plan.bindings(), self.root)?;
        let name = "root_iids";
        policy.inlined_inputs.borrow_mut().insert(name.to_owned());
        if policy.redact_inputs {
            return ast(tql::thing(variable, vec![ast(tql::iid_placeholder(name))?]));
        }
        let terms = self
            .ids
            .iter()
            .map(|iid| crate::iid_hydration::literal_anchor(variable, iid))
            .collect::<Result<_, _>>()?;
        Ok(
            crate::iid_hydration::membership_predicate(terms, plan.limits().structural)?
                .expect("nonempty membership"),
        )
    }
}

fn lower_inner(
    plan: &QueryPlan,
    redact_inputs: bool,
    inline_inputs: bool,
    optional_form: tql::OptionalForm,
) -> Result<LoweredPlan, Diagnostic> {
    let mut stages = Vec::new();
    let bindings = plan.bindings();
    let inputs = plan.inputs();
    let mut given = if inputs.is_empty() {
        None
    } else {
        let rows = plan.given_rows().ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::QUERY_PLAN_GIVEN_ROWS_MISSING,
                "a plan with input columns executes only with bound given rows",
            )
        })?;
        for value in rows.iter().flat_map(|row| row.values()).flatten() {
            type_bridge_schema::validate_provider_temporal_value(value)?;
        }
        Some(given_rows_spec(inputs, rows)?)
    };
    let membership = DeleteIidMembership::from_plan(plan);
    if membership.is_some() {
        given = None;
    }
    let mut snapshot_iids = snapshot_iid_inputs(plan);
    if !snapshot_iids.is_empty() {
        let encoding_failure = || {
            Diagnostic::new(
                ErrorCode::QUERY_INVOCATION_INPUTS_UNENCODABLE,
                "snapshot input rows cannot be encoded",
            )
        };
        let row_count = given.as_ref().map_or(1, |given| given.rows.len());
        let existing_bytes = given
            .as_ref()
            .map_or(Ok(4), |given| {
                serde_json::to_vec(&given.rows).map(|bytes| bytes.len())
            })
            .map_err(|_| encoding_failure())?;
        let added_bytes = snapshot_iids.iter().try_fold(0_usize, |total, input| {
            let cell = GivenValue::String(input.iid.to_ascii_lowercase());
            let bytes = serde_json::to_vec(&cell).map_err(|_| encoding_failure())?;
            Ok::<_, Diagnostic>(total.saturating_add(bytes.len().saturating_add(1)))
        })?;
        if !plan.limits().structural.allows_input_rows(row_count)
            || !plan.limits().structural.allows_input_bytes(
                existing_bytes.saturating_add(added_bytes.saturating_mul(row_count)),
            )
        {
            return Err(plan.limits().annotate(Diagnostic::new(
                ErrorCode::QUERY_INVOCATION_INPUT_BYTE_LIMIT,
                "snapshot input rows exceed the structural transport ceiling",
            )));
        }
        // Preserve the original snapshot admission preflight even for IID
        // parameters that no longer need an auxiliary transport row.
        snapshot_iids.retain(|input| !input.literal_parameter);
    }
    if !snapshot_iids.is_empty() {
        let given = given.get_or_insert_with(|| GivenRowsSpec {
            variables: Vec::new(),
            rows: vec![Vec::new()],
        });
        for input in &snapshot_iids {
            given.variables.push(input.input.clone());
            for row in &mut given.rows {
                row.push(GivenValue::String(input.iid.to_ascii_lowercase()));
            }
        }
    }
    if inline_inputs && let Some(rows) = given.take() {
        let mut branches = Vec::with_capacity(rows.rows.len());
        for row in rows.rows {
            let mut branch = Vec::new();
            for (column, value) in row.into_iter().enumerate() {
                let value = crate::plan_builders::batch_native::canonical(value)?;
                let present = value.is_some();
                let domain = inputs
                    .get(column)
                    .map_or(ValueTypeTag::String, InputColumn::value_type);
                let value = value.map_or_else(|| inline_placeholder(domain), Ok)?;
                if matches!(&value, CanonicalValue::String(text) if text.as_str().chars().any(char::is_control))
                {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_LITERAL_CONTROL_CHARACTER,
                        "a plan literal cannot carry a control character",
                    ));
                }
                let value = if redact_inputs {
                    inline_placeholder(domain)?
                } else {
                    value
                };
                branch.push(ast(tql::let_value(
                    &[&format!("PlanLiteralCell{column}")],
                    ast(tql::literal(&value))?,
                    false,
                ))?);
                if inputs.get(column).is_some_and(InputColumn::optional) {
                    branch.push(ast(tql::let_value(
                        &[&format!("PlanLiteralPresent{column}")],
                        ast(tql::literal(&CanonicalValue::Long(i64::from(present))))?,
                        false,
                    ))?);
                }
            }
            branches.push(branch);
        }
        stages.push(tql::match_stage(vec![tql::or(branches)]));
        let mut aliases = Vec::new();
        for (column, name) in rows.variables.iter().enumerate() {
            let assignment = ast(tql::let_value(
                &[name.as_str()],
                ast(tql::var(&format!("PlanLiteralCell{column}")))?,
                false,
            ))?;
            aliases.push(if inputs.get(column).is_some_and(InputColumn::optional) {
                tql::optional(vec![
                    ast(tql::compare(
                        ast(tql::var(&format!("PlanLiteralPresent{column}")))?,
                        "==",
                        ast(tql::literal(&CanonicalValue::Long(1)))?,
                    ))?,
                    assignment,
                ])
            } else {
                assignment
            });
        }
        stages.push(tql::match_stage(aliases));
    }
    if given.is_some() {
        if inputs.iter().any(InputColumn::optional) {
            let mut nullable: Vec<_> = inputs
                .iter()
                .map(|column| {
                    (
                        column.public_name().as_str(),
                        column.value_type(),
                        column.optional(),
                    )
                })
                .collect();
            nullable.extend(
                snapshot_iids
                    .iter()
                    .map(|input| (input.input.as_str(), ValueTypeTag::String, false)),
            );
            stages.push(ast(tql::given_nullable(&nullable))?);
        } else {
            let mut columns: Vec<_> = inputs
                .iter()
                .map(|column| (column.public_name().as_str(), column.value_type()))
                .collect();
            columns.extend(
                snapshot_iids
                    .iter()
                    .map(|input| (input.input.as_str(), ValueTypeTag::String)),
            );
            stages.push(ast(tql::given(&columns))?);
        }
    }
    let literal_policy = LiteralComparisonPolicy {
        stage: std::cell::Cell::new(0),
        inputs,
        inlined_inputs: Default::default(),
        // Execution has already charged the real literals before redaction.
        remaining: std::cell::Cell::new(if redact_inputs {
            usize::MAX
        } else {
            plan.limits().codec.max_bytes
        }),
        redact_inputs,
    };
    if inline_inputs && membership.is_none() {
        literal_policy.inlined_inputs.borrow_mut().extend(
            inputs
                .iter()
                .map(|input| input.public_name().as_str().to_owned()),
        );
    }
    let mut scope = Scope {
        plan,
        bindings,
        visible: BTreeSet::new(),
        inputs: std::borrow::Cow::Borrowed(inputs),
        snapshot_iids: snapshot_iids.iter(),
        rows: plan.given_rows().unwrap_or(&[]),
        literal_policy: &literal_policy,
        optional: BTreeSet::new(),
        optional_form,
    };
    let mut snapshot = None;
    let mut snapshot_value_bearing_inputs = BTreeSet::new();
    let dead_forwards = dead_input_forwards(plan);
    // A `select` drops the inputs: one a later stage reads with no forward
    // the plan keeps is forwarded here, `let $alias = $input;` in the
    // leading match, kept by every `select`.
    let forwards: Vec<(type_bridge_contract::query_plan::InputColumnId, String)> = {
        let mut used: BTreeSet<String> = bindings
            .iter()
            .map(|binding| binding.variable().as_str().to_owned())
            .chain(
                inputs
                    .iter()
                    .map(|input| input.public_name().as_str().to_owned()),
            )
            .collect();
        plan.unforwarded_inputs_after_select()
            .into_iter()
            .filter_map(|column| inputs.iter().find(|input| input.id() == column))
            .map(|input| {
                let mut alias = format!("{}_forward", input.public_name().as_str());
                while !used.insert(alias.clone()) {
                    alias.push('x');
                }
                (input.id(), alias)
            })
            .collect()
    };
    for (index, stage) in plan.pipeline().iter().enumerate() {
        if snapshot.is_some()
            && matches!(
                stage,
                Stage::Sort { .. } | Stage::Offset { .. } | Stage::Limit { .. }
            )
        {
            // The trailing answer window has already shaped the capture.
            continue;
        }
        match stage {
            Stage::Match { patterns } => {
                let mut omitted = dead_optional_attributes(plan.pipeline(), index);
                omitted.extend(patterns.iter().enumerate().filter_map(|(position, pattern)| {
                    matches!(pattern, Pattern::Let { binding, .. } if dead_forwards.contains(binding))
                        .then_some(position)
                }));
                let mut lowered = if let Some(membership) = &membership {
                    let mut lowered = scope.patterns(index, &patterns[..1], &omitted)?;
                    lowered.push(membership.predicate(plan, &literal_policy)?);
                    lowered
                } else {
                    scope.patterns(index, patterns, &omitted)?
                };
                if index == 0 {
                    for (column, alias) in &forwards {
                        lowered.push(ast(tql::let_value(
                            &[alias.as_str()],
                            lower_operand(
                                &scope.inputs,
                                bindings,
                                &QueryOperand::Input { column: *column },
                                None,
                            )?,
                            false,
                        ))?);
                    }
                }
                stages.push(scope.match_stage(lowered)?);
                // A binding established only inside a `try` is optional
                // until a later match establishes it outright.
                let mut mandatory = BTreeSet::new();
                let mut in_try = BTreeSet::new();
                for (position, pattern) in patterns.iter().enumerate() {
                    if omitted.contains(&position) {
                        continue;
                    }
                    match pattern {
                        Pattern::Read(pattern @ QueryPattern::Try { .. }) => {
                            produced_bindings(pattern, &mut in_try);
                        }
                        Pattern::Read(pattern) => produced_bindings(pattern, &mut mandatory),
                        Pattern::Let { binding, .. } => {
                            mandatory.insert(*binding);
                        }
                        Pattern::Iid { .. } => {}
                    }
                }
                scope
                    .optional
                    .retain(|binding| !mandatory.contains(binding));
                scope.optional.extend(
                    in_try
                        .iter()
                        .filter(|binding| {
                            !mandatory.contains(binding) && !scope.visible.contains(binding)
                        })
                        .copied(),
                );
                scope.visible.extend(mandatory);
                scope.visible.extend(in_try);
            }
            Stage::Insert { things } => {
                stages.push(tql::insert(scope.things(index, things, false)?));
                scope.establish(things);
            }
            // A put matches before it inserts: `isa!` keeps the match to the
            // declared concrete type, so a subtype instance is never taken.
            Stage::Put {
                things,
                include_subtypes,
            } => {
                stages.push(tql::put(scope.things(index, things, !include_subtypes)?));
                scope.establish(things);
            }
            Stage::Update { sets } => stages.push(tql::update(
                sets.iter()
                    .enumerate()
                    .map(|(field, set)| scope.set(index, field, set))
                    .collect::<Result<_, _>>()?,
            )),
            Stage::Delete { items } => scope.delete(index, items, &mut stages)?,
            Stage::Select { bindings } => {
                let bindings = bindings
                    .iter()
                    .copied()
                    .filter(|binding| !dead_forwards.contains(binding))
                    .collect::<Vec<_>>();
                let mut names = scope.names(&bindings)?;
                names.extend(forwards.iter().map(|(_, alias)| alias.as_str()));
                stages.push(ast(tql::select(&names))?);
                scope.retain_input_names(&bindings, &forwards)?;
                scope.visible = bindings.iter().copied().collect();
                scope
                    .optional
                    .retain(|binding| scope.visible.contains(binding));
            }
            Stage::Require { bindings } => {
                stages.push(ast(tql::require(&scope.names(bindings)?))?);
            }
            Stage::Distinct => stages.push(tql::distinct()),
            Stage::Reduce {
                assignments,
                groups,
            } => {
                let retained = groups
                    .iter()
                    .copied()
                    .chain(assignments.iter().map(|assignment| assignment.assigned()))
                    .collect();
                // TypeDB leaves a partial reducer's output unset on an empty
                // group, and keeps a group key on an optional binding optional.
                let optional = assignments
                    .iter()
                    .filter(|assignment| !assignment.reducer().total_without_groups())
                    .map(|assignment| assignment.assigned())
                    .chain(
                        groups
                            .iter()
                            .copied()
                            .filter(|group| scope.optional.contains(group)),
                    )
                    .collect();
                let assignments = assignments
                    .iter()
                    .map(|assignment| {
                        Ok((
                            scope.name(assignment.assigned())?,
                            ast(tql::reducer(
                                reducer_keyword(assignment.reducer()),
                                assignment
                                    .input()
                                    .map(|input| scope.name(input))
                                    .transpose()?,
                            ))?,
                        ))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                stages.push(ast(tql::reduce_stage(assignments, &scope.names(groups)?))?);
                scope.visible = retained;
                scope.optional = optional;
            }
            Stage::Sort { .. } | Stage::Offset { .. } | Stage::Limit { .. } => {
                stages.push(scope.window(stage)?);
            }
            Stage::Fetch(document) => {
                if plan.fetched_thing_is_deleted() {
                    let mut captured = stages.clone();
                    // After-delete windows narrow the returned snapshots.
                    // The deletion statement still sees the entire match.
                    for stage in &plan.pipeline()[index + 2..] {
                        captured.push(scope.window(stage)?);
                    }
                    let mut complete = document.clone();
                    // Do not let role expansion remove a root from the snapshot
                    // while the deletion statement still selects that root.
                    for role in &mut complete.roles {
                        role.required = false;
                    }
                    scope.fetch(&complete, &mut captured)?;
                    snapshot_value_bearing_inputs = literal_policy.inlined_inputs.borrow().clone();
                    snapshot = Some(tql::pipeline_with_functions(
                        lower_functions(inputs, plan.functions())?,
                        captured,
                    ));
                } else {
                    scope.fetch(document, &mut stages)?;
                }
            }
            // Additions to bound things are an insert stage over existing
            // variables; nothing fresh is created.
            Stage::Attach { items } => stages.push(tql::insert(
                items
                    .iter()
                    .enumerate()
                    .map(|(field, item)| scope.attach(index, field, item))
                    .collect::<Result<_, _>>()?,
            )),
            _ => {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_STAGE_UNSUPPORTED,
                    "this executor cannot lower the plan stage",
                ));
            }
        }
    }
    let projects = matches!(
        plan.operation(),
        Operation::Rows
            | Operation::Write {
                returns: WriteReturns::Rows
            }
    );
    match plan.output() {
        // A pipeline ending in `select columns; distinct;` already projects them.
        QueryOutput::Rows { columns }
            if projects
                && !columns.is_empty()
                && !matches!(
                    plan.pipeline(),
                    [.., Stage::Select { bindings }, Stage::Distinct] if bindings == columns
                ) =>
        {
            stages.push(ast(tql::select(&scope.names(columns)?))?);
        }
        QueryOutput::Documents { fields } if projects => {
            let entries = fields
                .iter()
                .map(|field| {
                    let value = match field.source() {
                        DocumentSource::Binding { binding } => ast(tql::fetch_read(
                            scope.optional_form,
                            scope.name(*binding)?,
                            scope.optional.contains(binding),
                        ))?,
                        DocumentSource::AttributeList { attribute, owner } => {
                            ast(tql::fetch_attribute(
                                scope.name(*owner)?,
                                attribute.label().as_str(),
                                true,
                            ))?
                        }
                    };
                    Ok((field.key().as_str(), value))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            stages.push(ast(tql::fetch(entries))?);
        }
        _ if plan.operation() == Operation::Exists => stages.push(tql::limit(1)),
        // The server counts the rows, read or written; only their number
        // comes back.
        _ if matches!(
            plan.operation(),
            Operation::Count
                | Operation::Write {
                    returns: WriteReturns::Matched
                }
        ) =>
        {
            stages.push(ast(tql::reduce_stage(
                vec![(COUNT_VARIABLE, ast(tql::reducer("count", None))?)],
                &[],
            ))?);
        }
        _ => {}
    }
    let functions = lower_functions(inputs, plan.functions())?;
    Ok(LoweredPlan {
        query: tql::pipeline_with_functions(functions, stages),
        value_bearing_inputs: literal_policy.inlined_inputs.into_inner(),
        snapshot,
        snapshot_value_bearing_inputs,
        given,
    })
}

/// Lower, render and bound one plan as a staged provider query.
fn inline_placeholder(domain: ValueTypeTag) -> Result<CanonicalValue, Diagnostic> {
    use type_bridge_contract::value::{CanonicalDouble, CanonicalString, DecimalValue};
    Ok(match domain {
        ValueTypeTag::String => CanonicalValue::String(CanonicalString::new("<input>")?),
        ValueTypeTag::Long => CanonicalValue::Long(0),
        ValueTypeTag::Double => CanonicalValue::Double(CanonicalDouble::new(0.0)?),
        ValueTypeTag::Boolean => CanonicalValue::Boolean(false),
        ValueTypeTag::Date => CanonicalValue::Date("1970-01-01".parse()?),
        ValueTypeTag::DateTime => CanonicalValue::DateTime("1970-01-01T00:00:00".parse()?),
        ValueTypeTag::DateTimeTz => CanonicalValue::DateTimeTz("1970-01-01T00:00:00Z".parse()?),
        ValueTypeTag::Decimal => CanonicalValue::Decimal(DecimalValue::new("0dec")?),
        ValueTypeTag::Duration => CanonicalValue::Duration("P0D".parse()?),
    })
}

/// A read lowered with literal inputs and no server at hand.
pub(crate) fn staged_literal_query(plan: &QueryPlan) -> Result<StagedQuery, Diagnostic> {
    crate::execution_program::lower_statement(plan, LowerOptions::offline(false), None, true)
}

/// A statement lowered with no server at hand (explanation, tests).
pub(crate) fn staged_query(
    plan: &QueryPlan,
    supports_given_rows: bool,
) -> Result<StagedQuery, Diagnostic> {
    crate::execution_program::lower_statement(
        plan,
        LowerOptions::offline(supports_given_rows),
        None,
        false,
    )
}

pub(crate) fn staged_query_with_source(
    source: &PlanSource,
    options: LowerOptions,
) -> Result<StagedQuery, Diagnostic> {
    crate::execution_program::lower_statement(source.plan()?, options, Some(source), false)
}

pub(crate) fn staged_query_inner(
    plan: &QueryPlan,
    options: LowerOptions,
    fingerprint: Option<String>,
    source: Option<&PlanSource>,
    inline_inputs: bool,
) -> Result<StagedQuery, Diagnostic> {
    let LoweredPlan {
        query,
        snapshot,
        given,
        value_bearing_inputs,
        snapshot_value_bearing_inputs,
    } = lower_inner(plan, false, inline_inputs, options.optional_form)?;
    if given.is_some() && !options.given {
        return Err(Diagnostic::new(
            ErrorCode::QUERY_PLAN_GIVEN_TRANSPORT_UNSUPPORTED,
            "this plan requires the native given transport capability",
        ));
    }
    let typeql = ast(tql::render(&query))?;
    if typeql.len() > plan.limits().codec.max_bytes {
        return Err(plan.limits().annotate(Diagnostic::new(
            ErrorCode::QUERY_PLAN_LOWERED_TYPEQL_BYTE_LIMIT,
            "lowered TypeQL exceeds the canonical protocol byte ceiling",
        )));
    }
    let mut staged = StagedQuery::new(typeql, plan.writes())
        .canonical()
        .with_failure_context(failure_context(plan));
    staged.fingerprint = fingerprint;
    let display = |query: tql::Query| {
        if plan.remote_inspection() {
            remote_statement_display(query)
        } else if plan.retains_authored_literals() {
            ast(tql::render(&query))
        } else {
            ast(tql::render_remote_inspection(query))
        }
    };
    let inspected = if !plan.remote_inspection()
        && !value_bearing_inputs.is_empty()
        && (plan.known_inspection() || !plan.has_literal_parameters())
    {
        Some(lower_inner(
            plan,
            true,
            inline_inputs,
            options.optional_form,
        )?)
    } else {
        None
    };
    let separately_lowered = inspected.is_some();
    let (display_query, display_snapshot) = inspected.map_or((query, None), |redacted| {
        (redacted.query, redacted.snapshot)
    });
    staged.redacted_typeql = Some(display(display_query)?);
    if let Some(snapshot) = snapshot {
        let snapshot_text = ast(tql::render(&snapshot))?;
        staged.redacted_snapshot = Some(match display_snapshot {
            Some(redacted) => display(redacted)?,
            None if separately_lowered => ast(tql::render_remote_inspection(snapshot))?,
            None => display(snapshot)?,
        });
        if snapshot_text.len() > plan.limits().codec.max_bytes {
            return Err(plan.limits().annotate(Diagnostic::new(
                ErrorCode::QUERY_PLAN_LOWERED_TYPEQL_BYTE_LIMIT,
                "lowered snapshot TypeQL exceeds the canonical protocol byte ceiling",
            )));
        }
        staged.snapshot = Some(Box::new((
            snapshot_text,
            source
                .cloned()
                .unwrap_or_else(|| PlanSource::Owned(std::sync::Arc::new(plan.clone()))),
            snapshot_value_bearing_inputs,
        )));
    }
    staged.value_bearing_inputs = value_bearing_inputs;
    if let Some(rows) = given {
        staged = staged.with_rows(rows);
    }
    Ok(staged)
}

/// The server has no explain route. If a listener is attached after a
/// statement is prepared, its trace still has a value-free fallback.
pub(crate) fn remote_statement_display(query: tql::Query) -> Result<String, Diagnostic> {
    if tracing::enabled!(target: "type_bridge.io", tracing::Level::TRACE)
        || tracing::enabled!(target: "type_bridge.plan", tracing::Level::TRACE)
    {
        ast(tql::render_remote_inspection(query))
    } else {
        Ok("<redacted statement>".into())
    }
}

/// Validate capture evidence before dispatching the destructive statement.
pub(crate) fn validate_snapshot(plan: &QueryPlan, result: &QueryResult) -> Result<(), Diagnostic> {
    let QueryResult::Documents(documents) = result else {
        return Err(staged_answer_shape());
    };
    for document in documents {
        remote_document(document, plan)?;
    }
    Ok(())
}

/// Documents answered per input row of a put: a grouped put answers each
/// row's `ordinal` scalar; a single-row put answers none.
#[derive(Default)]
pub(crate) struct PutRowDocuments(std::collections::BTreeMap<Option<String>, usize>);

impl PutRowDocuments {
    /// Count one document and return how many its row has answered.
    pub(crate) fn count(&mut self, document: &serde_json::Value) -> usize {
        let row = document.get("ordinal").map(ToString::to_string);
        let count = self.0.entry(row).or_default();
        *count += 1;
        *count
    }
}

/// Validate document evidence before a transaction can commit.
pub(crate) fn resolve_plan(
    plan: &QueryPlan,
    result: QueryResult,
) -> Result<PlanAnswer, Diagnostic> {
    resolve_plan_with_wire(plan, result).map(|resolved| resolved.answer)
}

pub(crate) struct ResolvedPlanAnswer {
    pub answer: PlanAnswer,
    pub wire: StagedAnswer,
    pub correlation: Option<Arc<type_bridge_contract::query_plan::BulkCorrelation>>,
}

pub(crate) fn resolve_plan_with_wire(
    plan: &QueryPlan,
    result: QueryResult,
) -> Result<ResolvedPlanAnswer, Diagnostic> {
    if plan.fetch_document_shape().is_some() {
        let QueryResult::Documents(documents) = result else {
            return Err(staged_answer_shape());
        };
        let mut rows = PutRowDocuments::default();
        for document in &documents {
            plan.validate_single_row_put_answer(rows.count(document))?;
        }
        let documents = documents
            .iter()
            .map(|document| remote_document(document, plan))
            .collect::<Result<Vec<_>, _>>()?;
        let correlation = plan
            .standalone_entity_rows()
            .map(|expected| expected.correlate_proof(&documents).map(Arc::new))
            .transpose()?;
        let answer = PlanAnswer::Documents(
            documents
                .iter()
                .map(document_json)
                .collect::<Result<_, _>>()?,
        );
        return Ok(ResolvedPlanAnswer {
            answer,
            wire: StagedAnswer::Documents { documents },
            correlation,
        });
    }
    if matches!(result, QueryResult::Documents(_)) {
        return Err(staged_answer_shape());
    }
    let answer = resolve(plan.operation(), result)?;
    match &answer {
        PlanAnswer::Matched(count) | PlanAnswer::Count(count) => {
            plan.validate_standalone_entity_row_count(*count)?
        }
        PlanAnswer::Rows(rows) => plan
            .validate_standalone_entity_row_count(u64::try_from(rows.len()).unwrap_or(u64::MAX))?,
        _ => {}
    }
    let wire = answer.to_staged(plan)?;
    wire.validate_for(plan)?;
    Ok(ResolvedPlanAnswer {
        answer,
        wire,
        correlation: None,
    })
}

#[cfg(test)]
thread_local! {
    static DOCUMENT_VALIDATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(test)]
pub(crate) fn take_document_validation_count() -> usize {
    DOCUMENT_VALIDATIONS.with(|count| count.replace(0))
}

pub(crate) fn remote_document(
    document: &serde_json::Value,
    plan: &QueryPlan,
) -> Result<BTreeMap<String, RemoteFieldValue>, Diagnostic> {
    let shape = plan
        .fetch_document_shape()
        .ok_or_else(staged_answer_shape)?;
    let fields = decode_document(document, plan, shape, None)?;
    shape.validate(&fields)?;
    #[cfg(test)]
    DOCUMENT_VALIDATIONS.with(|count| count.set(count.get() + 1));
    Ok(fields)
}

fn decode_document(
    document: &serde_json::Value,
    plan: &QueryPlan,
    shape: &type_bridge_contract::query_plan::FetchDocumentShape,
    context_role: Option<usize>,
) -> Result<BTreeMap<String, RemoteFieldValue>, Diagnostic> {
    let object = document.as_object().ok_or_else(staged_answer_shape)?;
    object
        .iter()
        .map(|(key, value)| {
            let field = if value.is_null() {
                RemoteFieldValue::Absent
            } else if let Some(role) = key
                .strip_prefix("_role_")
                .and_then(|key| key.strip_suffix("_players"))
                .and_then(|key| key.parse().ok())
            {
                RemoteFieldValue::Documents {
                    documents: value
                        .as_array()
                        .ok_or_else(staged_answer_shape)?
                        .iter()
                        .map(|player| decode_document(player, plan, shape, Some(role)))
                        .collect::<Result<_, _>>()?,
                }
            } else if key == "attributes" || key.ends_with("_attributes") {
                let role = if key == "attributes" {
                    context_role
                } else {
                    Some(
                        key.strip_prefix("_role_")
                            .and_then(|s| s.strip_suffix("_attributes"))
                            .and_then(|s| s.parse::<usize>().ok())
                            .ok_or_else(staged_answer_shape)?,
                    )
                };
                let type_key = if key == "attributes" {
                    "_type".to_owned()
                } else {
                    format!("_role_{}_type", role.ok_or_else(staged_answer_shape)?)
                };
                let type_label = object
                    .get(&type_key)
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(staged_answer_shape)?;
                let fields = value
                    .as_object()
                    .ok_or_else(staged_answer_shape)?
                    .iter()
                    .map(|(name, values)| {
                        let domain = shape
                            .attribute_domain(role, type_label, name)
                            .ok_or_else(staged_answer_shape)?;
                        let field = if let Some(values) = values.as_array() {
                            RemoteFieldValue::List {
                                values: values
                                    .iter()
                                    .map(|value| {
                                        parse_plan_scalar(value, domain, plan.limits().codec)
                                    })
                                    .collect::<Result<_, _>>()?,
                            }
                        } else if values.is_null() {
                            RemoteFieldValue::Absent
                        } else {
                            RemoteFieldValue::Scalar {
                                value: parse_plan_scalar(values, domain, plan.limits().codec)?,
                            }
                        };
                        Ok((name.clone(), field))
                    })
                    .collect::<Result<_, Diagnostic>>()?;
                RemoteFieldValue::Document { fields }
            } else {
                RemoteFieldValue::Scalar {
                    value: parse_plan_scalar(
                        value,
                        if context_role.is_none() {
                            shape.scalar_domain(key).unwrap_or(ValueTypeTag::String)
                        } else {
                            ValueTypeTag::String
                        },
                        plan.limits().codec,
                    )?,
                }
            };
            Ok((key.clone(), field))
        })
        .collect()
}

pub(crate) fn document_json(
    fields: &BTreeMap<String, RemoteFieldValue>,
) -> Result<serde_json::Value, Diagnostic> {
    fields
        .iter()
        .map(|(key, field)| {
            let value = match field {
                RemoteFieldValue::Documents { documents } => serde_json::Value::Array(
                    documents
                        .iter()
                        .map(document_json)
                        .collect::<Result<_, _>>()?,
                ),
                RemoteFieldValue::Absent => serde_json::Value::Null,
                RemoteFieldValue::Scalar { value } => scalar_json(value)?,
                RemoteFieldValue::List { values } => serde_json::Value::Array(
                    values.iter().map(scalar_json).collect::<Result<_, _>>()?,
                ),
                RemoteFieldValue::Document { fields } => document_json(fields)?,
            };
            Ok((key.clone(), value))
        })
        .collect::<Result<serde_json::Map<_, _>, _>>()
        .map(serde_json::Value::Object)
}

pub(crate) fn scalar_json(
    value: &type_bridge_contract::value::CanonicalValue,
) -> Result<serde_json::Value, Diagnostic> {
    use crate::value::AttributeValue;
    let value = crate::runtime_projection::attribute_value_from_canonical(value);
    Ok(match value {
        AttributeValue::Long(value) => value.into(),
        AttributeValue::Double(value) => serde_json::Number::from_f64(value)
            .ok_or_else(staged_answer_shape)?
            .into(),
        AttributeValue::Boolean(value) => value.into(),
        AttributeValue::String(value)
        | AttributeValue::Date(value)
        | AttributeValue::DateTime(value)
        | AttributeValue::DateTimeTZ(value)
        | AttributeValue::Decimal(value)
        | AttributeValue::Duration(value) => value.into(),
    })
}

/// The variable a count plan's lowered `reduce` assigns; a plan variable
/// cannot start with an uppercase letter, so it never collides.
const COUNT_VARIABLE: &str = "PlanCount";

/// Resolve the provider answer of one executed plan.
///
/// This runs before the provider commit, so a malformed answer aborts the
/// transaction instead of surfacing after the writes are durable.
pub(crate) fn resolve(operation: Operation, result: QueryResult) -> Result<PlanAnswer, Diagnostic> {
    let shape = |message| Diagnostic::new(ErrorCode::QUERY_PLAN_ANSWER_SHAPE, message);
    let items = match result {
        QueryResult::Rows(items) | QueryResult::Documents(items) => items,
        QueryResult::Ok => return Err(shape("a plan pipeline answered without a row stream")),
    };
    // The one reduced count a count or a matched write answers.
    let counted = |items: &[serde_json::Value]| {
        let one = || shape("a counted plan answered without one count row");
        let [row] = items else {
            return Err(one());
        };
        match remote_value(
            row,
            COUNT_VARIABLE,
            type_bridge_contract::limits::CodecLimits::CANONICAL,
        )? {
            RemoteValue::Value {
                value: type_bridge_contract::value::CanonicalValue::Long(count),
            } => u64::try_from(count).map_err(|_| one()),
            _ => Err(one()),
        }
    };
    Ok(match operation {
        Operation::Rows
        | Operation::Write {
            returns: WriteReturns::Rows,
        } => PlanAnswer::Rows(items),
        Operation::Count => PlanAnswer::Count(counted(&items)?),
        Operation::Exists => PlanAnswer::Exists(!items.is_empty()),
        Operation::Write {
            returns: WriteReturns::Matched,
        } => PlanAnswer::Matched(counted(&items)?),
    })
}

/// Value-free schema identities of the plan's first write.
pub(crate) fn failure_context(plan: &QueryPlan) -> FailureContext {
    for stage in plan.pipeline() {
        match stage {
            Stage::Update { sets } => {
                if let Some(Set::Field { field, .. }) = sets.first() {
                    return FailureContext::new(Some(field.owner().clone()), Some(field.clone()));
                }
            }
            Stage::Delete { items } => {
                if let Some(DeleteItem::Has { field, .. } | DeleteItem::HasValue { field, .. }) =
                    items.first()
                {
                    return FailureContext::new(Some(field.owner().clone()), Some(field.clone()));
                }
            }
            Stage::Insert { things } | Stage::Put { things, .. } => {
                if let Some(thing) = things.first() {
                    return FailureContext::new(Some(thing.type_id.clone()), None);
                }
            }
            _ => {}
        }
    }
    FailureContext::default()
}

struct SnapshotIidInput<'a> {
    literal_parameter: bool,
    iid: &'a str,
    input: String,
    actual: String,
}

fn snapshot_iid_inputs(plan: &QueryPlan) -> Vec<SnapshotIidInput<'_>> {
    if !plan.fetched_thing_is_deleted() {
        return Vec::new();
    }
    let mut names: BTreeSet<String> = plan
        .bindings()
        .iter()
        .map(|binding| binding.variable().as_str().to_owned())
        .chain(
            plan.inputs()
                .iter()
                .map(|input| input.public_name().as_str().to_owned()),
        )
        .collect();
    let mut ordinal = 0;
    let mut fresh = || loop {
        let name = format!("delete_snapshot_iid{ordinal}");
        ordinal += 1;
        if names.insert(name.clone()) {
            break name;
        }
    };
    let mut result = Vec::new();
    for (stage_index, stage) in plan.pipeline().iter().enumerate() {
        if let Stage::Match { patterns } = stage {
            for (index, pattern) in patterns.iter().enumerate() {
                if let Pattern::Iid { iid, .. } = pattern {
                    result.push(SnapshotIidInput {
                        literal_parameter: plan.root_iid_parameter(stage_index, index).is_some(),
                        iid,
                        input: fresh(),
                        actual: fresh(),
                    });
                }
            }
        }
    }
    result
}

pub(crate) struct LiteralComparisonPolicy<'a> {
    inputs: &'a [InputColumn],
    pub(crate) stage: std::cell::Cell<usize>,
    pub(crate) remaining: std::cell::Cell<usize>,
    pub(crate) redact_inputs: bool,
    inlined_inputs: std::cell::RefCell<BTreeSet<String>>,
}

impl LiteralComparisonPolicy<'_> {
    pub(crate) fn record_literal(&self, name: &str) {
        self.inlined_inputs.borrow_mut().insert(name.to_owned());
    }

    pub(crate) fn record_input(&self, column: type_bridge_contract::query_plan::InputColumnId) {
        self.inlined_inputs.borrow_mut().insert(
            self.inputs[usize::from(column.get())]
                .public_name()
                .as_str()
                .to_owned(),
        );
    }
}

/// TypeDB requires literal regexes. Each input value is guarded by its
/// given-column value, preserving correlated multi-row invocations.
pub(crate) fn string_comparison(
    inputs: &[InputColumn],
    bindings: &[AssertionBinding],
    comparator: type_bridge_contract::migration_assertion::ValueComparator,
    left: &QueryOperand,
    right: &QueryOperand,
    rows: &[type_bridge_contract::query_plan::InputRow],
    literal_policy: Option<&LiteralComparisonPolicy<'_>>,
) -> Result<tql::Pattern, Diagnostic> {
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::value::CanonicalValue;
    use type_bridge_core_lib::ast::{TypedComparisonOperator, TypedLiteral};
    let operator = match comparator {
        ValueComparator::StartsWith => TypedComparisonOperator::StartsWith,
        ValueComparator::EndsWith => TypedComparisonOperator::EndsWith,
        ValueComparator::Like => TypedComparisonOperator::Regex,
        _ => unreachable!("only literal regex comparators use the adapter"),
    };
    let bad = || {
        Diagnostic::new(
            ErrorCode::QUERY_PLAN_COMPARE_REGEX_LITERAL,
            "like requires a literal or bound string input",
        )
    };
    let fallback = std::cell::Cell::new(
        type_bridge_contract::limits::QueryLimits::default()
            .codec
            .max_bytes,
    );
    let remaining = literal_policy.map_or(&fallback, |policy| &policy.remaining);
    let charge = |pattern: tql::Pattern| {
        let bytes = ast(tql::render_pattern(&pattern))?.len();
        let Some(next) = remaining.get().checked_sub(bytes) else {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_LOWERED_TYPEQL_BYTE_LIMIT,
                "literal comparison terms exceed the lowered TypeQL byte ceiling",
            ));
        };
        remaining.set(next);
        Ok(pattern)
    };
    let render = |value: &CanonicalValue| {
        let CanonicalValue::String(value) = value else {
            return Err(bad());
        };
        charge(
            type_bridge_core_lib::compiler::render_typed_comparison(
                lower_operand(inputs, bindings, left, None)?,
                operator,
                &TypedLiteral::String(value.as_str().to_owned()),
            )
            .map_err(|_| bad())?,
        )
    };
    match right {
        QueryOperand::Literal { value } => render(value),
        QueryOperand::Input { column } => {
            let mut branches = Vec::new();
            let mut seen = BTreeSet::new();
            for row in rows {
                let value = row
                    .values()
                    .get(usize::from(column.get()))
                    .and_then(Option::as_ref)
                    .ok_or_else(bad)?;
                let CanonicalValue::String(text) = value else {
                    return Err(bad());
                };
                if seen.insert(text.as_str()) {
                    let placeholder;
                    let value = if literal_policy.is_some_and(|policy| policy.redact_inputs) {
                        placeholder = CanonicalValue::String(
                            type_bridge_contract::value::CanonicalString::new(format!(
                                "<input:{}>",
                                literal_policy.map_or(inputs, |policy| policy.inputs)
                                    [usize::from(column.get())]
                                .public_name()
                                .as_str()
                            ))?,
                        );
                        &placeholder
                    } else {
                        value
                    };
                    branches.push(vec![
                        charge(ast(tql::compare(
                            lower_operand(inputs, bindings, right, None)?,
                            "==",
                            lower_operand(
                                inputs,
                                bindings,
                                &QueryOperand::Literal {
                                    value: value.clone(),
                                },
                                None,
                            )?,
                        ))?)?,
                        render(value)?,
                    ]);
                }
            }
            if branches.is_empty() {
                return Err(bad());
            }
            if let Some(policy) = literal_policy {
                policy.record_input(*column);
            }
            // The guard only correlates a rendered pattern with its given row;
            // one distinct value holds for every row, so the pattern stands alone.
            if let [branch] = branches.as_mut_slice() {
                return Ok(branch.pop().expect("guard and pattern"));
            }
            Ok(tql::or(branches))
        }
        QueryOperand::Binding { .. } => Err(bad()),
    }
}

pub(crate) fn lower_expr(
    inputs: &[InputColumn],
    bindings: &[AssertionBinding],
    expr: &Expr,
    row: Option<&InputRow>,
) -> Result<tql::Expr, Diagnostic> {
    match expr {
        Expr::Operand(operand) => lower_operand(inputs, bindings, operand, row),
        Expr::Iid { binding } => ast(tql::function(
            "iid",
            vec![ast(tql::var(local_variable(bindings, *binding)?))?],
        )),
        Expr::Arith { op, lhs, rhs } => ast(tql::arithmetic(
            lower_expr(inputs, bindings, lhs, row)?,
            match op {
                ArithOp::Add => "+",
                ArithOp::Sub => "-",
                ArithOp::Mul => "*",
                ArithOp::Div => "/",
                ArithOp::Mod => "%",
                ArithOp::Pow => "^",
            },
            lower_expr(inputs, bindings, rhs, row)?,
        )),
        Expr::Call { func, args } => ast(tql::function(
            match func {
                Builtin::Abs => "abs",
                Builtin::Ceil => "ceil",
                Builtin::Floor => "floor",
                Builtin::Round => "round",
                Builtin::Min => "min",
                Builtin::Max => "max",
                Builtin::Length => "len",
            },
            args.iter()
                .map(|arg| lower_expr(inputs, bindings, arg, row))
                .collect::<Result<_, _>>()?,
        )),
    }
}

/// Every binding a read pattern mentions, in any scope.
pub(crate) fn referenced_bindings(pattern: &QueryPattern, bindings: &mut BTreeSet<BindingId>) {
    let operand = |operand: &QueryOperand, bindings: &mut BTreeSet<BindingId>| {
        if let QueryOperand::Binding { binding } = operand {
            bindings.insert(*binding);
        }
    };
    match pattern {
        QueryPattern::Let { binding, expr } => {
            bindings.insert(*binding);
            expr_bindings(expr, bindings);
        }
        QueryPattern::Iid { binding, iid } => {
            bindings.insert(*binding);
            operand(iid, bindings);
        }
        QueryPattern::Value { left, right, .. } => {
            operand(left, bindings);
            operand(right, bindings);
        }
        QueryPattern::FunctionCall {
            arguments,
            assigned,
            ..
        } => {
            bindings.insert(*assigned);
            for argument in arguments {
                operand(argument, bindings);
            }
        }
        QueryPattern::Or { branches } => {
            for pattern in branches.iter().flatten() {
                referenced_bindings(pattern, bindings);
            }
        }
        QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
            for pattern in patterns {
                referenced_bindings(pattern, bindings);
            }
        }
        _ => produced_bindings(pattern, bindings),
    }
}

pub(crate) fn expr_bindings(expr: &Expr, bindings: &mut BTreeSet<BindingId>) {
    expr.visit_bindings(&mut |binding| {
        bindings.insert(binding);
    });
}

/// Positions of `try { has ... }` blocks in match stage `stage` that nothing
/// reads: the next stages are `select; distinct;`, the select keeps none of
/// the block's own bindings and no other pattern of the stage mentions them.
/// An optional block never removes a row and `distinct` erases the rows it
/// adds, so omitting it leaves the answer unchanged. A later rematch that
/// selects the witness keeps its own copy.
fn dead_optional_attributes(pipeline: &[Stage], stage: usize) -> BTreeSet<usize> {
    let mut dead = BTreeSet::new();
    let (
        Some(Stage::Match { patterns }),
        Some(Stage::Select { bindings: selected }),
        Some(Stage::Distinct),
    ) = (
        pipeline.get(stage),
        pipeline.get(stage + 1),
        pipeline.get(stage + 2),
    )
    else {
        return dead;
    };
    let mentions = |pattern: &Pattern| {
        let mut bindings = BTreeSet::new();
        match pattern {
            Pattern::Read(pattern) => referenced_bindings(pattern, &mut bindings),
            Pattern::Let { binding, expr } => {
                bindings.insert(*binding);
                expr_bindings(expr, &mut bindings);
            }
            Pattern::Iid { binding, .. } => {
                bindings.insert(*binding);
            }
        }
        bindings
    };
    for (position, pattern) in patterns.iter().enumerate() {
        let Pattern::Read(QueryPattern::Try { patterns: optional }) = pattern else {
            continue;
        };
        if !optional.iter().all(|pattern| {
            matches!(
                pattern,
                QueryPattern::Has { .. }
                    | QueryPattern::HasType { .. }
                    | QueryPattern::Isa { .. }
                    | QueryPattern::Links { .. }
            )
        }) {
            continue;
        }
        let mut local = mentions(pattern);
        for (other, pattern) in patterns.iter().enumerate() {
            if other != position {
                for binding in mentions(pattern) {
                    local.remove(&binding);
                }
            }
        }
        if !local.is_empty() && local.iter().all(|binding| !selected.contains(binding)) {
            dead.insert(position);
        }
    }
    dead
}

/// `let $alias = $input;` forwards that no later stage reads.
///
/// A model selection forwards its given columns across `select` so a
/// rematch can read them. A rematch reads a column through comparisons,
/// IIDs, calls and lets, but not through a regex pattern whose column has
/// one distinct value: that pattern is rendered as text with no guard. An
/// unread forward is dropped with its select column. With at most one given
/// row the forwarded value is constant across rows, so dropping the column
/// cannot change `distinct`. Writes after the selection keep every forward.
fn dead_input_forwards(plan: &QueryPlan) -> BTreeSet<BindingId> {
    use type_bridge_contract::migration_assertion::ValueComparator;
    let mut dead = BTreeSet::new();
    let rows = plan.given_rows().unwrap_or(&[]);
    if rows.len() > 1 || plan.writes() {
        return dead;
    }
    let pipeline = plan.pipeline();
    let Some(Stage::Match { patterns: first }) = pipeline.first() else {
        return dead;
    };
    let forwards = first
        .iter()
        .filter_map(|pattern| match pattern {
            Pattern::Let {
                binding,
                expr: Expr::Operand(QueryOperand::Input { column }),
            } => Some((*binding, *column)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if forwards.is_empty() {
        return dead;
    }
    fn read_inputs(pattern: &QueryPattern, inputs: &mut BTreeSet<u16>) {
        let mut operand = |operand: &QueryOperand| {
            if let QueryOperand::Input { column } = operand {
                inputs.insert(column.get());
            }
        };
        match pattern {
            QueryPattern::Value {
                comparator:
                    ValueComparator::StartsWith | ValueComparator::EndsWith | ValueComparator::Like,
                left,
                right,
            } => {
                operand(left);
                // A single-row pattern column is rendered as literal text.
                if !matches!(right, QueryOperand::Input { .. }) {
                    operand(right);
                }
            }
            QueryPattern::Value { left, right, .. } => {
                operand(left);
                operand(right);
            }
            QueryPattern::Iid { iid, .. } => operand(iid),
            QueryPattern::Let { expr, .. } => expr_inputs(expr, inputs),
            QueryPattern::FunctionCall { arguments, .. } => arguments.iter().for_each(operand),
            QueryPattern::Or { branches } => {
                for pattern in branches.iter().flatten() {
                    read_inputs(pattern, inputs);
                }
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                for pattern in patterns {
                    read_inputs(pattern, inputs);
                }
            }
            _ => {}
        }
    }
    fn expr_inputs(expr: &Expr, inputs: &mut BTreeSet<u16>) {
        expr.any_operand(&mut |operand| {
            if let QueryOperand::Input { column } = operand {
                inputs.insert(column.get());
            }
            false
        });
    }
    let mut read = BTreeSet::new();
    let mut mentioned = BTreeSet::new();
    for (index, stage) in pipeline.iter().enumerate() {
        match stage {
            Stage::Match { patterns } => {
                for pattern in patterns {
                    match pattern {
                        Pattern::Read(pattern) => {
                            if index > 0 {
                                read_inputs(pattern, &mut read);
                            }
                            referenced_bindings(pattern, &mut mentioned);
                        }
                        Pattern::Let { expr, .. } => {
                            if index > 0 {
                                expr_inputs(expr, &mut read);
                            }
                            expr_bindings(expr, &mut mentioned);
                        }
                        Pattern::Iid { binding, .. } => {
                            mentioned.insert(*binding);
                        }
                    }
                }
            }
            Stage::Select { .. } | Stage::Distinct | Stage::Limit { .. } | Stage::Offset { .. } => {
            }
            Stage::Sort { terms } => mentioned.extend(terms.iter().map(|term| term.binding())),
            // Reductions, fetches and anything else keep every forward.
            _ => return dead,
        }
    }
    if let QueryOutput::Rows { columns } = plan.output() {
        mentioned.extend(columns);
    }
    dead.extend(
        forwards
            .into_iter()
            .filter(|(binding, column)| {
                !mentioned.contains(binding) && !read.contains(&column.get())
            })
            .map(|(binding, _)| binding),
    );
    // Never empty a projection.
    if pipeline.iter().any(|stage| {
        matches!(stage, Stage::Select { bindings } if bindings.iter().all(|binding| dead.contains(binding)))
    }) {
        dead.clear();
    }
    dead
}

fn produced_bindings(pattern: &QueryPattern, bindings: &mut BTreeSet<BindingId>) {
    match pattern {
        QueryPattern::Isa { binding, .. } => {
            bindings.insert(*binding);
        }
        QueryPattern::Has {
            owner, attribute, ..
        }
        | QueryPattern::HasType {
            owner, attribute, ..
        } => {
            bindings.extend([*owner, *attribute]);
        }
        QueryPattern::Links {
            relation, players, ..
        } => {
            bindings.insert(*relation);
            bindings.extend(players.iter().map(|player| player.player()));
        }
        QueryPattern::Reachable { source, target, .. } => {
            bindings.extend([*source, *target]);
        }
        QueryPattern::Let {
            binding: assigned, ..
        }
        | QueryPattern::FunctionCall { assigned, .. } => {
            bindings.insert(*assigned);
        }
        QueryPattern::Or { branches } => {
            let mut branches = branches.iter().map(|branch| {
                let mut produced = BTreeSet::new();
                for pattern in branch {
                    produced_bindings(pattern, &mut produced);
                }
                produced
            });
            if let Some(mut common) = branches.next() {
                for branch in branches {
                    common.retain(|binding| branch.contains(binding));
                }
                bindings.extend(common);
            }
        }
        QueryPattern::Try { patterns } => {
            for pattern in patterns {
                produced_bindings(pattern, bindings);
            }
        }
        QueryPattern::Iid { .. } | QueryPattern::Value { .. } | QueryPattern::Not { .. } => {}
    }
}

struct Scope<'a> {
    plan: &'a QueryPlan,
    bindings: &'a [AssertionBinding],
    visible: BTreeSet<BindingId>,
    inputs: std::borrow::Cow<'a, [InputColumn]>,
    snapshot_iids: std::slice::Iter<'a, SnapshotIidInput<'a>>,
    rows: &'a [type_bridge_contract::query_plan::InputRow],
    literal_policy: &'a LiteralComparisonPolicy<'a>,
    /// The visible bindings established only inside a match `try`.
    optional: BTreeSet<BindingId>,
    optional_form: tql::OptionalForm,
}

impl Scope<'_> {
    /// After a `select`, every later stage reads each input through the
    /// forward the `select` keeps: the plan's own, or one the lowering adds.
    fn retain_input_names(
        &mut self,
        retained: &[BindingId],
        forwards: &[(type_bridge_contract::query_plan::InputColumnId, String)],
    ) -> Result<(), Diagnostic> {
        if self.plan.inputs().is_empty() {
            return Ok(());
        }
        let Some(Stage::Match { patterns }) = self.plan.pipeline().first() else {
            return Ok(());
        };
        let mut inputs = Vec::with_capacity(self.plan.inputs().len());
        let mut changed = false;
        for input in self.plan.inputs() {
            let alias = patterns
                .iter()
                .find_map(|pattern| match pattern {
                    Pattern::Let {
                        binding,
                        expr: Expr::Operand(QueryOperand::Input { column }),
                    } if *column == input.id() && retained.contains(binding) => {
                        Some(self.name(*binding))
                    }
                    _ => None,
                })
                .transpose()?
                .or_else(|| {
                    forwards
                        .iter()
                        .find(|(column, _)| *column == input.id())
                        .map(|(_, alias)| alias.as_str())
                });
            if let Some(alias) = alias {
                inputs.push(InputColumn::new(
                    input.id(),
                    type_bridge_contract::migration_assertion::QueryVariable::new(alias)?,
                    input.value_type(),
                    input.optional(),
                ));
                changed = true;
            } else {
                inputs.push(input.clone());
            }
        }
        if changed {
            self.inputs = std::borrow::Cow::Owned(inputs);
        }
        Ok(())
    }

    fn name(&self, binding: BindingId) -> Result<&str, Diagnostic> {
        local_variable(self.bindings, binding)
    }

    /// Inserted and put things are bound in every row that reaches them.
    fn establish(&mut self, things: &[InsertThing]) {
        for thing in things {
            self.visible.insert(thing.binding);
            self.optional.remove(&thing.binding);
        }
    }

    /// The variables a write block guards: of the bindings and the operand
    /// an item reads, those that may be absent in a row, i.e. the bindings
    /// optional at this stage and the optional inputs.
    fn guarded(
        &self,
        bindings: &[BindingId],
        operand: Option<&QueryOperand>,
    ) -> Result<Vec<&str>, Diagnostic> {
        let mut guarded = Vec::new();
        for binding in bindings {
            if self.optional.contains(binding) {
                guarded.push(self.name(*binding)?);
            }
        }
        match operand {
            Some(QueryOperand::Binding { binding }) if self.optional.contains(binding) => {
                guarded.push(self.name(*binding)?);
            }
            Some(QueryOperand::Input { column }) => {
                if let Some(input) = self
                    .inputs
                    .get(usize::from(column.get()))
                    .filter(|input| input.optional())
                {
                    guarded.push(input.public_name().as_str());
                }
            }
            _ => {}
        }
        Ok(guarded)
    }

    /// A match stage of this scope: on TypeDB 3.15 and newer each block
    /// reading a variable that may be absent (an optional binding or
    /// input) guards it with `isset`.
    fn match_stage(&self, patterns: Vec<tql::Pattern>) -> Result<tql::Stage, Diagnostic> {
        let mut optional = self.names(&self.optional.iter().copied().collect::<Vec<_>>())?;
        optional.extend(
            self.inputs
                .iter()
                .filter(|input| input.optional())
                .map(|input| input.public_name().as_str()),
        );
        Ok(tql::match_reading(self.optional_form, &optional, patterns))
    }

    fn names(&self, bindings: &[BindingId]) -> Result<Vec<&str>, Diagnostic> {
        bindings.iter().map(|binding| self.name(*binding)).collect()
    }

    fn operand(&self, operand: &QueryOperand) -> Result<tql::Expr, Diagnostic> {
        lower_operand(&self.inputs, self.bindings, operand, None)
    }

    /// Read patterns keep their relative order and lower in one scope, so
    /// generated witness names stay unique. IID constraints follow, then
    /// `let` assignments in source order; the validator resolves them after
    /// every read pattern.
    fn patterns(
        &mut self,
        stage: usize,
        patterns: &[Pattern],
        omitted: &BTreeSet<usize>,
    ) -> Result<Vec<tql::Pattern>, Diagnostic> {
        self.literal_policy.stage.set(stage);
        let reads: Vec<QueryPattern> = patterns
            .iter()
            .enumerate()
            .filter(|(position, _)| !omitted.contains(position))
            .filter_map(|(_, pattern)| match pattern {
                Pattern::Read(pattern) => Some(pattern.clone()),
                Pattern::Let { .. } | Pattern::Iid { .. } => None,
            })
            .collect();
        let mut output = lower_scoped_patterns_with_values(
            &self.inputs,
            self.bindings,
            &reads,
            None,
            Some(self.plan),
            Some(self.rows),
            Some(self.literal_policy),
        )?;
        for (position, pattern) in patterns.iter().enumerate() {
            if let Pattern::Iid { binding, iid } = pattern {
                if let Some(name) = self.plan.root_iid_parameter(stage, position) {
                    self.literal_policy
                        .inlined_inputs
                        .borrow_mut()
                        .insert(name.to_owned());
                    let variable = self.name(*binding)?;
                    output.push(if self.literal_policy.redact_inputs {
                        ast(tql::thing(variable, vec![ast(tql::iid_placeholder(name))?]))?
                    } else {
                        crate::iid_hydration::literal_anchor(variable, iid)?
                    });
                } else if let Some(input) = self.snapshot_iids.next() {
                    output.push(ast(tql::let_value(
                        &[&input.actual],
                        ast(tql::function(
                            "iid",
                            vec![ast(tql::var(self.name(*binding)?))?],
                        ))?,
                        false,
                    ))?);
                    output.push(ast(tql::compare(
                        ast(tql::var(&input.actual))?,
                        "==",
                        ast(tql::var(&input.input))?,
                    ))?);
                } else {
                    output.push(crate::iid_hydration::literal_anchor(
                        self.name(*binding)?,
                        iid,
                    )?);
                }
            }
        }
        for (position, pattern) in patterns.iter().enumerate() {
            if omitted.contains(&position) {
                continue;
            }
            if let Pattern::Let { binding, expr } = pattern {
                let value = if let Some(name) = self.plan.assignment_parameter(stage, position) {
                    self.literal_policy.record_literal(name);
                    if self.literal_policy.redact_inputs {
                        ast(tql::literal_placeholder(name))?
                    } else {
                        lower_expr(&self.inputs, self.bindings, expr, None)?
                    }
                } else {
                    lower_expr(&self.inputs, self.bindings, expr, None)?
                };
                output.push(ast(tql::let_value(&[self.name(*binding)?], value, false))?);
            }
        }
        Ok(output)
    }

    /// `has A == $v` for every bound variable and `has A <literal>` for
    /// plan constants. TypeDB 3.13 reads `has A $v` in a write stage as a
    /// new `$v isa A` and rejects it (WCP1) when `$v` is already bound.
    fn has(
        &self,
        position: (usize, usize, usize),
        attribute: &AttributeId,
        operand: &QueryOperand,
    ) -> Result<tql::Constraint, Diagnostic> {
        let label = attribute.label().as_str();
        if let Some(name) = self
            .plan
            .write_field_parameter(position.0, position.1, position.2)
        {
            self.literal_policy
                .inlined_inputs
                .borrow_mut()
                .insert(name.to_owned());
            if self.literal_policy.redact_inputs {
                return ast(tql::has(label, ast(tql::literal_placeholder(name))?));
            }
        }
        let value = self.operand(operand)?;
        if !matches!(operand, QueryOperand::Literal { .. }) {
            ast(tql::has_comparison(label, "==", value))
        } else {
            ast(tql::has(label, value))
        }
    }

    fn things(
        &self,
        stage: usize,
        things: &[InsertThing],
        exact: bool,
    ) -> Result<Vec<tql::WriteItem>, Diagnostic> {
        things
            .iter()
            .enumerate()
            .map(|(thing_index, thing)| {
                let mut constraints = vec![ast(tql::isa(thing.type_id.label().as_str(), exact))?];
                if !thing.players.is_empty() {
                    constraints.push(ast(tql::links(
                        thing
                            .players
                            .iter()
                            .map(|(role, player)| Ok((role.label().as_str(), self.name(*player)?)))
                            .collect::<Result<Vec<_>, Diagnostic>>()?,
                    ))?);
                }
                for (field_index, (field, operand)) in thing.fields.iter().enumerate() {
                    constraints.push(self.has(
                        (stage, thing_index, field_index),
                        field.attribute(),
                        operand,
                    )?);
                }
                ast(tql::write(ast(tql::thing(
                    self.name(thing.binding)?,
                    constraints,
                ))?))
            })
            .collect()
    }

    /// A write item; an optional one runs in a write block that guards
    /// the optional variables it reads.
    fn write_item(
        &self,
        optional: bool,
        pattern: tql::Pattern,
        guarded: &[&str],
    ) -> Result<tql::WriteItem, Diagnostic> {
        if optional {
            ast(tql::write_optional(self.optional_form, guarded, pattern))
        } else {
            ast(tql::write(pattern))
        }
    }

    fn attach(
        &self,
        stage: usize,
        field_index: usize,
        item: &AttachItem,
    ) -> Result<tql::WriteItem, Diagnostic> {
        match item {
            AttachItem::Has {
                owner,
                field,
                operand,
                optional,
            } => self.write_item(
                *optional,
                ast(tql::thing(
                    self.name(*owner)?,
                    vec![self.has((stage, 0, field_index), field.attribute(), operand)?],
                ))?,
                &self.guarded(&[*owner], Some(operand))?,
            ),
            AttachItem::Links {
                relation,
                role,
                player,
                optional,
            } => self.write_item(
                *optional,
                ast(tql::thing(
                    self.name(*relation)?,
                    vec![ast(tql::links(vec![(
                        role.label().as_str(),
                        self.name(*player)?,
                    )]))?],
                ))?,
                &self.guarded(&[*relation, *player], None)?,
            ),
            _ => Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STAGE_UNSUPPORTED,
                "this executor cannot lower the attach item",
            )),
        }
    }

    fn set(
        &self,
        stage: usize,
        field_index: usize,
        set: &Set,
    ) -> Result<tql::WriteItem, Diagnostic> {
        match set {
            Set::Field {
                optional,
                owner,
                field,
                operand,
            } => self.write_item(
                *optional,
                ast(tql::thing(
                    self.name(*owner)?,
                    vec![self.has((stage, 0, field_index), field.attribute(), operand)?],
                ))?,
                &self.guarded(&[*owner], Some(operand))?,
            ),
            Set::Link {
                relation,
                role,
                player,
            } => ast(tql::write(ast(tql::thing(
                self.name(*relation)?,
                vec![ast(tql::links(vec![(
                    role.label().as_str(),
                    self.name(*player)?,
                )]))?],
            ))?)),
        }
    }

    fn window(&self, stage: &Stage) -> Result<tql::Stage, Diagnostic> {
        match stage {
            Stage::Sort { terms } => {
                let fields = terms
                    .iter()
                    .map(|term| {
                        Ok((
                            self.name(term.binding())?,
                            matches!(term.direction(), OrderDirection::Descending),
                        ))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                ast(tql::sort(&fields))
            }
            Stage::Offset { rows } => Ok(tql::offset(*rows)),
            Stage::Limit { rows } => Ok(tql::limit(*rows)),
            _ => unreachable!("validated snapshot answer window"),
        }
    }

    /// A thing document binds the exact type and each listed role's player
    /// (optional roles inside `try`) in one match, then fetches the fixed
    /// keys. Generated names are uppercase, so they cannot collide with
    /// validated lowercase plan variables.
    fn fetch(
        &self,
        document: &ThingDocument,
        stages: &mut Vec<tql::Stage>,
    ) -> Result<(), Diagnostic> {
        const TYPE: &str = "PlanFetchType";
        let thing = self.name(document.thing)?;
        let mut patterns = vec![ast(tql::thing(
            thing,
            vec![ast(tql::isa(&format!("${TYPE}"), true))?],
        ))?];
        let mut keys = vec![
            "_iid".to_owned(),
            "_type".to_owned(),
            "attributes".to_owned(),
        ];
        let form = self.optional_form;
        let mut values = vec![
            tql::fetch_expr(ast(tql::function("iid", vec![ast(tql::var(thing))?]))?),
            tql::fetch_expr(ast(tql::function("label", vec![ast(tql::var(TYPE))?]))?),
            ast(tql::fetch_attributes(thing))?,
        ];
        for (index, scalar) in document.scalars.iter().enumerate() {
            keys.push(scalar.key.as_str().to_owned());
            let name = self.name(scalar.binding)?;
            let optional = self.optional.contains(&scalar.binding);
            values.push(
                if self
                    .plan
                    .binding_types(scalar.binding)
                    .is_some_and(|domains| {
                        !domains.is_empty()
                            && domains.iter().all(|domain| {
                                matches!(domain.kind(), TypeKind::Entity | TypeKind::Relation)
                            })
                    })
                {
                    let (computed, value) = ast(tql::fetch_function(
                        form,
                        "iid",
                        name,
                        optional,
                        &format!("PlanFetchScalar{index}"),
                    ))?;
                    // The match guards the earlier stage's binding with `isset`.
                    patterns.extend(computed.map(|computed| tql::optional(vec![computed])));
                    value
                } else {
                    // The contract admits only a present value here.
                    tql::fetch_expr(ast(tql::var(name))?)
                },
            );
        }
        for (index, listed) in document.roles.iter().enumerate() {
            let player = format!("PlanFetchRole{index}");
            let player_type = format!("PlanFetchRole{index}Type");
            let mut bound = vec![
                ast(tql::thing(
                    thing,
                    vec![ast(tql::links(vec![(
                        listed.role.label().as_str(),
                        player.as_str(),
                    )]))?],
                ))?,
                ast(tql::thing(
                    &player,
                    vec![ast(tql::isa(&format!("${player_type}"), true))?],
                ))?,
            ];
            if let Some(owner) = self
                .plan
                .fetch_document_shape()
                .and_then(|shape| shape.restricted_role_owner(index))
            {
                bound.insert(
                    0,
                    ast(tql::thing(thing, vec![ast(tql::isa(owner, false))?]))?,
                );
            }
            if listed.collect {
                if listed.required {
                    patterns.push(tql::not(vec![tql::not(bound.clone())]));
                }
                keys.push(format!("_role_{index}_players"));
                values.push(tql::fetch_subquery(vec![
                    tql::match_stage(bound),
                    ast(tql::fetch(vec![
                        (
                            "_iid",
                            tql::fetch_expr(ast(tql::function(
                                "iid",
                                vec![ast(tql::var(&player))?],
                            ))?),
                        ),
                        (
                            "_type",
                            tql::fetch_expr(ast(tql::function(
                                "label",
                                vec![ast(tql::var(&player_type))?],
                            ))?),
                        ),
                        ("attributes", ast(tql::fetch_attributes(&player))?),
                    ]))?,
                ]));
                continue;
            }
            let optional = !listed.required;
            let (iid, iid_value) = ast(tql::fetch_function(
                form,
                "iid",
                &player,
                optional,
                &format!("{player}Iid"),
            ))?;
            let (label, label_value) = ast(tql::fetch_function(
                form,
                "label",
                &player_type,
                optional,
                &format!("{player}Label"),
            ))?;
            // The calls over an optional player are made in its `try`.
            bound.extend(iid.into_iter().chain(label));
            if listed.required {
                patterns.extend(bound);
            } else {
                patterns.push(tql::optional(bound));
            }
            keys.extend([
                format!("_role_{index}_iid"),
                format!("_role_{index}_type"),
                format!("_role_{index}_attributes"),
            ]);
            values.extend([
                iid_value,
                label_value,
                ast(tql::fetch_read_attributes(form, &player, optional))?,
            ]);
        }
        stages.push(self.match_stage(patterns)?);
        stages.push(ast(tql::fetch(
            keys.iter().map(String::as_str).zip(values).collect(),
        ))?);
        Ok(())
    }

    fn delete(
        &mut self,
        stage: usize,
        items: &[DeleteItem],
        stages: &mut Vec<tql::Stage>,
    ) -> Result<(), Diagnostic> {
        let mut deletables = Vec::new();
        // A clear binds the old values in a `try` of one match and deletes
        // them in one delete. A field with several values answers one row
        // per old value, and several such fields their product: TypeDB's
        // rows for this TypeQL, kept as they are.
        let mut cleared = Vec::new();
        let mut clears = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let before = cleared.len();
            let deletion = match item {
                DeleteItem::Thing { binding } => ast(tql::delete_thing(self.name(*binding)?))?,
                DeleteItem::Links {
                    optional,
                    relation,
                    role,
                    player,
                } => {
                    let deletion = ast(tql::delete_links(
                        self.name(*relation)?,
                        vec![(role.label().as_str(), self.name(*player)?)],
                    ))?;
                    if *optional {
                        let guarded = self.guarded(&[*relation, *player], None)?;
                        ast(tql::delete_optional(self.optional_form, &guarded, deletion))?
                    } else {
                        deletion
                    }
                }
                DeleteItem::HasValue {
                    optional,
                    owner,
                    value,
                    ..
                } => {
                    let deletion = ast(tql::delete_has(self.name(*owner)?, self.name(*value)?))?;
                    if *optional {
                        let guarded = self.guarded(&[*owner, *value], None)?;
                        ast(tql::delete_optional(self.optional_form, &guarded, deletion))?
                    } else {
                        deletion
                    }
                }
                // Always a write block: the cleared values are bound optionally.
                DeleteItem::Has {
                    owner: owner_binding,
                    field,
                    ..
                } => {
                    // Uppercase cannot collide with validated lowercase plan variables.
                    let value = format!("PlanHas{stage}x{index}");
                    let owner = self.name(*owner_binding)?;
                    let label = field.attribute().label().as_str();
                    cleared.push(tql::optional(vec![
                        ast(tql::thing(
                            owner,
                            vec![ast(tql::has(label, ast(tql::var(&value))?))?],
                        ))?,
                        ast(tql::thing(&value, vec![ast(tql::isa(label, true))?]))?,
                    ]));
                    let mut guarded = self.guarded(&[*owner_binding], None)?;
                    guarded.push(&value);
                    ast(tql::delete_optional(
                        self.optional_form,
                        &guarded,
                        ast(tql::delete_has(owner, &value))?,
                    ))?
                }
                DeleteItem::Players {
                    relation: relation_binding,
                    role,
                } => {
                    // Like an ownership deletion: bind every player of the
                    // role optionally, then delete those links.
                    let player = format!("PlanPlayers{stage}x{index}");
                    let relation = self.name(*relation_binding)?;
                    let role = role.label().as_str();
                    cleared.push(tql::optional(vec![ast(tql::thing(
                        relation,
                        vec![ast(tql::links(vec![(role, player.as_str())]))?],
                    ))?]));
                    let mut guarded = self.guarded(&[*relation_binding], None)?;
                    guarded.push(&player);
                    ast(tql::delete_optional(
                        self.optional_form,
                        &guarded,
                        ast(tql::delete_links(relation, vec![(role, player.as_str())]))?,
                    ))?
                }
                _ => {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_STAGE_UNSUPPORTED,
                        "this executor cannot lower the deletion",
                    ));
                }
            };
            if cleared.len() == before {
                deletables.push(deletion);
            } else {
                clears.push(deletion);
            }
        }
        if !clears.is_empty() {
            stages.push(self.match_stage(cleared)?);
            stages.push(tql::delete(clears));
        }
        if !deletables.is_empty() {
            stages.push(tql::delete(deletables));
        }
        for item in items {
            if let DeleteItem::Thing { binding } = item {
                self.visible.remove(binding);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/support/plan_race.rs"]
pub(crate) mod race;

#[cfg(test)]
#[path = "query_plan_write_blocks.rs"]
mod write_blocks;

#[cfg(test)]
#[path = "query_plan_optional_reads.rs"]
mod optional_reads;

#[cfg(test)]
mod tests {
    #[test]
    fn scalar_tuples_share_direct_and_proxy_decoding_and_reject_non_scalars() {
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::value::CanonicalValue;
        let mut builder = PlanBuilder::new();
        let item = builder.exact(
            type_bridge_contract::id::TypeId::new(
                type_bridge_contract::id::TypeKind::Entity,
                "item",
            )
            .unwrap(),
        );
        let stock = builder.field(
            item,
            type_bridge_contract::id::AttributeId::new("stock").unwrap(),
        );
        builder.returning(vec![stock]);
        let plan = builder
            .build(
                &race::schema(),
                race::purchase_template().managed_semantics().clone(),
            )
            .unwrap();
        let name = local_variable(plan.bindings(), stock).unwrap();
        let row = serde_json::Value::Object(
            [(
                name.to_owned(),
                serde_json::json!({"category":"value","value_type":"integer","value":7}),
            )]
            .into_iter()
            .collect(),
        );
        let direct = PlanAnswer::Rows(vec![row]);
        let proxy = PlanAnswer::from_staged(&direct.to_staged(&plan).unwrap(), &plan).unwrap();
        let expected = vec![vec![CanonicalValue::Long(7)]];
        assert_eq!(direct.scalar_rows(&plan).unwrap(), expected);
        assert_eq!(proxy.scalar_rows(&plan).unwrap(), expected);
        let wrong = serde_json::Value::Object([(name.to_owned(), serde_json::json!({"category":"value","value_type":"string","value":"wrong domain"}))].into_iter().collect());
        assert!(resolve_plan(&plan, QueryResult::Rows(vec![wrong])).is_err());
        for value in [
            serde_json::Value::Null,
            serde_json::json!({"kind":"thing","iid":"0x01","type_id":{"kind":"entity","label":"item"}}),
        ] {
            let row = serde_json::Value::Object([(name.to_owned(), value)].into_iter().collect());
            assert!(PlanAnswer::Rows(vec![row]).scalar_rows(&plan).is_err());
        }
        assert!(
            PlanAnswer::Rows(vec![serde_json::json!({})])
                .scalar_rows(&plan)
                .is_err()
        );
    }

    use super::*;

    #[test]
    fn bulk_answers_correlate_values_and_restore_interleaved_input_order() {
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::schema::OwnsFactId;
        use type_bridge_contract::split::SplitLimits;
        use type_bridge_contract::value::{CanonicalString, CanonicalValue};
        let item = TypeId::new(TypeKind::Entity, "item").unwrap();
        let field = |name| OwnsFactId::new(item.clone(), AttributeId::new(name).unwrap()).unwrap();
        let row = |id: &str, stock| {
            let mut values = vec![(
                field("item-id"),
                CanonicalValue::String(CanonicalString::new(id).unwrap()),
            )];
            if let Some(stock) = stock {
                values.push((field("stock"), CanonicalValue::Long(stock)));
            }
            values
        };
        let mut builder = PlanBuilder::new();
        let thing = builder.insert(item.clone());
        builder
            .bind_model_rows(
                thing,
                vec![
                    row("I1", Some(1)),
                    row("I2", None),
                    row("I3", Some(3)),
                    row("I4", Some(4)),
                ],
            )
            .fetch_held(thing, vec![]);
        let built = builder
            .build_plans(
                &race::schema(),
                race::purchase_template().managed_semantics().clone(),
                false,
                SplitLimits::new(2, usize::MAX),
            )
            .unwrap();
        let document = |id: &str, stock: Option<i64>| {
            let mut attributes = serde_json::json!({"item-id":id});
            if let Some(stock) = stock {
                attributes["stock"] = serde_json::json!(stock);
            }
            serde_json::json!({"_iid":format!("0x{:02x}",id.as_bytes().last().unwrap()),"_type":"item","attributes":attributes})
        };
        let answers = vec![
            Arc::new(PlanAnswer::Documents(vec![
                document("I3", Some(3)),
                document("I1", Some(1)),
            ])),
            Arc::new(PlanAnswer::Documents(vec![document("I4", Some(4))])),
            Arc::new(PlanAnswer::Documents(vec![document("I2", None::<i64>)])),
        ];
        let validated = built
            .plans()
            .iter()
            .zip(&answers)
            .map(|(plan, answer)| {
                let PlanAnswer::Documents(documents) = answer.as_ref() else {
                    panic!("documents")
                };
                resolve_plan_with_wire(plan, QueryResult::Documents(documents.clone()))
            })
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let correlations = validated
            .iter()
            .map(|answer| answer.correlation.as_deref())
            .collect::<Vec<_>>();
        let merged = merge_plan_answers(&built, &answers, &correlations).unwrap();
        let PlanAnswer::Documents(documents) = merged.as_ref() else {
            panic!("expected documents");
        };
        assert_eq!(
            documents
                .iter()
                .map(|document| document["attributes"]["item-id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["I1", "I2", "I3", "I4"]
        );
        let mut wrong = answers.clone();
        wrong[0] = Arc::new(PlanAnswer::Documents(vec![
            document("wrong", Some(3)),
            document("I1", Some(1)),
        ]));
        let PlanAnswer::Documents(documents) = wrong[0].as_ref() else {
            panic!("documents")
        };
        assert_eq!(
            resolve_plan_with_wire(&built.plans()[0], QueryResult::Documents(documents.clone()))
                .err()
                .unwrap()
                .code()
                .as_str(),
            "query_remote_document_value"
        );
    }

    fn typeql(plan: &QueryPlan) -> (String, Option<GivenRowsSpec>) {
        let lowered = lower(plan).unwrap();
        (tql::render(&lowered.query).unwrap(), lowered.given)
    }

    /// The statement with its write block spelled for TypeDB 3.14.
    fn typeql_314(plan: &QueryPlan) -> String {
        tql::render(
            &lower_inner(plan, false, false, tql::OptionalForm::Try)
                .unwrap()
                .query,
        )
        .unwrap()
    }

    fn assert_same_ast(actual: &str, expected: &str) {
        assert!(
            tql::equivalent(actual, expected).unwrap(),
            "lowered:\n{actual}\nexpected:\n{expected}"
        );
    }

    #[test]
    fn explicit_ownership_modes_lower_to_the_named_typeql_forms() {
        use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::{PlanBuilder, TypeMatchMode};
        use type_bridge_contract::schema::{SchemaFact, SubFact, SubFactId, TypeFact};
        let attribute = |label| TypeId::new(TypeKind::Attribute, label).unwrap();
        // `sale-price sub price` gives `price` a subtype, so only the exact
        // ownership still needs its type constraint.
        let subtyped = race::schema_with_facts(
            false,
            vec![
                SchemaFact::Type(TypeFact::new(attribute("sale-price")).unwrap()),
                SchemaFact::Sub(SubFact::new(
                    SubFactId::new(attribute("sale-price"), attribute("price")).unwrap(),
                )),
            ],
        );
        for (schema, mode, constraint) in [
            (race::schema(), TypeMatchMode::Isa, None),
            (race::schema(), TypeMatchMode::IsaExact, None),
            (subtyped.clone(), TypeMatchMode::Isa, None),
            (subtyped, TypeMatchMode::IsaExact, Some("isa!")),
        ] {
            let mut builder = PlanBuilder::new();
            let owner = builder.exact(TypeId::new(TypeKind::Entity, "item").unwrap());
            let value = builder.field_with_mode(owner, AttributeId::new("price").unwrap(), mode);
            builder.returning(vec![value]);
            let plan = builder
                .build(
                    &schema,
                    race::purchase_template().managed_semantics().clone(),
                )
                .unwrap();
            let owner = local_variable(plan.bindings(), owner).unwrap();
            let value = local_variable(plan.bindings(), value).unwrap();
            let constraint = constraint.map_or_else(String::new, |operator| {
                format!(" ${value} {operator} price;")
            });
            assert_same_ast(
                &typeql(&plan).0,
                &format!(
                    "match ${owner} isa! item; ${owner} has price ${value};{constraint} select ${value};"
                ),
            );
        }
    }

    #[test]
    fn links_merge_per_relation_variable_and_carry_its_type() {
        use type_bridge_contract::id::{RoleId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        let role = |name| RoleId::new("purchase", name).unwrap();
        for (repeated, subtypes) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut builder = PlanBuilder::new();
            let purchase_t = TypeId::new(TypeKind::Relation, "purchase").unwrap();
            let purchase = if subtypes {
                builder.subtypes(purchase_t)
            } else {
                builder.exact(purchase_t)
            };
            let buyer = builder.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
            let other = if repeated {
                builder.exact(TypeId::new(TypeKind::Entity, "account").unwrap())
            } else {
                builder.exact(TypeId::new(TypeKind::Entity, "item").unwrap())
            };
            builder.links(purchase, role("buyer"), buyer).links(
                purchase,
                role(if repeated { "buyer" } else { "item" }),
                other,
            );
            builder.returning(vec![purchase]);
            let plan = builder
                .build(
                    &race::schema(),
                    race::purchase_template().managed_semantics().clone(),
                )
                .unwrap();
            let name = |binding| local_variable(plan.bindings(), binding).unwrap();
            let (purchase, buyer, other) = (name(purchase), name(buyer), name(other));
            // `links` reads the relation as its binding does: a subtypes
            // binding still matches a relation of a subtype of purchase.
            let isa = if subtypes { "isa" } else { "isa!" };
            let links = if repeated {
                format!(
                    "${purchase} {isa} purchase, links (buyer: ${buyer}); ${purchase} {isa} purchase, links (buyer: ${other});"
                )
            } else {
                format!("${purchase} {isa} purchase, links (buyer: ${buyer}, item: ${other});")
            };
            // The type in `links` makes the standalone `isa` of purchase redundant.
            let other_type = if repeated { "account" } else { "item" };
            assert_same_ast(
                &typeql(&plan).0,
                &format!(
                    "match ${buyer} isa! account; ${other} isa! {other_type}; {links} select ${purchase};"
                ),
            );
        }
    }

    #[test]
    fn specialized_roles_of_one_relation_stay_split() {
        use type_bridge_contract::id::{RoleId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::schema::{
            PlaysFact, PlaysFactId, RelatesFact, RelatesFactId, SchemaFact, SubFact, SubFactId,
            TypeFact,
        };
        let relation = |label| TypeId::new(TypeKind::Relation, label).unwrap();
        let employee = RoleId::new("employment", "employee").unwrap();
        let contractor = RoleId::new("contract", "contractor").unwrap();
        let account = TypeId::new(TypeKind::Entity, "account").unwrap();
        // `contract sub employment, relates contractor as employee`.
        let schema = race::schema_with_facts(
            false,
            vec![
                SchemaFact::Type(TypeFact::new(relation("employment")).unwrap()),
                SchemaFact::Type(TypeFact::new(relation("contract")).unwrap()),
                SchemaFact::Sub(SubFact::new(
                    SubFactId::new(relation("contract"), relation("employment")).unwrap(),
                )),
                SchemaFact::Relates(
                    RelatesFact::new(
                        RelatesFactId::new(relation("employment"), employee.clone()).unwrap(),
                        None,
                    )
                    .unwrap(),
                ),
                SchemaFact::Relates(
                    RelatesFact::new(
                        RelatesFactId::new(relation("contract"), contractor.clone()).unwrap(),
                        Some(employee.clone()),
                    )
                    .unwrap(),
                ),
                SchemaFact::Plays(PlaysFact::new(
                    PlaysFactId::new(account.clone(), employee.clone()).unwrap(),
                )),
                SchemaFact::Plays(PlaysFact::new(
                    PlaysFactId::new(account.clone(), contractor.clone()).unwrap(),
                )),
            ],
        );
        let mut builder = PlanBuilder::new();
        let contract = builder.exact(relation("contract"));
        let first = builder.exact(account.clone());
        let second = builder.exact(account);
        builder
            .links(contract, employee, first)
            .links(contract, contractor, second);
        builder.returning(vec![contract]);
        let plan = builder
            .build(
                &schema,
                race::purchase_template().managed_semantics().clone(),
            )
            .unwrap();
        let name = |binding| local_variable(plan.bindings(), binding).unwrap();
        let (contract, first, second) = (name(contract), name(first), name(second));
        // Split, one edge may play both roles (first == second); merged, two
        // edges would be required.
        assert_same_ast(
            &typeql(&plan).0,
            &format!(
                "match ${first} isa! account; ${second} isa! account; ${contract} isa! contract, links (contractor: ${second}); ${contract} isa! contract, links (employee: ${first}); select ${contract};"
            ),
        );
    }

    #[test]
    fn window_keeps_optional_blocks_that_something_reads() {
        use type_bridge_contract::id::AttributeId;
        use type_bridge_contract::query_plan::{OrderDirection, OrderTerm};
        let id = |n| BindingId::new(n).unwrap();
        let has = |owner, attribute| QueryPattern::Has {
            owner: id(owner),
            attribute: id(attribute),
            attribute_id: AttributeId::new("price").unwrap(),
        };
        let item = || -> Pattern {
            QueryPattern::Isa {
                binding: id(0),
                include_subtypes: false,
                type_id: type_bridge_contract::id::TypeId::new(
                    type_bridge_contract::id::TypeKind::Entity,
                    "item",
                )
                .unwrap(),
            }
            .into()
        };
        let witness = || -> Pattern {
            QueryPattern::Try {
                patterns: vec![has(0, 1)],
            }
            .into()
        };
        let window = |patterns: Vec<Pattern>, selected: Vec<u16>, tail: Vec<Stage>| {
            let mut pipeline = vec![
                Stage::Match { patterns },
                Stage::Select {
                    bindings: selected.into_iter().map(id).collect(),
                },
            ];
            pipeline.extend(tail);
            dead_optional_attributes(&pipeline, 0)
        };
        let distinct = || vec![Stage::Distinct, Stage::Limit { rows: 1 }];
        // Unread: omitted.
        assert_eq!(
            window(vec![item(), witness()], vec![0], distinct()),
            BTreeSet::from([1])
        );
        // Selected, and sorted after the projection.
        let mut sorted = distinct();
        sorted.insert(
            1,
            Stage::Sort {
                terms: vec![OrderTerm::new(id(1), OrderDirection::Ascending)],
            },
        );
        assert!(window(vec![item(), witness()], vec![0, 1], sorted).is_empty());
        // Read by another pattern of the stage.
        let read = QueryPattern::Value {
            comparator: type_bridge_contract::migration_assertion::ValueComparator::Greater,
            left: QueryOperand::Binding { binding: id(1) },
            right: QueryOperand::Binding { binding: id(2) },
        };
        assert!(
            window(
                vec![item(), witness(), read.into(), has(0, 2).into()],
                vec![0],
                distinct()
            )
            .is_empty()
        );
        // Without `distinct` the rows the block adds would survive the projection.
        assert!(window(vec![item(), witness()], vec![0], vec![]).is_empty());
    }

    #[test]
    fn selective_ownership_delete_uses_the_bound_value_without_a_rematch() {
        use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::schema::OwnsFactId;
        let owner_type = TypeId::new(TypeKind::Entity, "item").unwrap();
        let attribute = AttributeId::new("price").unwrap();
        let mut builder = PlanBuilder::new();
        let owner = builder.exact(owner_type.clone());
        let value = builder.field(owner, attribute.clone());
        builder.delete_field_value(
            owner,
            OwnsFactId::new(owner_type, attribute).unwrap(),
            value,
        );
        let plan = builder
            .build(
                &race::schema(),
                race::purchase_template().managed_semantics().clone(),
            )
            .unwrap();
        let lowered = typeql(&plan).0;
        let owner = local_variable(plan.bindings(), owner).unwrap();
        let value = local_variable(plan.bindings(), value).unwrap();
        assert_same_ast(
            &lowered,
            &format!(
                "match ${owner} isa! item; ${owner} has price ${value}; delete has ${value} of ${owner}; reduce $PlanCount = count;"
            ),
        );
        assert_eq!(plan.statement_counts(), (0, 1));
    }

    #[test]
    fn negated_given_iids_are_derived_and_refused_on_unsupported_providers() {
        use type_bridge_contract::query_plan::CAP_NEGATED_GIVEN_IID;
        let negative = race::scoped_given_iid("0x10", true, false);
        assert!(
            negative
                .required_capabilities()
                .iter()
                .any(|capability| capability.as_str() == CAP_NEGATED_GIVEN_IID)
        );
        for version in [None, Some("3.12.3".parse().unwrap())] {
            assert_eq!(
                check_provider(&negative, version)
                    .unwrap_err()
                    .code()
                    .as_str(),
                "query_plan_negated_given_iid_unsupported"
            );
        }
        for version in ["3.14.0", "3.16.0"] {
            check_provider(&negative, Some(version.parse().unwrap())).unwrap();
        }
        for optional in [false, true] {
            let positive = race::scoped_given_iid("0x10", false, optional);
            assert!(
                !positive
                    .required_capabilities()
                    .iter()
                    .any(|capability| capability.as_str() == CAP_NEGATED_GIVEN_IID)
            );
            check_provider(&positive, Some("3.12.3".parse().unwrap())).unwrap();
        }
    }

    #[test]
    fn scoped_given_iids_use_fresh_lets_only_under_negation() {
        let (negative, _) = typeql(&race::scoped_given_iid("0x10", true, false));
        assert!(
            negative.contains("let $PlanNestedIid0 = iid($buyer);"),
            "{negative}"
        );
        assert!(
            negative.contains("let $PlanNestedIid1 = iid($buyer);"),
            "{negative}"
        );
        assert!(
            negative.contains("$PlanNestedIid0 == $wanted_iid;"),
            "{negative}"
        );
        assert!(!negative.contains("iid($buyer) =="), "{negative}");
        let branch = |index| {
            format!(
                "$buyer isa! account; $purchase isa! purchase, links (buyer: $buyer); let $PlanNestedIid{index} = iid($buyer); $PlanNestedIid{index} == $wanted_iid;"
            )
        };
        let expected = format!(
            "given $wanted_iid: string; match $purchase isa! purchase; not {{ {{ {} }} or {{ {} }}; }}; select $purchase; distinct;",
            branch(0),
            branch(1)
        );
        assert_eq!(
            negative,
            tql::render(&tql::parse(&expected).unwrap()).unwrap()
        );
        for optional in [false, true] {
            let (positive, _) = typeql(&race::scoped_given_iid("0x10", false, optional));
            assert_eq!(
                positive.matches("$buyer iid 0x10;").count(),
                if optional { 1 } else { 2 },
                "{positive}"
            );
            let branch = "$buyer isa! account; $purchase isa! purchase, links (buyer: $buyer); $buyer iid 0x10;";
            let scope = if optional {
                format!("try {{ {branch} }};")
            } else {
                format!("{{ {branch} }} or {{ {branch} }};")
            };
            let expected = format!(
                "given $wanted_iid: string; match $purchase isa! purchase; {scope} select $purchase; distinct;"
            );
            assert_eq!(
                positive,
                tql::render(&tql::parse(&expected).unwrap()).unwrap()
            );
            assert!(!positive.contains("PlanNestedIid"), "{positive}");
        }
    }

    #[test]
    fn regex_literals_are_charged_before_accumulating_lowered_patterns() {
        use type_bridge_contract::migration_assertion::ValueComparator;
        let plan = race::string_read(ValueComparator::Like, &["secret"]);
        let policy = LiteralComparisonPolicy {
            stage: std::cell::Cell::new(0),
            inputs: plan.inputs(),
            inlined_inputs: Default::default(),
            remaining: std::cell::Cell::new(2),
            redact_inputs: false,
        };
        let error = string_comparison(
            plan.inputs(),
            plan.bindings(),
            ValueComparator::Like,
            &QueryOperand::Binding {
                binding: BindingId::new(1).unwrap(),
            },
            &QueryOperand::Input {
                column: type_bridge_contract::query_plan::InputColumnId::new(0),
            },
            plan.given_rows().unwrap(),
            Some(&policy),
        )
        .unwrap_err();
        assert_eq!(
            error.code().as_str(),
            "query_plan_lowered_typeql_byte_limit"
        );
    }

    #[test]
    fn string_comparisons_reuse_compiler_escaping_and_correlate_input_rows() {
        use type_bridge_contract::migration_assertion::ValueComparator;
        for (comparator, expected) in [
            (ValueComparator::Contains, "$name contains $needle;"),
            (ValueComparator::StartsWith, r#"$name like "^x\\.y.*";"#),
            (ValueComparator::EndsWith, r#"$name like ".*x\\.y$";"#),
            (ValueComparator::Like, r#"$name like "x.y";"#),
        ] {
            let (source, given) = typeql(&race::string_read(comparator, &["x.y", "Ada"]));
            assert!(source.contains(expected), "{source}");
            assert_eq!(given.unwrap().rows.len(), 2);
            if comparator != ValueComparator::Contains {
                assert!(source.contains(r#"$needle == "x.y""#), "{source}");
                assert!(source.contains(r#"$needle == "Ada""#), "{source}");
            }
        }
    }

    #[test]
    fn one_distinct_pattern_value_needs_no_row_guard() {
        use type_bridge_contract::migration_assertion::ValueComparator;
        for values in [&["x.y"][..], &["x.y", "x.y"][..]] {
            let (source, given) = typeql(&race::string_read(ValueComparator::StartsWith, values));
            assert!(source.contains(r#"$name like "^x\\.y.*";"#), "{source}");
            assert!(!source.contains("$needle =="), "{source}");
            assert_eq!(given.unwrap().rows.len(), values.len());
        }
    }

    #[test]
    fn deletion_snapshot_lowers_to_two_statements_from_the_same_prefix() {
        let lowered = lower(&race::delete_doctors_returning()).unwrap();
        assert_same_ast(
            &tql::render(&lowered.query).unwrap(),
            "match $doctor isa! doctor; delete $doctor;",
        );
        assert_same_ast(&tql::render(&lowered.snapshot.unwrap()).unwrap(),
            "match $doctor isa! doctor; match $doctor isa! $PlanFetchType;
             fetch { \"_iid\": iid($doctor), \"_type\": label($PlanFetchType), \"attributes\": { $doctor.* } };"
        );
    }

    #[test]
    fn a_delete_answer_window_only_limits_the_capture() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        let mut builder = PlanBuilder::new();
        let doctor = builder.exact(TypeId::new(TypeKind::Entity, "doctor").unwrap());
        builder
            .fetch(doctor, vec![])
            .delete(doctor)
            .offset(1)
            .limit(2);
        let plan = builder
            .build(
                &race::schema(),
                race::purchase_template().managed_semantics().clone(),
            )
            .unwrap();
        let plan = type_bridge_contract::query_plan::decode_query_plan(
            &plan.canonical_bytes().unwrap(),
            &race::schema(),
        )
        .unwrap();
        assert!(matches!(
            plan.pipeline(),
            [
                ..,
                Stage::Fetch(_),
                Stage::Delete { .. },
                Stage::Sort { .. },
                Stage::Offset { rows: 1 },
                Stage::Limit { rows: 2 }
            ]
        ));
        let lowered = lower(&plan).unwrap();
        let capture = tql::render(&lowered.snapshot.unwrap()).unwrap();
        assert!(
            capture.contains("sort ") && capture.contains("offset 1; limit 2;"),
            "{capture}"
        );
        let deletion = tql::render(&lowered.query).unwrap();
        assert!(
            !deletion.contains("sort ")
                && !deletion.contains("offset")
                && !deletion.contains("limit"),
            "{deletion}"
        );
        assert!(plan.fetched_thing_is_deleted());
        assert_eq!(plan.statement_counts(), (1, 1));
    }

    #[test]
    fn deletion_snapshot_captures_required_roles_without_filtering_deleted_roots() {
        let lowered = lower(&race::delete_purchases_returning(true)).unwrap();
        assert_same_ast(
            &tql::render(&lowered.query).unwrap(),
            "match $purchase isa! purchase; delete $purchase;",
        );
        assert_same_ast(
            &tql::render(&lowered.snapshot.unwrap()).unwrap(),
            r#"match $purchase isa! purchase;
               match $purchase isa! $PlanFetchType;
                 try { $purchase links (buyer: $PlanFetchRole0);
                       $PlanFetchRole0 isa! $PlanFetchRole0Type;
                       let $PlanFetchRole0Iid = iid($PlanFetchRole0);
                       let $PlanFetchRole0Label = label($PlanFetchRole0Type); };
                 try { $purchase links (item: $PlanFetchRole1);
                       $PlanFetchRole1 isa! $PlanFetchRole1Type;
                       let $PlanFetchRole1Iid = iid($PlanFetchRole1);
                       let $PlanFetchRole1Label = label($PlanFetchRole1Type); };
               fetch {
                 "_iid": iid($purchase), "_type": label($PlanFetchType),
                 "attributes": { $purchase.* },
                 "_role_0_iid": $PlanFetchRole0Iid?,
                 "_role_0_type": $PlanFetchRole0Label?,
                 "_role_0_attributes": { $PlanFetchRole0?.* },
                 "_role_1_iid": $PlanFetchRole1Iid?,
                 "_role_1_type": $PlanFetchRole1Label?,
                 "_role_1_attributes": { $PlanFetchRole1?.* }
               };"#,
        );
    }

    #[test]
    fn purchase_lowers_to_the_one_query_race_pipeline() {
        let plan = race::purchase("O1", "I1", "A1");
        let (actual, given) = typeql(&plan);
        // A matched write counts its rows on the server.
        assert_same_ast(
            &actual,
            &format!("{} reduce $PlanCount = count;", race::PURCHASE_TYPEQL),
        );
        let given = given.unwrap();
        assert_eq!(given.variables, ["order_id", "item_id", "account_id"]);
        assert_eq!(given.rows.len(), 1);
        // Caller values travel only as given rows.
        for value in ["O1", "I1", "A1"] {
            assert!(!actual.contains(&format!("\"{value}\"")));
        }
    }

    #[test]
    fn implicit_purchase_keeps_caller_values_out_of_typeql() {
        let (actual, given) = typeql(&race::implicit_purchase(
            "private-order",
            "private-item",
            "private-buyer",
        ));
        let given = given.unwrap();
        // Every value is a parameter named after what it compares or writes.
        assert_eq!(
            given.variables,
            ["stock", "item_id", "account_id", "stock_2", "order_id"]
        );
        assert_eq!(given.rows.len(), 1);
        for value in ["private-order", "private-item", "private-buyer"] {
            assert!(!actual.contains(value));
        }
    }

    /// Replacing an item's stock and price from two inputs clears both
    /// fields in one match and one delete, then inserts the inputs: no
    /// `select` or `distinct` between them. Measured on TypeDB 3.16.0-rc0
    /// (raw TypeQL, both spellings): fields with at most one value keep the
    /// rows (1 to 1, 2 to 2, 4 to 4); a field with two values answers 2 rows
    /// for one thing, and two such fields 4, as TypeDB does. The 3.14 text
    /// is asserted here, not run.
    #[test]
    fn replacing_two_fields_from_inputs_clears_them_in_one_delete() {
        use crate::plan_builders::{ValueTransport, authority::PlanAuthority, write};
        let authority =
            PlanAuthority::new(race::schema(), race::touch().managed_semantics().clone());
        let owner = TypeId::new(TypeKind::Entity, "item").unwrap();
        let fields = ["stock", "price"].map(|name| {
            type_bridge_contract::schema::OwnsFactId::new(
                owner.clone(),
                AttributeId::new(name).unwrap(),
            )
            .unwrap()
        });
        let values = fields
            .iter()
            .cloned()
            .zip([CanonicalValue::Long(7), CanonicalValue::Long(19)])
            .collect::<Vec<_>>();
        let plan = write::update(
            &authority,
            ValueTransport::Given,
            write::ThingUpdate {
                type_id: &owner,
                selection: write::UpdateSelection::Iid("0x01"),
                keys: &[],
                cleared_fields: &fields,
                fields: &values,
                cleared_roles: &[],
                players: &[],
                document_roles: vec![],
            },
        )
        .unwrap();
        // The answer's own read after the insert is not the clear's.
        let written = |delete: &str| {
            format!(
                "given $in0: integer, $in1: integer; \
                 match $thing0 isa! item; $thing0 iid 0x01; \
                 match try {{ $thing0 has stock $PlanHas1x0; $PlanHas1x0 isa! stock; }}; \
                 try {{ $thing0 has price $PlanHas1x1; $PlanHas1x1 isa! price; }}; \
                 delete {delete} \
                 insert $thing0 has stock == $in0; $thing0 has price == $in1; \
                 select $thing0; distinct; match $thing0 isa! $PlanFetchType; \
                 fetch {{ \"_iid\": iid($thing0), \"_type\": label($PlanFetchType), \
                 \"attributes\": {{ $thing0.* }} }};"
            )
        };
        let (source, given) = typeql(plan.local());
        assert_eq!(given.unwrap().rows.len(), 1);
        assert_same_ast(
            &source,
            &written(
                "if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $thing0; }; \
                 if { isset $PlanHas1x1; } then { has $PlanHas1x1 of $thing0; };",
            ),
        );
        assert_same_ast(
            &typeql_314(plan.local()),
            &written("try { has $PlanHas1x0 of $thing0; }; try { has $PlanHas1x1 of $thing0; };"),
        );
    }

    #[test]
    fn touch_and_ownership_delete_lower_to_hand_written_pipelines() {
        let counted = |text: &str| format!("{text} reduce $PlanCount = count;");
        assert_same_ast(&typeql(&race::touch()).0, &counted(race::TOUCH_TYPEQL));
        assert_same_ast(
            &typeql(&race::drop_price()).0,
            &counted(race::DROP_PRICE_TYPEQL),
        );
        assert_same_ast(
            &typeql_314(&race::drop_price()),
            &counted(&race::DROP_PRICE_TYPEQL.replace(
                "if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $item; }",
                "try { has $PlanHas1x0 of $item; }",
            )),
        );
    }

    #[test]
    fn write_rows_appends_its_projection_and_reads_keep_their_operation() {
        let (actual, _) = typeql(&race::touch_rows());
        assert_same_ast(&actual, &format!("{} select $doctor;", race::TOUCH_TYPEQL));
        let exists = race::stock_read(Operation::Exists);
        assert_same_ast(
            &typeql(&exists).0,
            &format!("{} limit 1;", race::STOCK_READ_TYPEQL),
        );
        let count = race::stock_read(Operation::Count);
        assert_same_ast(
            &typeql(&count).0,
            &format!("{} reduce $PlanCount = count;", race::STOCK_READ_TYPEQL),
        );
    }

    /// Items dearer than some cheap item (under 10): Pen 2, Mug 5, Coke 19
    /// match the rows (Mug, Pen), (Coke, Pen), (Coke, Mug). A count counts
    /// the rows that reach it, so the plan's TypeQL is the match and the
    /// count; per item it is the `select` and `distinct` the caller writes.
    #[test]
    fn a_count_counts_the_rows_that_reach_it() {
        use super::write_blocks::shop;
        use type_bridge_contract::migration_assertion::ValueComparator::{Greater, Less};
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::query_steps::{Thing, Value};
        use type_bridge_contract::value::CanonicalValue;
        let declared = shop::declared();
        let join = "match $item isa! item; $item_2 isa! item;
             $item has price $item_price; $item_2 has price $item_2_price;
             $item_2_price > $item_price; $item_price < $price;";
        let built = |select: bool, distinct: bool| {
            let mut plan = PlanBuilder::new();
            let cheap = plan.exact(shop::entity("item"));
            let dearer = plan.exact(shop::entity("item"));
            let cheap_price = plan.field(cheap, shop::attribute("price"));
            let dearer_price = plan.field(dearer, shop::attribute("price"));
            plan.compare(
                QueryOperand::Binding {
                    binding: cheap_price,
                },
                Less,
                QueryOperand::Literal {
                    value: CanonicalValue::Long(10),
                },
            );
            plan.compare(
                QueryOperand::Binding {
                    binding: dearer_price,
                },
                Greater,
                QueryOperand::Binding {
                    binding: cheap_price,
                },
            );
            if select {
                plan.select(vec![dearer]);
            }
            if distinct {
                plan.distinct();
            }
            plan.count();
            plan.build(&declared, shop::semantics(&declared)).unwrap()
        };
        let counted = |tail: &str| format!("given $price: integer; {join} {tail}");
        // TypeDB 3.16 counts 3, 3 and 2.
        assert_same_ast(
            &typeql(&built(false, false)).0,
            &counted("reduce $PlanCount = count;"),
        );
        assert_same_ast(
            &typeql(&built(true, false)).0,
            &counted("select $item_2; reduce $PlanCount = count;"),
        );
        assert_same_ast(
            &typeql(&built(true, true)).0,
            &counted("select $item_2; distinct; reduce $PlanCount = count;"),
        );

        // A step count still passes through the step lowering's own
        // `select; distinct` of the things its answer and writes read, here
        // the dearer item alone: it counts two items, Mug and Coke.
        let cheap = Thing::exact(shop::entity("item"));
        let cheap = cheap.and(
            cheap
                .field(shop::attribute("price"))
                .compare(Less, &Value::literal(CanonicalValue::Long(10))),
        );
        let dearer = Thing::exact(shop::entity("item"));
        let dearer = dearer.and(
            dearer
                .field(shop::attribute("price"))
                .compare(Greater, &cheap.field(shop::attribute("price"))),
        );
        let step = dearer.step().count().record().unwrap();
        let plan = step
            .builder
            .build(&declared, shop::semantics(&declared))
            .unwrap();
        assert_same_ast(
            &typeql(&plan).0,
            "given $price: integer;
             match $item isa! item; $item_2 isa! item;
             $item has price $item_price; $item_2 has price $item_2_price;
             $item_2 has price $item_2_price_2;
             $item_price > $item_2_price; $item_2_price_2 < $price;
             select $item; distinct; reduce $PlanCount = count;",
        );
    }

    #[test]
    fn removing_role_players_lowers_like_an_ownership_deletion() {
        let statement = |block: &str| {
            format!(
                "match $purchase isa! purchase;
                 match try {{ $purchase links (buyer: $PlanPlayers1x0); }};
                 delete {block} {{ links (buyer: $PlanPlayers1x0) of $purchase; }};
                 reduce $PlanCount = count;"
            )
        };
        let plan = race::drop_buyers();
        assert_same_ast(
            &typeql(&plan).0,
            &statement("if { isset $PlanPlayers1x0; } then"),
        );
        assert_same_ast(&typeql_314(&plan), &statement("try"));
    }

    #[test]
    fn optional_delete_items_lower_to_the_delete_write_block() {
        let statement = |price: &str, buyer: &str| {
            format!(
                "match $item isa! item; $purchase isa! purchase, links (item: $item);
                 try {{ $buyer isa! account; $purchase isa! purchase, links (buyer: $buyer); }};
                 try {{ $item has price $price; }};
                 delete {price} {{ has $price of $item; }}; {buyer} {{ links (buyer: $buyer) of $purchase; }};
                 reduce $PlanCount = count;"
            )
        };
        let plan = race::void_purchases(true).unwrap();
        assert_same_ast(
            &typeql(&plan).0,
            &statement("if { isset $price; } then", "if { isset $buyer; } then"),
        );
        assert_same_ast(&typeql_314(&plan), &statement("try", "try"));
        let refusal = race::void_purchases(false).unwrap_err();
        assert_eq!(refusal.code().as_str(), "query_plan_write_unbound_target");
    }

    #[test]
    fn attaching_a_player_to_an_optional_relation_lowers_to_the_insert_write_block() {
        let statement = |block: &str| {
            format!(
                "match $item isa! item; $buyer isa! account;
                 try {{ $purchase isa! purchase, links (item: $item); }};
                 insert {block} {{ $purchase links (buyer: $buyer); }};
                 reduce $PlanCount = count;"
            )
        };
        let plan = race::name_the_buyer(true).unwrap();
        assert_same_ast(&typeql(&plan).0, &statement("if { isset $purchase; } then"));
        assert_same_ast(&typeql_314(&plan), &statement("try"));
        let refusal = race::name_the_buyer(false).unwrap_err();
        assert_eq!(refusal.code().as_str(), "query_plan_write_unbound_target");
    }

    #[test]
    fn attach_lowers_to_an_insert_over_bound_variables() {
        assert_same_ast(
            &typeql(&race::attach_on_call()).0,
            "match $doctor isa! doctor; insert $doctor has on-call true;
             reduce $PlanCount = count;",
        );
    }

    #[test]
    fn thing_iid_document_scalars_lower_without_an_extra_statement() {
        use crate::plan_builders::{PlanDraft, ValueTransport, authority::PlanAuthority};
        use type_bridge_contract::migration_assertion::QueryVariable;
        use type_bridge_contract::query_plan::DocumentScalar;
        for optional in [false, true] {
            let authority = PlanAuthority::new(
                race::schema(),
                race::purchase_fetch().managed_semantics().clone(),
            );
            let mut draft = PlanDraft::new(ValueTransport::Given);
            let root = draft.bind("root").unwrap();
            let peer = draft.bind("peer").unwrap();
            let isa = |binding| QueryPattern::Isa {
                binding,
                type_id: TypeId::new(TypeKind::Entity, "account").unwrap(),
                include_subtypes: false,
            };
            let mut document = ThingDocument::new(root, vec![]);
            document.scalars.push(DocumentScalar {
                key: QueryVariable::new("reference").unwrap(),
                binding: peer,
            });
            let plan = draft
                .finish(
                    &authority,
                    vec![
                        Stage::Match {
                            patterns: vec![
                                isa(root).into(),
                                if optional {
                                    QueryPattern::Try {
                                        patterns: vec![isa(peer)],
                                    }
                                    .into()
                                } else {
                                    isa(peer).into()
                                },
                            ],
                        },
                        Stage::Fetch(document),
                    ],
                    Operation::Rows,
                    QueryOutput::Rows { columns: vec![] },
                )
                .unwrap();
            let source = typeql(plan.local()).0;
            // An optional peer's IID is computed in a `try` guarded by
            // `isset` and read with `?` (TypeDB 3.15+).
            assert!(
                source.contains(if optional {
                    "\"reference\": $PlanFetchScalar0?"
                } else {
                    "\"reference\": iid($peer1)"
                }),
                "{source}"
            );
            assert_eq!(
                crate::plan_explain::explain(plan.local())
                    .unwrap()
                    .statements
                    .len(),
                1
            );
            let base = serde_json::json!({"_iid":"0x01", "_type":"account", "attributes":{}, "reference":"0x02"});
            remote_document(&base, plan.local()).unwrap();
            let mut absent = base;
            absent.as_object_mut().unwrap().remove("reference");
            assert_eq!(remote_document(&absent, plan.local()).is_ok(), optional);
        }
    }

    #[test]
    fn hydration_template_is_stable_across_iids_and_chunk_sizes() {
        use type_bridge_contract::id::{Iid, TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        let mut builder = PlanBuilder::new();
        let root = builder.exact(TypeId::new(TypeKind::Entity, "item").unwrap());
        builder.fetch(root, vec![]);
        let plan = builder
            .build(
                &race::schema(),
                race::purchase_template().managed_semantics().clone(),
            )
            .unwrap();
        let iid = |value: &str| Iid::new(value).unwrap();
        let first = crate::iid_hydration::render(&plan, &[iid("0x11")]).unwrap();
        let second = crate::iid_hydration::render(&plan, &[iid("0x22"), iid("0x33")]).unwrap();
        assert_eq!(first.redacted_typeql, second.redacted_typeql);
        assert_eq!(first.fingerprint, second.fingerprint);
        assert!(first.value_bearing_inputs.contains("hydration_iids"));
        let display = first.redacted_typeql.as_deref().unwrap();
        assert!(!display.contains("0x"));
        for rendered in [first.typeql, second.typeql] {
            let base = display.strip_prefix("{hydration_iids}").unwrap();
            let anchor = rendered.strip_suffix(base).unwrap();
            assert!(anchor.contains(" iid 0x"));
            assert_eq!(display.replace("{hydration_iids}", anchor), rendered);
        }
    }

    #[test]
    fn thing_fetch_lowers_to_the_released_read_back_shape() {
        assert_same_ast(
            &typeql(&race::purchase_fetch()).0,
            race::PURCHASE_FETCH_TYPEQL,
        );
        let (touch, _) = typeql(&race::touch_fetch());
        assert_same_ast(
            &touch,
            &format!(
                "{} match $doctor isa! $PlanFetchType; \
                 fetch {{ \"_iid\": iid($doctor), \"_type\": label($PlanFetchType), \
                 \"attributes\": {{ $doctor.* }} }};",
                race::TOUCH_TYPEQL
            ),
        );
    }

    #[test]
    fn templates_without_rows_and_providers_without_given_are_refused() {
        let template = race::purchase_template();
        assert_eq!(
            lower(&template).unwrap_err().code().as_str(),
            "query_plan_given_rows_missing"
        );
        let plan = race::purchase("O1", "I1", "A1");
        assert_eq!(
            staged_query(&plan, false).unwrap_err().code().as_str(),
            "query_plan_given_transport_unsupported"
        );
        let staged = staged_query(&plan, true).unwrap();
        assert!(staged.writes);
        assert_eq!(
            staged
                .failure_context
                .attribute
                .as_ref()
                .unwrap()
                .attribute()
                .label()
                .as_str(),
            "stock"
        );
    }

    #[test]
    fn answers_resolve_from_the_same_stream() {
        let rows = || QueryResult::Rows(vec![serde_json::json!({}), serde_json::json!({})]);
        let matched = Operation::Write {
            returns: WriteReturns::Matched,
        };
        let counted = serde_json::json!({"PlanCount": {"category": "Value", "value_type": "integer", "value": 2}});
        // A matched write counts on the server: one reduced row.
        assert_eq!(
            resolve(matched, QueryResult::Rows(vec![counted.clone()])).unwrap(),
            PlanAnswer::Matched(2)
        );
        assert!(resolve(matched, rows()).is_err());
        assert_eq!(
            resolve(Operation::Count, QueryResult::Rows(vec![counted])).unwrap(),
            PlanAnswer::Count(2)
        );
        assert!(resolve(Operation::Count, rows()).is_err());
        assert_eq!(
            resolve(Operation::Exists, QueryResult::Rows(vec![])).unwrap(),
            PlanAnswer::Exists(false)
        );
        assert!(matches!(
            resolve(Operation::Rows, rows()).unwrap(),
            PlanAnswer::Rows(rows) if rows.len() == 2
        ));
        assert_eq!(
            resolve(matched, QueryResult::Ok)
                .unwrap_err()
                .code()
                .as_str(),
            "query_plan_answer_shape"
        );
    }
}
