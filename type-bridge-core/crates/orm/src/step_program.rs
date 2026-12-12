//! The program a statement recorded as steps runs as.
//!
//! [`StepProgram::new`] builds a statement recorded by
//! [`type_bridge_contract::query_steps`] under a model registry: one plan,
//! or one plan with the statements that fetch its models. Every statement
//! is fixed when the program is built, so the program is the same on every
//! target. A statement that answers no models needs only a plan authority
//! ([`StepProgram::without_models`]). [`StepProgram::explain`] shows it
//! without a connection, and
//! [`StepProgram::stage`] queues it in a transaction, direct or proxy,
//! through the same staged entries; the staged call's
//! `type_bridge.plan.program` TRACE event carries the same explanation.

use std::sync::Arc;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::migration_assertion::BindingId;
use type_bridge_contract::query_plan::lint::{
    Lint, LintLevel, LintLevels, plan_lints, snapshot_lints,
};
use type_bridge_contract::query_plan::{Operation, QueryOutput, QueryPlan, Stage, WriteReturns};
use type_bridge_contract::query_remote::StagedAnswerRows;
use type_bridge_contract::query_steps::{DEFAULT_ROWS, Models, Recorded, ResultColumn, StepResult};

use crate::_registry::DescriptorRegistry;
use crate::QueryExecutionResourceLimits;
use crate::execution_program::{ExecutionProgram, ExecutionProgramExplanation};
use crate::match_request::descriptor_plan::MatchRequestAdapterAuthority;
use crate::match_request::{DescriptorId, OwnedPlanFetchResult, PlanFetchStack};
use crate::plan_authority::QueryAuthority;
use crate::query_plan_exec::PlanAnswer;
use crate::session::database::Database;
use crate::session::staged::{
    CommitError, Pending, PendingError, Transaction, TransactionKind, TransactionOptions,
};

pub(crate) fn descriptor(type_id: &TypeId) -> DescriptorId {
    let kind = match type_id.kind() {
        TypeKind::Relation => "relation",
        _ => "entity",
    };
    DescriptorId::new(format!("{kind}:{}", type_id.label().as_str()))
}

/// A model fetch staged as one group; it keeps the stack's plan slice.
struct StepModels(PlanFetchStack);

impl AsRef<[QueryPlan]> for StepModels {
    fn as_ref(&self) -> &[QueryPlan] {
        self.0.plans()
    }
}

impl AsRef<PlanFetchStack> for StepModels {
    fn as_ref(&self) -> &PlanFetchStack {
        &self.0
    }
}

enum Body {
    /// One plan, or the statements of a counted `insert_many` or
    /// `put_many`, whose counts add up.
    Plans(Box<[QueryPlan]>),
    Models(Arc<StepModels>, Arc<DescriptorRegistry>),
}

/// A recorded statement built under a model registry, or under a plan
/// authority when it answers no models.
pub struct StepProgram {
    result: StepResult,
    default_window: bool,
    /// The leading match holds a condition no row satisfies: the
    /// statement answers no rows and sends nothing.
    matches_nothing: bool,
    body: Body,
    lints: Vec<Lint>,
}

fn answer_rows(result: &StepResult) -> Option<StagedAnswerRows> {
    match result {
        StepResult::One(_) => Some(StagedAnswerRows { min: 1, max: 1 }),
        StepResult::Optional(_) => Some(StagedAnswerRows { min: 0, max: 1 }),
        _ => None,
    }
}

fn value_columns(result: &mut StepResult, plan: &QueryPlan) {
    if let (
        StepResult::Rows(shapes) | StepResult::Optional(shapes) | StepResult::One(shapes),
        QueryOutput::Rows { columns },
    ) = (result, plan.output())
    {
        for (shape, binding) in shapes.iter_mut().zip(columns) {
            if let ResultColumn::Value { optional } = shape {
                *optional = plan.output_is_optional(*binding);
            }
        }
    }
}

impl StepProgram {
    /// Build `recorded` under `registry`'s installed schema authority.
    ///
    /// # Errors
    ///
    /// Returns plan validation failures, or a model projection the fetch
    /// stack cannot prove complete.
    pub fn new(registry: Arc<DescriptorRegistry>, recorded: Recorded) -> Result<Self, Diagnostic> {
        let authority = MatchRequestAdapterAuthority::from_registry(&registry)?;
        let utility_window = recorded.utility_window();
        let caller_window = recorded.caller_window();
        let crosses = recorded.builder.crosses().clone();
        let semantics = authority
            .context()
            .managed_state()
            .managed_semantic_schema()
            .clone();
        let Recorded {
            mut builder,
            mut result,
            models,
            default_window,
            matches_nothing,
        } = recorded;
        let rows = answer_rows(&result);
        let lints =
            |plan: &QueryPlan| plan_lints(plan, authority.declared(), utility_window, &crosses);
        let (body, found) = match models {
            Models::None => {
                let (plans, found) = built(
                    &builder,
                    authority.declared(),
                    semantics,
                    utility_window,
                    &mut result,
                )?;
                (Body::Plans(plans), found)
            }
            Models::Columns => {
                let plan = builder.build(authority.declared(), semantics)?;
                let found = lints(&plan)?;
                let QueryOutput::Rows { columns } = plan.output() else {
                    return Err(Diagnostic::new(
                        ErrorCode::PLAN_RETURNING_MODELS_SHAPE,
                        "a step plan's models come from its output columns",
                    ));
                };
                value_columns(&mut result, &plan);
                let shapes = match &result {
                    StepResult::Rows(shapes)
                    | StepResult::Optional(shapes)
                    | StepResult::One(shapes) => shapes.as_slice(),
                    _ => &[],
                };
                // Two columns of one binding are one model slot.
                let mut slots: Vec<(BindingId, DescriptorId)> = Vec::new();
                for (binding, shape) in columns.iter().zip(shapes) {
                    if let ResultColumn::Model { type_id, .. } | ResultColumn::Collect { type_id } =
                        shape
                        && !slots.iter().any(|(slot, _)| slot == binding)
                    {
                        slots.push((*binding, descriptor(type_id)));
                    }
                }
                // Collected columns are named, not inferred from the plan.
                let collected: Vec<_> = columns
                    .iter()
                    .zip(shapes)
                    .filter(|(_, shape)| matches!(shape, ResultColumn::Collect { .. }))
                    .map(|(binding, _)| *binding)
                    .collect();
                let mut stack = crate::match_request::build_collected_plan_fetch_stack(
                    &registry, &plan, &slots, &collected,
                )?;
                stack.rows = rows;
                // Optional model columns are proved on their own, as they
                // may be absent in a row.
                stack.optional = columns
                    .iter()
                    .zip(shapes)
                    .filter(|(_, shape)| {
                        matches!(shape, ResultColumn::Model { optional: true, .. })
                    })
                    .map(|(binding, _)| *binding)
                    .collect();
                (
                    Body::Models(Arc::new(StepModels(stack)), Arc::clone(&registry)),
                    found,
                )
            }
            Models::Written { thing, type_id } => {
                let roles = crate::match_request::plan_fetch_stack::model_document_roles(
                    &registry, &authority, &type_id,
                )?;
                // Before a delete of the thing, this is its snapshot,
                // whose windows are linted as the caller wrote them: the
                // statement is built a second time without it only when
                // the caller wrote a window.
                let written = caller_window
                    .then(|| builder.build(authority.declared(), semantics.clone()))
                    .transpose()?;
                builder.fetch_held(thing, roles);
                let plan = builder.build(authority.declared(), semantics)?;
                let found = match &written {
                    Some(written) => snapshot_lints(
                        written,
                        &plan,
                        authority.declared(),
                        utility_window,
                        &crosses,
                    )?,
                    None => lints(&plan)?,
                };
                let mut stack = crate::match_request::build_plan_fetch_stack(
                    &registry,
                    &plan,
                    &[(thing, descriptor(&type_id))],
                )?;
                stack.rows = rows;
                (
                    Body::Models(Arc::new(StepModels(stack)), Arc::clone(&registry)),
                    found,
                )
            }
            Models::Rows { thing, type_id } => {
                let roles = crate::match_request::plan_fetch_stack::model_document_roles(
                    &registry, &authority, &type_id,
                )?;
                let plans =
                    builder.build_step_row_models(authority.declared(), semantics, thing, roles)?;
                // Rows recorded one by one fetch the thing each creates.
                let thing = plans.projection_plan().fetched_thing().unwrap_or(thing);
                // Every split statement has the projection plan's stages.
                let found = lints(plans.projection_plan())?;
                let stack = crate::match_request::build_bulk_plan_fetch_stack(
                    &registry,
                    plans,
                    (thing, descriptor(&type_id)),
                )?;
                (
                    Body::Models(Arc::new(StepModels(stack)), Arc::clone(&registry)),
                    found,
                )
            }
        };
        Ok(Self {
            result,
            default_window,
            matches_nothing,
            body,
            lints: found,
        })
    }

    /// Build `recorded` under a plan authority alone, for a statement that
    /// answers no models: a count, existence, values, or a write ending in
    /// `count`.
    ///
    /// # Errors
    ///
    /// Refuses a statement that answers models
    /// (`plan_returning_models_shape`); returns plan validation failures.
    pub fn without_models(
        authority: &QueryAuthority,
        recorded: Recorded,
    ) -> Result<Self, Diagnostic> {
        let utility_window = recorded.utility_window();
        let Recorded {
            builder,
            mut result,
            models,
            default_window,
            matches_nothing,
        } = recorded;
        if models != Models::None {
            return Err(Diagnostic::new(
                ErrorCode::PLAN_RETURNING_MODELS_SHAPE,
                "a statement that answers models is built under its model registry",
            ));
        }
        let semantics = authority
            .context()
            .managed_state()
            .managed_semantic_schema()
            .clone();
        let (plans, lints) = built(
            &builder,
            authority.declared(),
            semantics,
            utility_window,
            &mut result,
        )?;
        Ok(Self {
            body: Body::Plans(plans),
            result,
            default_window,
            matches_nothing,
            lints,
        })
    }

    /// The statement's lints, found when it was built, at every level.
    #[must_use]
    pub fn lints(&self) -> &[Lint] {
        &self.lints
    }

    /// Apply `levels` to the statement's lints before any I/O: a `deny`
    /// refuses it with the lint's code, a `warn` emits one coded
    /// `tracing` warning on the `type_bridge.plan` target.
    ///
    /// # Errors
    ///
    /// Returns the first lint at `deny`.
    pub fn check_lints(&self, levels: &LintLevels) -> Result<(), Diagnostic> {
        if let Some(lint) = self
            .lints
            .iter()
            .find(|lint| levels.level(lint.code()) == LintLevel::Deny)
        {
            return Err(lint.diagnostic());
        }
        for lint in &self.lints {
            if levels.level(lint.code()) == LintLevel::Warn {
                tracing::warn!(
                    target: "type_bridge.plan",
                    code = lint.code().as_str(),
                    stage = lint.stage(),
                    reason = lint.message(),
                    "type_bridge.plan.lint"
                );
            }
        }
        Ok(())
    }

    /// What the statement answers.
    #[must_use]
    pub fn result(&self) -> &StepResult {
        &self.result
    }

    /// The program's plans, in execution order.
    #[must_use]
    pub fn plans(&self) -> &[QueryPlan] {
        if self.matches_nothing {
            return &[];
        }
        match &self.body {
            Body::Plans(plans) => plans,
            Body::Models(models, _) => models.0.plans(),
        }
    }

    /// Whether the statement writes.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.plans().iter().any(QueryPlan::writes)
    }

    /// The program this statement runs as, without a connection.
    ///
    /// # Errors
    ///
    /// Returns a lowering failure.
    pub fn explain(&self) -> Result<ExecutionProgramExplanation, Diagnostic> {
        let mut explanation = match &self.body {
            _ if self.matches_nothing => ExecutionProgram::Bound(&[]),
            Body::Plans(plans) => ExecutionProgram::Bound(plans),
            Body::Models(models, _) => models.0.execution_program(),
        }
        .explain()?;
        explanation.lints = self.lints.iter().map(Into::into).collect();
        Ok(explanation)
    }

    /// Run the statement in `transaction`, a context the caller owns and
    /// commits, such as a migration callback's: its writes join that
    /// transaction. The outcome is checked as [`StagedStep::outcome`]
    /// checks it; when a writing statement's answer fails, the context is
    /// left rollback-only, so its writes cannot commit.
    ///
    /// # Errors
    ///
    /// Refuses a statement that writes in a read context
    /// (`query_plan_read_only`) and rows of `insert_many` or `put_many`,
    /// which only a staged transaction correlates
    /// (`plan_batch_requires_staging`); returns execution failures and the
    /// outcome's shape failures.
    pub async fn execute(
        &self,
        transaction: &crate::session::context::TransactionContext,
        limits: QueryExecutionResourceLimits,
        cancellation: &crate::session::backend::AnswerCancellation,
        deadline: crate::QueryExecutionDeadline,
    ) -> Result<StepOutcome, crate::OrmError> {
        let failure = crate::execution_diagnostic::plan_answer_error;
        self.check_lints(transaction.lints()).map_err(failure)?;
        // Proved inside the writing stack's lease: a refused answer leaves
        // the caller's context rollback-only before it can commit.
        let resolve = |answers| self.resolved(answers, limits);
        match &self.body {
            _ if self.matches_nothing => self.resolved(self.empty_answers(), limits),
            // An empty `insert_many` counts zero without provider work.
            Body::Plans(plans) if plans.is_empty() => self.resolved(vec![], limits),
            Body::Plans(plans) => {
                transaction
                    .execute_plan_stack_checked(
                        ExecutionProgram::Bound(plans),
                        &limits,
                        cancellation,
                        deadline,
                        resolve,
                    )
                    .await
            }
            Body::Models(models, _) => {
                let stack = &models.0;
                if stack.is_bulk() {
                    return Err(failure(Diagnostic::new(
                        ErrorCode::PLAN_BATCH_REQUIRES_STAGING,
                        "bulk model proofs require the staged group path",
                    )));
                }
                transaction
                    .execute_plan_stack_checked(
                        stack.execution_program(),
                        &stack.execution_limits(limits),
                        cancellation,
                        deadline,
                        resolve,
                    )
                    .await
            }
        }
    }

    /// The executed `answers`, proved and checked against the result.
    fn resolved(
        &self,
        answers: Vec<PlanAnswer>,
        limits: QueryExecutionResourceLimits,
    ) -> Result<StepOutcome, crate::OrmError> {
        let outcome = self.proved(answers, limits)?;
        checked(&self.result, self.default_window, outcome)
            .map_err(crate::execution_diagnostic::plan_answer_error)
    }

    /// What TypeDB answers when the statement's match has no rows: each
    /// plan's empty answer, as a count of zero or no rows.
    fn empty_answers(&self) -> Vec<PlanAnswer> {
        let plans = match &self.body {
            Body::Plans(plans) => plans,
            Body::Models(models, _) => models.0.plans(),
        };
        plans
            .iter()
            .map(|plan| match plan.operation() {
                // A fetch answers documents, a thing fetch under an empty
                // row output too.
                _ if plan.fetch_document_shape().is_some()
                    || matches!(plan.pipeline().last(), Some(Stage::Fetch(_)))
                    || matches!(plan.output(), QueryOutput::Documents { .. }) =>
                {
                    PlanAnswer::Documents(vec![])
                }
                Operation::Count => PlanAnswer::Count(0),
                Operation::Exists => PlanAnswer::Exists(false),
                Operation::Write {
                    returns: WriteReturns::Matched,
                } => PlanAnswer::Matched(0),
                Operation::Rows
                | Operation::Write {
                    returns: WriteReturns::Rows,
                } => PlanAnswer::Rows(vec![]),
            })
            .collect()
    }

    /// The outcome of `answers`, before its rows are checked.
    fn proved(
        &self,
        answers: Vec<PlanAnswer>,
        limits: QueryExecutionResourceLimits,
    ) -> Result<StepOutcome, crate::OrmError> {
        let failure = crate::execution_diagnostic::plan_answer_error;
        Ok(match &self.body {
            Body::Plans(_) => {
                plan_outcome(answers.into_iter().map(Arc::new).collect()).map_err(failure)?
            }
            Body::Models(models, registry) => {
                let stack = &models.0;
                let limits = stack.execution_limits(limits);
                let answers: Vec<Arc<PlanAnswer>> = answers.into_iter().map(Arc::new).collect();
                let evidence = stack
                    .plans()
                    .iter()
                    .zip(&answers)
                    .map(|(plan, answer)| answer.to_staged(plan).map(Arc::new))
                    .collect::<Result<Vec<_>, Diagnostic>>()
                    .map_err(failure)?;
                let proof = stack.resolve_group(
                    registry,
                    &answers,
                    &evidence,
                    &vec![None; answers.len()],
                    limits,
                )?;
                StepOutcome::Models(Arc::new(proof))
            }
        })
    }

    /// Queue the statement in `transaction`; its outcome resolves after
    /// commit. `limits` bound the model answer, which is proved before the
    /// provider commits on a direct target and inside the atomic reply on a
    /// proxy, so models over them refuse the commit.
    ///
    /// # Errors
    ///
    /// Refuses a closed transaction, a write in a read transaction, or a
    /// program over the statement limit.
    pub fn stage(
        &self,
        transaction: &mut Transaction,
        limits: QueryExecutionResourceLimits,
    ) -> Result<StagedStep, PendingError> {
        self.check_lints(transaction.lints())
            .map_err(|lint| PendingError::InvalidPlan(Box::new(lint)))?;
        // The trace is the program this transaction runs: a proxy without
        // hydration runs the stack's own plans.
        let program = match &self.body {
            _ if self.matches_nothing => ExecutionProgram::Bound(&[]),
            Body::Models(models, _) if !transaction.stages_hydration() => {
                ExecutionProgram::Bound(models.0.plans())
            }
            Body::Models(models, _) => models.0.execution_program(),
            Body::Plans(plans) => ExecutionProgram::Bound(plans),
        };
        // The fired program is the explained one, its lints included.
        crate::execution_program::trace_program(|| {
            let mut explanation = program
                .explain()
                .map_err(|error| error.code().as_str().to_owned())?;
            explanation.lints = self.lints.iter().map(Into::into).collect();
            Ok(explanation)
        });
        let pending = match &self.body {
            _ if self.matches_nothing => StagedPending::Answered(
                self.proved(self.empty_answers(), limits).map_err(|error| {
                    PendingError::InvalidPlan(Box::new(Diagnostic::new(
                        ErrorCode::QUERY_REMOTE_ANSWER_KIND,
                        error.to_string(),
                    )))
                })?,
            ),
            Body::Plans(plans) => StagedPending::Plans(
                plans
                    .iter()
                    .map(|plan| {
                        transaction.stage_plan_rows(plan, answer_rows(&self.result), limits)
                    })
                    .collect::<Result<_, _>>()?,
            ),
            Body::Models(models, registry) => StagedPending::Models(transaction.stage_plan_fetch(
                Arc::clone(models),
                Arc::clone(registry),
                limits,
            )?),
        };
        Ok(StagedStep {
            result: self.result.clone(),
            default_window: self.default_window,
            pending,
        })
    }
}

impl Database {
    /// Run a read statement in its own read transaction, its models
    /// bounded by `limits`.
    ///
    /// # Errors
    ///
    /// Refuses a statement that writes; returns staging, commit and answer
    /// failures.
    pub async fn read_step(
        &self,
        program: &StepProgram,
        limits: QueryExecutionResourceLimits,
    ) -> Result<StepOutcome, StepError> {
        self.fire_step(program, TransactionKind::Read, limits).await
    }

    /// Run a statement in its own write transaction and commit it, its
    /// models bounded by `limits`.
    ///
    /// # Errors
    ///
    /// Returns staging, commit and answer failures.
    pub async fn write_step(
        &self,
        program: &StepProgram,
        limits: QueryExecutionResourceLimits,
    ) -> Result<StepOutcome, StepError> {
        self.fire_step(program, TransactionKind::Write, limits)
            .await
    }

    async fn fire_step(
        &self,
        program: &StepProgram,
        kind: TransactionKind,
        limits: QueryExecutionResourceLimits,
    ) -> Result<StepOutcome, StepError> {
        let mut transaction = self.transaction(TransactionOptions {
            kind: Some(kind),
            ..TransactionOptions::default()
        });
        let staged = program
            .stage(&mut transaction, limits)
            .map_err(StepError::Pending)?;
        transaction
            .commit()
            .await
            .map_err(|error| StepError::Commit(Box::new(error)))?;
        staged.outcome()
    }
}

enum StagedPending {
    Plans(Vec<Pending<PlanAnswer>>),
    Models(Pending<OwnedPlanFetchResult>),
    /// Answered without TypeDB: the statement's match has no rows.
    Answered(StepOutcome),
}

/// A queued statement; its outcome resolves after commit.
pub struct StagedStep {
    result: StepResult,
    default_window: bool,
    pending: StagedPending,
}

/// A committed statement's answer, checked against its [`StepResult`].
#[derive(Clone)]
pub enum StepOutcome {
    /// A count: of a read's rows, or of the rows a write wrote.
    Count(u64),
    /// Whether a read matched, or a write ran on any row.
    Exists(bool),
    /// Rows of values: reductions and value selections.
    Values(Arc<PlanAnswer>),
    /// Rows of models and values, proved against the schema.
    Models(Arc<OwnedPlanFetchResult>),
}

impl std::fmt::Debug for StepOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Count(count) => formatter.debug_tuple("Count").field(count).finish(),
            Self::Exists(exists) => formatter.debug_tuple("Exists").field(exists).finish(),
            Self::Values(answer) => formatter.debug_tuple("Values").field(answer).finish(),
            Self::Models(models) => formatter
                .debug_struct("Models")
                .field("rows", &models.row_count())
                .finish_non_exhaustive(),
        }
    }
}

impl StepOutcome {
    /// The outcome as JSON, for bindings that decode it themselves:
    /// `{"kind": "count" | "exists", "value": ..}`, `{"kind": "values",
    /// "rows": [..]}` or `{"kind": "models", "rows": n, "models": ..}` with
    /// the validated model result. Positional rows of models, collected
    /// columns included, are [`crate::step_rows::step_rows`].
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Count(count) => serde_json::json!({"kind": "count", "value": count}),
            Self::Exists(exists) => serde_json::json!({"kind": "exists", "value": exists}),
            Self::Values(answer) => match answer.as_ref() {
                PlanAnswer::Rows(rows) | PlanAnswer::Documents(rows) => {
                    serde_json::json!({"kind": "values", "rows": rows})
                }
                PlanAnswer::Count(count) | PlanAnswer::Matched(count) => {
                    serde_json::json!({"kind": "count", "value": count})
                }
                PlanAnswer::Exists(exists) => {
                    serde_json::json!({"kind": "exists", "value": exists})
                }
            },
            Self::Models(models) => serde_json::json!({
                "kind": "models",
                "rows": models.row_count(),
                "models": models.result().result(),
            }),
        }
    }
}

impl StagedStep {
    /// The committed outcome.
    ///
    /// # Errors
    ///
    /// Returns the pending failure, `query_model_exactly_one` when a
    /// one-row result has none or several (or an at-most-one result has
    /// several), or `query_model_complete_rows_exceeded` when a read without
    /// a limit of its own matched more than [`DEFAULT_ROWS`] rows.
    pub fn outcome(&self) -> Result<StepOutcome, StepError> {
        let outcome = match &self.pending {
            StagedPending::Plans(pending) => plan_outcome(
                pending
                    .iter()
                    .map(Pending::get)
                    .collect::<Result<_, _>>()
                    .map_err(StepError::Pending)?,
            )
            .map_err(StepError::Answer)?,
            StagedPending::Models(pending) => {
                StepOutcome::Models(pending.get().map_err(StepError::Pending)?)
            }
            StagedPending::Answered(outcome) => outcome.clone(),
        };
        checked(&self.result, self.default_window, outcome).map_err(StepError::Answer)
    }
}

/// The outcome of a statement's plans: one plan's answer as it is, or the
/// counts of several (none for an empty `insert_many`) added up.
fn plan_outcome(mut answers: Vec<Arc<PlanAnswer>>) -> Result<StepOutcome, Diagnostic> {
    if answers.len() == 1 {
        let answer = answers.pop().expect("one answer");
        return Ok(match answer.as_ref() {
            PlanAnswer::Count(count) | PlanAnswer::Matched(count) => StepOutcome::Count(*count),
            PlanAnswer::Exists(exists) => StepOutcome::Exists(*exists),
            _ => StepOutcome::Values(answer),
        });
    }
    answers
        .iter()
        .try_fold(0u64, |total, answer| match answer.as_ref() {
            PlanAnswer::Count(count) | PlanAnswer::Matched(count) => Some(total + count),
            _ => None,
        })
        .map(StepOutcome::Count)
        .ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::QUERY_REMOTE_ANSWER_KIND,
                "a statement of several plans answers their counts",
            )
        })
}

/// The plans of a statement that answers no models, its value columns'
/// optionality read from its one plan, and the statement's lints, found
/// once on its first plan, whose stages every split statement shares.
fn built(
    builder: &type_bridge_contract::query_plan::PlanBuilder,
    declared: &type_bridge_contract::schema::DeclaredSchema,
    semantics: type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint,
    utility_window: bool,
    result: &mut StepResult,
) -> Result<(Box<[QueryPlan]>, Vec<Lint>), Diagnostic> {
    let built = builder.build_plans(
        declared,
        semantics,
        false,
        type_bridge_contract::split::SplitLimits::CANONICAL,
    )?;
    // An empty list of rows sends no statement, so it has none to lint.
    let lints = match built.plans().first() {
        Some(plan) => plan_lints(plan, declared, utility_window, builder.crosses())?,
        None => Vec::new(),
    };
    let plans = built.plans().to_vec();
    if let [plan] = plans.as_slice() {
        value_columns(result, plan);
    }
    Ok((plans.into_boxed_slice(), lints))
}

/// `outcome`, refused when its rows break `result`: a one-row result with
/// none or several, an at-most-one result with several, or a read in the
/// default window over [`DEFAULT_ROWS`] rows.
fn checked(
    result: &StepResult,
    default_window: bool,
    outcome: StepOutcome,
) -> Result<StepOutcome, Diagnostic> {
    // A write's exists is its count of rows above zero, as TypeQL answers
    // `update ...; reduce $n = count;`.
    let outcome = match (result, outcome) {
        (StepResult::Exists, StepOutcome::Count(rows)) => StepOutcome::Exists(rows > 0),
        (_, outcome) => outcome,
    };
    let rows = match &outcome {
        StepOutcome::Values(answer) => match answer.as_ref() {
            PlanAnswer::Rows(rows) => Some(rows.len()),
            _ => None,
        },
        StepOutcome::Models(models) => Some(models.row_count()),
        _ => None,
    };
    if let Some(rows) = rows {
        let exactly_one = || {
            Diagnostic::new(
                ErrorCode::QUERY_MODEL_EXACTLY_ONE,
                "The query did not select exactly one result",
            )
            .with_detail("actual", i64::try_from(rows).unwrap_or(i64::MAX))
        };
        match result {
            StepResult::One(_) if rows != 1 => return Err(exactly_one()),
            StepResult::Optional(_) if rows > 1 => return Err(exactly_one()),
            StepResult::Rows(_)
                if default_window && u64::try_from(rows).unwrap_or(u64::MAX) > DEFAULT_ROWS =>
            {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_MODEL_COMPLETE_ROWS_EXCEEDED,
                    "more rows matched than the default window of a read accepts",
                ));
            }
            _ => {}
        }
    }
    Ok(outcome)
}

/// Why a statement has no outcome.
#[derive(Debug)]
pub enum StepError {
    /// Staging refused the statement, or its answer failed.
    Pending(PendingError),
    /// The transaction did not commit.
    Commit(Box<CommitError>),
    /// The committed answer breaks the statement's result shape.
    Answer(Diagnostic),
}
