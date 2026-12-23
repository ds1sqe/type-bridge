//! Deferred transaction execution shared by one-shot and staged callers.

use crate::query_plan_exec::StagedBudget;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use type_bridge_contract::error_code::ErrorCode;

use super::backend::{
    AnswerLimits, BoundedAnswerLimits, BoxFuture, DriverBackend, GivenRowsSpec, QueryResult, TxType,
};
use super::eager::EagerTransaction;
use super::staged_proxy::ProxyStaging;
use super::transaction::OwnedTransaction;
use crate::_registry::DescriptorRegistry;
use crate::error::{ClassifiedCommitError, OrmError};
use crate::match_request::selected_result_executor::SelectedResultExecutor;
use crate::match_request::{
    MatchError, MatchErrorPathSegment, MatchExecutionLimits, ValidatedMatchRequest,
    ValidatedMatchResult,
};
pub use crate::query_plan_exec::{PlanAnswer, merge_plan_answers};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::failure::{Failure, Phase};
use type_bridge_contract::query_plan::QueryPlan;
use type_bridge_contract::query_remote::{
    SdkDiagnosticProjection, StagedAnswer, StagedAnswerRows, StagedPlan, StagedRequest,
};
use type_bridge_contract::sdk_diagnostic::{
    FailureContext, SdkExecutionDiagnostic, SdkProviderOperation,
};

/// Provider transaction kind. An omitted kind is inferred from staged writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionKind {
    /// Read-only transaction.
    Read,
    /// Data transaction.
    Write,
    /// Schema transaction.
    Schema,
}
impl From<TransactionKind> for TxType {
    fn from(kind: TransactionKind) -> Self {
        match kind {
            TransactionKind::Read => Self::Read,
            TransactionKind::Write => Self::Write,
            TransactionKind::Schema => Self::Schema,
        }
    }
}
impl From<TxType> for TransactionKind {
    fn from(kind: TxType) -> Self {
        match kind {
            TxType::Read => Self::Read,
            TxType::Write => Self::Write,
            TxType::Schema => Self::Schema,
        }
    }
}

/// Options for one deferred transaction's atomic execution units.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct TransactionOptions {
    /// Collect diagnostic phase timestamps without a tracing subscriber.
    pub collect_phase_timestamps: bool,
    /// Explicit provider kind, or infer from the staged queries.
    pub kind: Option<TransactionKind>,
    /// Limits enforced while reading each answer. An absolute deadline supplied
    /// here is captured as a relative timeout when this transaction is created.
    pub answer_limits: AnswerLimits,
    /// Server-side transaction lifetime and schema-lock acquisition timeout.
    pub deadline: Option<Duration>,
    /// Close without committing, retaining answers only.
    pub never_commit: bool,
    /// Relative answer timeout refreshed at every commit.
    pub answer_timeout: Option<Duration>,
    /// Per-call timeout, inherited from the connection when unset.
    /// Typed plans default to 60000 ms; raw queries have no implicit deadline.
    /// An explicit unbounded value disables this deadline; commit is never interrupted.
    pub timeout: Option<crate::QueryTimeout>,
    /// Lint levels for the statements staged here, inherited from the
    /// database handle when unset.
    pub lints: Option<Arc<type_bridge_contract::query_plan::lint::LintLevels>>,
}
impl TransactionOptions {
    /// Enable diagnostic timeline collection for each commit.
    pub fn with_collect_phase_timestamps(mut self, collect: bool) -> Self {
        self.collect_phase_timestamps = collect;
        self
    }

    /// Configure execution duration independently of plan construction.
    pub fn with_timeout(mut self, timeout: crate::QueryTimeout) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Set an explicit kind.
    pub fn with_kind(mut self, kind: TransactionKind) -> Self {
        self.kind = Some(kind);
        self
    }
    /// Set the lint levels statements are staged under.
    pub fn with_lints(mut self, lints: type_bridge_contract::query_plan::lint::LintLevels) -> Self {
        self.lints = Some(Arc::new(lints));
        self
    }
    /// Set answer limits.
    pub fn with_answer_limits(mut self, limits: impl Into<AnswerLimits>) -> Self {
        let mut limits = limits.into();
        if let Some(deadline) = limits.answer.deadline {
            let timeout = deadline.saturating_duration_since(Instant::now());
            self.answer_timeout = Some(
                self.answer_timeout
                    .map_or(timeout, |existing| existing.min(timeout)),
            );
        }
        limits.answer.deadline = None;
        self.answer_limits = limits;
        self
    }
    /// Set a relative local answer timeout for each atomic execution.
    pub fn with_answer_timeout(mut self, timeout: Duration) -> Self {
        self.answer_timeout = Some(timeout);
        self
    }
    /// Set the server-side lifetime.
    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = Some(deadline);
        self
    }
    /// Close each execution without committing.
    pub fn with_never_commit(mut self, never_commit: bool) -> Self {
        self.never_commit = never_commit;
        self
    }
}

/// TypeQL and its transport inputs, until typed plans replace this adapter.
#[derive(Clone)]
pub struct StagedQuery {
    /// TypeQL statement.
    pub typeql: String,
    /// Optional given rows.
    pub rows: Option<GivenRowsSpec>,
    /// Whether the statement may write.
    pub writes: bool,
    pub(crate) canonical: bool,
    /// Returning captures and mutations stream bounded answers whether their
    /// inputs travel as Given rows or literal membership.
    pub(crate) returning_delete_phase: bool,
    pub(crate) fingerprint: Option<String>,
    pub(crate) redacted_typeql: Option<String>,
    pub(crate) redacted_snapshot: Option<String>,
    // Keep optional snapshot state out of ordinary query futures.
    pub(crate) snapshot: Option<Box<(String, PlanSource, std::collections::BTreeSet<String>)>>,
    /// Given columns rendered into literal terms; explain and traces must redact them.
    pub value_bearing_inputs: std::collections::BTreeSet<String>,
    /// Value-free schema context supplied by the plan lowering layer.
    pub failure_context: FailureContext,
}
impl std::fmt::Debug for StagedQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StagedQuery")
            .field("writes", &self.writes)
            .field("canonical", &self.canonical)
            .field("row_count", &self.rows.as_ref().map(|rows| rows.rows.len()))
            .field("has_snapshot", &self.snapshot.is_some())
            .finish_non_exhaustive()
    }
}

impl StagedQuery {
    /// Stage raw TypeQL with an explicit write declaration.
    pub fn new(typeql: impl Into<String>, writes: bool) -> Self {
        Self {
            typeql: typeql.into(),
            rows: None,
            writes,
            canonical: false,
            returning_delete_phase: false,
            fingerprint: None,
            redacted_typeql: None,
            redacted_snapshot: None,
            snapshot: None,
            value_bearing_inputs: Default::default(),
            failure_context: FailureContext::default(),
        }
    }
    pub(crate) async fn execute(
        &self,
        ops: &mut dyn super::backend::TransactionOps,
        limits: &AnswerLimits,
    ) -> Result<QueryResult, OrmError> {
        self.execute_inner(ops, limits.clone(), false, None)
            .await
            .map_err(|error| self.provider_error(error))
            .map(|(answer, _)| answer)
    }

    pub(crate) async fn execute_counted(
        &self,
        ops: &mut dyn super::backend::TransactionOps,
        limits: AnswerLimits,
        plan: Option<&QueryPlan>,
    ) -> Result<(QueryResult, super::backend::BoundedAnswerStats), OrmError> {
        self.execute_inner(ops, limits, true, plan)
            .await
            .map_err(|error| self.provider_error(error))
    }

    fn provider_error(&self, error: OrmError) -> OrmError {
        // Custom providers may echo the full statement. Preserve runtime-
        // classified failures, whose parser accepts only value-free messages.
        if self.canonical && error.failure().is_none() {
            let scrub = |message: String, description: &str| {
                let code = message
                    .strip_prefix('[')
                    .and_then(|s| s.split_once(']'))
                    .and_then(|(code, _)| type_bridge_contract::failure::Code::new(code));
                code.map_or_else(
                    || description.to_owned(),
                    |code| format!("[{}] {description}", code.as_str()),
                )
            };
            return match error {
                OrmError::QueryExecution(text) => {
                    OrmError::QueryExecution(scrub(text, "Provider query failed"))
                }
                OrmError::Connection(text) => {
                    OrmError::Connection(scrub(text, "Provider connection failed"))
                }
                OrmError::Transaction(text) => {
                    OrmError::Transaction(scrub(text, "Provider transaction failed"))
                }
                other => other,
            };
        }
        error
    }

    /// Execute the shared provider program, retaining validated capture evidence.
    #[tracing::instrument(target = "type_bridge.plan", name = "type_bridge.plan.stage", skip_all, fields(fingerprint = self.fingerprint.as_deref().unwrap_or("")))]
    async fn execute_inner(
        &self,
        ops: &mut dyn super::backend::TransactionOps,
        mut limits: AnswerLimits,
        count: bool,
        validation: Option<&QueryPlan>,
    ) -> Result<(QueryResult, super::backend::BoundedAnswerStats), OrmError> {
        use tracing::Instrument;
        let mut meter = (count || self.snapshot.is_some())
            .then(|| crate::answer_meter::AnswerMeter::new(&limits.answer));
        let streamed = count && (self.rows.is_some() || self.returning_delete_phase);
        let snapshot = if let Some((typeql, plan, _)) = self.snapshot.as_deref() {
            let answer = if streamed {
                tracing::trace!(target: "type_bridge.io", statement = self.redacted_snapshot.as_deref().unwrap_or("<redacted statement>"), "type_bridge.io.provider.statement");
                collect_counted(
                    ops,
                    typeql,
                    self.rows.clone(),
                    limits.clone(),
                    meter.as_mut().expect("snapshot meter"),
                    true,
                    validation,
                )
                .await?
            } else {
                ops
                .query_materialized_bounded(
                    typeql,
                    self.rows.clone(),
                    limits.clone(),
                    self.canonical,
                    self.redacted_snapshot.as_deref(),
                )
                .instrument(tracing::debug_span!(target: "type_bridge.io", "type_bridge.io.provider", index = 0, writes = false, bytes_sent = typeql.len()))
                .await?
            };
            let meter = meter.as_mut().expect("snapshot meter");
            if !streamed && let QueryResult::Rows(items) | QueryResult::Documents(items) = &answer {
                for item in items {
                    meter.accept_value(item)?;
                }
            }
            limits.answer.max_items = limits.answer.max_items.saturating_sub(meter.items());
            limits.answer.max_bytes = limits.answer.max_bytes.saturating_sub(meter.bytes());
            crate::query_plan_exec::validate_snapshot(
                plan.plan().map_err(plan_answer_error)?,
                &answer,
            )
            .map_err(plan_answer_error)?;
            Some(answer)
        } else {
            None
        };
        let answer = if streamed {
            tracing::trace!(target: "type_bridge.io", statement = self.redacted_typeql.as_deref().unwrap_or("<redacted statement>"), "type_bridge.io.provider.statement");
            collect_counted(
                ops,
                &self.typeql,
                self.rows.clone(),
                limits.clone(),
                meter.as_mut().expect("counted meter"),
                validation.map_or(!self.writes, |plan| {
                    // A separated pre-delete capture keeps the deletion plan's
                    // trusted fetch shape, but runs as a read-only statement.
                    (!self.writes && plan.fetch_document_shape().is_some())
                        || !plan.collected_bindings().is_empty()
                        || matches!(
                            plan.output(),
                            type_bridge_contract::query_plan::QueryOutput::Documents { .. }
                        )
                        || matches!(
                            plan.pipeline().last(),
                            Some(type_bridge_contract::query_plan::Stage::Fetch(_))
                        )
                }),
                validation,
            )
            .await?
        } else {
            ops
            .query_materialized_bounded(
                &self.typeql,
                self.rows.clone(),
                limits,
                self.canonical,
                self.redacted_typeql.as_deref(),
            )
            .instrument(tracing::debug_span!(target: "type_bridge.io", "type_bridge.io.provider", index = usize::from(self.snapshot.is_some()), writes = self.writes, bytes_sent = self.typeql.len()))
            .await?
        };
        if !streamed
            && let Some(meter) = &mut meter
            && let QueryResult::Rows(items) | QueryResult::Documents(items) = &answer
        {
            for item in items {
                meter.accept_value(item)?;
            }
        }
        let stats = meter.map_or_else(super::backend::BoundedAnswerStats::default, |meter| {
            super::backend::BoundedAnswerStats {
                processed_items: meter.items(),
                response_bytes: meter.bytes(),
                stopped_early: false,
            }
        });
        Ok((snapshot.unwrap_or(answer), stats))
    }

    /// Attach schema identities from the lowered plan, never provider prose.
    pub fn with_failure_context(mut self, context: FailureContext) -> Self {
        self.failure_context = context;
        self
    }
    /// Attach given-stage inputs.
    pub fn with_rows(mut self, rows: GivenRowsSpec) -> Self {
        self.rows = Some(rows);
        self
    }
    /// Use exact canonical scalar encoding for this query.
    pub fn canonical(mut self) -> Self {
        self.canonical = true;
        self
    }
}

/// Lifecycle or execution failure observed through a pending answer.
#[derive(Clone, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum PendingError {
    /// Commit has not resolved this answer yet.
    #[error("Transaction has not committed")]
    NotCommitted,
    /// The logical transaction was closed or dropped.
    #[error("Transaction is closed")]
    Closed,
    /// Rollback discarded the staged query.
    #[error("Staged query was rolled back")]
    RolledBack,
    /// An explicit read transaction refuses writes.
    #[error("Read transaction cannot stage a write")]
    ReadOnly,
    /// The plan cannot lower to one provider query; nothing was staged.
    #[error("Plan cannot be staged: {}", .0.message())]
    InvalidPlan(Box<Diagnostic>),
    /// The transaction's explicit kind refuses this staged work, such as a
    /// typed read or plan in a `Schema` transaction; nothing was staged.
    #[error("Not allowed in this transaction kind: {}", .0.message())]
    NotAllowedInKind(Box<Diagnostic>),
    /// Every pending answer observes the same failed execution.
    #[error("Transaction execution failed{index}: {diagnostic}", index = format_op_index(*op_index), diagnostic = .diagnostic.message())]
    Failed {
        /// Canonical execution diagnostic retained for every pending handle.
        diagnostic: Box<SdkExecutionDiagnostic>,
        /// Failing statement index, or none for opening/commit.
        op_index: Option<usize>,
        /// Value-free error description.
        message: String,
        /// Structural provider failure with the staged operation index.
        failure: Option<Box<Failure>>,
        /// Schema identities from the staged item.
        context: Box<FailureContext>,
    },
    /// A proxy commit the server refused under its own stable code;
    /// nothing it staged applied.
    #[error("Transaction execution failed{index}: the server refused the staged transaction ({code})", index = format_op_index(*op_index), code = .diagnostic.code())]
    Refused {
        /// Failing statement index, or none for the whole request.
        op_index: Option<usize>,
        /// The server's refusal, under its stable code.
        diagnostic: Box<SdkExecutionDiagnostic>,
    },
}

impl std::fmt::Debug for PendingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, formatter)
    }
}

async fn collect_counted(
    ops: &mut dyn super::backend::TransactionOps,
    typeql: &str,
    rows: Option<GivenRowsSpec>,
    limits: AnswerLimits,
    meter: &mut crate::answer_meter::AnswerMeter,
    documents: bool,
    validation: Option<&QueryPlan>,
) -> Result<QueryResult, OrmError> {
    use super::backend::{AnswerControl, AnswerItem};
    let mut answer = if documents {
        QueryResult::Documents(Vec::new())
    } else {
        QueryResult::Rows(Vec::new())
    };
    let mut deferred = None;
    let mut consumer = |item: AnswerItem| {
        meter.accept(&item)?;
        if let (Some(plan), AnswerItem::Document(document)) = (validation, &item)
            && plan.fetch_document_shape().is_some()
            && let Err(error) = crate::query_plan_exec::remote_document(document, plan)
        {
            deferred.get_or_insert_with(|| crate::query_plan_exec::plan_diagnostic_error(error));
        }
        if deferred.is_some() {
            return Ok(AnswerControl::Continue);
        }
        match (&mut answer, item) {
            (QueryResult::Documents(values), AnswerItem::Document(value))
            | (QueryResult::Rows(values), AnswerItem::Row(value)) => values.push(value),
            _ => {
                return Err(crate::match_request::MatchError::new(
                    ErrorCode::QUERY_PLAN_BATCH_ANSWER,
                    "Returning deletion received the wrong provider answer kind",
                )
                .into());
            }
        }
        Ok(AnswerControl::Continue)
    };
    let result = match rows {
        Some(rows) => {
            ops.query_plan_with_rows_bounded(typeql, rows, limits, &mut consumer)
                .await
        }
        None => ops.query_plan_bounded(typeql, limits, &mut consumer).await,
    };
    if let Some(error) = deferred {
        return Err(error);
    }
    result?;
    Ok(answer)
}

fn format_op_index(index: Option<usize>) -> String {
    index
        .map(|index| format!(" at operation {index}"))
        .unwrap_or_default()
}

/// Commit failure retaining the released ORM/provider error without reclassification.
#[non_exhaustive]
pub struct CommitError {
    /// Failing query index, or none for opening/commit.
    pub op_index: Option<usize>,
    /// Original failure, including existing commit certainty.
    pub error: Box<ClassifiedCommitError>,
    /// Structural classification with the staged operation index.
    pub failure: Option<Box<Failure>>,
    /// Schema identities from the executing staged item.
    pub context: Box<FailureContext>,
    operation: Option<SdkProviderOperation>,
    /// A signed server refusal or a locally annotated resource-limit refusal.
    remote: Option<Box<SdkExecutionDiagnostic>>,
    source_error: Option<Box<crate::QueryTargetError>>,
}
impl std::fmt::Debug for CommitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CommitError")
            .field("op_index", &self.op_index)
            .field("error", &self.error)
            .field("failure", &self.failure)
            .field("context", &self.context)
            .field("operation", &self.operation)
            .field("remote", &self.remote)
            .field(
                "source_error",
                &self.source_error.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}
impl std::fmt::Display for CommitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(formatter)
    }
}
impl std::error::Error for CommitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match &self.source_error {
            Some(error) => error.as_ref(),
            None => self.error.as_ref(),
        })
    }
}
impl CommitError {
    /// Attach a binding's original materialization error while retaining the
    /// classified commit outcome and diagnostic.
    /// The source occupies the caller-owned callback slot in the error's source chain.
    #[must_use]
    pub fn with_binding_source(mut self, source: Box<dyn std::error::Error + Send + Sync>) -> Self {
        self.source_error = Some(Box::new(crate::QueryTargetError::Callback(source)));
        self
    }

    pub(crate) fn map_remote_diagnostic(
        mut self,
        map: impl FnOnce(&SdkExecutionDiagnostic) -> Option<SdkExecutionDiagnostic>,
    ) -> Self {
        if let Some(remote) = &self.remote
            && let Some(mapped) = map(remote)
        {
            let mut mapped = mapped;
            for (name, value) in remote.details() {
                if !mapped.details().contains_key(name) {
                    let Ok(next) = mapped.try_with_detail(name.clone(), value.clone()) else {
                        return self;
                    };
                    mapped = next;
                }
            }
            if let Some(failure) = &self.failure {
                mapped = mapped.with_failure(failure, self.context.as_ref().clone());
            }
            self.remote = Some(Box::new(mapped));
        }
        self
    }

    fn new(error: ClassifiedCommitError, op_index: Option<usize>, context: FailureContext) -> Self {
        let failure = error.failure().map(|failure| {
            match op_index.and_then(|index| u32::try_from(index).ok()) {
                Some(index) => failure.with_op_index(index),
                None => failure,
            }
        });
        Self {
            op_index,
            error: Box::new(error),
            failure: failure.map(Box::new),
            context: Box::new(context),
            operation: None,
            remote: None,
            source_error: None,
        }
    }
    pub(crate) fn target_before_dispatch(error: crate::QueryTargetError) -> Self {
        match error {
            error @ crate::QueryTargetError::Callback(_) => {
                let mut commit = Self::new(
                    OrmError::ExecutionDiagnostic(Box::new(
                        SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Connect),
                    ))
                    .into(),
                    None,
                    Default::default(),
                );
                commit.source_error = Some(Box::new(error));
                commit
            }
            crate::QueryTargetError::Direct(error) => {
                Self::new(error.into(), None, Default::default())
            }
            error => Self::new(
                OrmError::ExecutionDiagnostic(Box::new(
                    error.into_diagnostic(SdkProviderOperation::Connect),
                ))
                .into(),
                None,
                Default::default(),
            ),
        }
    }
    pub(crate) fn staging(error: PendingError) -> Self {
        let diagnostic = match &error {
            PendingError::InvalidPlan(diagnostic) => {
                Some(crate::execution_diagnostic::lower_remote_query_diagnostic(
                    diagnostic.as_ref().clone(),
                ))
            }
            _ => error.diagnostic().cloned(),
        };
        match diagnostic {
            Some(diagnostic) => Self::new(
                OrmError::ExecutionDiagnostic(Box::new(diagnostic)).into(),
                None,
                Default::default(),
            ),
            None => Self::lifecycle(error),
        }
    }
    fn unknown(message: &str) -> Self {
        let mut error = Self::new(
            ClassifiedCommitError::Driver {
                certainty: crate::error::CommitFailureCertainty::Unknown,
                message: message.to_owned(),
            },
            None,
            Default::default(),
        );
        error.failure = Some(Box::new(Failure::Indeterminate { code: None }));
        error
    }
    pub(crate) fn proxy_projection_failure(diagnostic: SdkExecutionDiagnostic) -> Self {
        let mut error = Self::unknown("proxy model projection failed after commit");
        error.source_error = Some(Box::new(crate::QueryTargetError::Interrupted(diagnostic)));
        error
    }
    fn lifecycle(error: PendingError) -> Self {
        Self::new(
            OrmError::Transaction(error.to_string()).into(),
            None,
            Default::default(),
        )
    }
    fn pending(&self) -> PendingError {
        if let Some(remote) = &self.remote {
            return PendingError::Refused {
                op_index: self.op_index,
                diagnostic: remote.clone(),
            };
        }
        PendingError::Failed {
            diagnostic: Box::new(self.diagnostic()),
            op_index: self.op_index,
            message: self.to_string(),
            failure: self.failure.clone(),
            context: self.context.clone(),
        }
    }
    /// The server's signed refusal, when a proxy commit was refused.
    #[must_use]
    pub fn remote_refusal(&self) -> Option<&SdkExecutionDiagnostic> {
        self.remote.as_deref()
    }

    /// Canonical diagnostic retaining structural staged index and schema context.
    #[must_use]
    pub fn diagnostic(&self) -> SdkExecutionDiagnostic {
        if let Some(remote) = &self.remote {
            return remote.as_ref().clone();
        }
        match (self.failure.as_deref(), self.operation) {
            (
                Some(
                    failure @ Failure::Rejected {
                        phase: Phase::Query,
                        ..
                    },
                ),
                Some(operation),
            ) if !failure.names_unknown_schema() => {
                SdkExecutionDiagnostic::provider_failure(operation)
                    .with_failure(failure, self.context.as_ref().clone())
            }
            (Some(failure), _) => {
                SdkExecutionDiagnostic::from_failure(failure, self.context.as_ref().clone())
            }
            // An untyped failure keeps the path its refusal names: a proxy
            // raises the same refusal (a hydration limit, say) while decoding
            // the reply, where no staged index exists, so adding one here
            // would split direct and proxy paths. A typed failure's index
            // reaches the path through `with_failure`.
            (None, operation) => match self.error.as_ref() {
                ClassifiedCommitError::Orm(error) => crate::execution_diagnostic::lower_orm_error(
                    error,
                    operation.unwrap_or(SdkProviderOperation::Write),
                ),
                error => crate::execution_diagnostic::lower_commit_error(error),
            },
        }
    }
}
impl PendingError {
    /// The SDK diagnostic every binding reports for this failure, lifecycle
    /// refusals included. `None` for [`Self::InvalidPlan`] and
    /// [`Self::NotAllowedInKind`], which carry a contract diagnostic.
    #[must_use]
    pub fn sdk_diagnostic(&self) -> Option<SdkExecutionDiagnostic> {
        use type_bridge_contract::error_code::ErrorCode;
        use type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage;
        let lifecycle = |code: ErrorCode, message: &'static str| {
            SdkExecutionDiagnostic::new(
                code,
                SdkDiagnosticMessage::new(message).expect("static lifecycle message"),
            )
        };
        Some(match self {
            Self::Failed { diagnostic, .. } | Self::Refused { diagnostic, .. } => {
                diagnostic.as_ref().clone()
            }
            Self::InvalidPlan(_) | Self::NotAllowedInKind(_) => return None,
            Self::NotCommitted => lifecycle(
                ErrorCode::TRANSACTION_NOT_COMMITTED,
                "The transaction has not committed",
            ),
            Self::Closed => lifecycle(ErrorCode::TRANSACTION_CLOSED, "The transaction is closed"),
            Self::RolledBack => lifecycle(
                ErrorCode::TRANSACTION_ROLLED_BACK,
                "The staged query was rolled back",
            ),
            Self::ReadOnly => lifecycle(
                ErrorCode::TRANSACTION_READ_ONLY,
                "A read transaction cannot stage writes",
            ),
        })
    }

    /// Canonical diagnostic for a resolved execution failure.
    #[must_use]
    pub fn diagnostic(&self) -> Option<&SdkExecutionDiagnostic> {
        match self {
            Self::Failed { diagnostic, .. } | Self::Refused { diagnostic, .. } => Some(diagnostic),
            _ => None,
        }
    }
    /// Structural failure observed by all pending answers in the failed stack.
    #[must_use]
    pub fn failure(&self) -> Option<&Failure> {
        match self {
            Self::Failed { failure, .. } => failure.as_deref(),
            Self::Refused { diagnostic, .. } => diagnostic.failure(),
            _ => None,
        }
    }
}

struct PendingState<T> {
    answer: Mutex<Result<Arc<T>, PendingError>>,
    correlation:
        std::sync::OnceLock<Option<Arc<type_bridge_contract::query_plan::BulkCorrelation>>>,
}
impl<T> PendingState<T> {
    fn new() -> Self {
        Self {
            answer: Mutex::new(Err(PendingError::NotCommitted)),
            correlation: std::sync::OnceLock::new(),
        }
    }
    fn lock(
        &self,
    ) -> std::sync::LockResult<std::sync::MutexGuard<'_, Result<Arc<T>, PendingError>>> {
        self.answer.lock()
    }
}
type AnswerState<T> = Arc<PendingState<T>>;
/// An answer made visible only after its whole execution succeeds.
pub struct Pending<T> {
    state: AnswerState<T>,
}
impl<T> std::fmt::Debug for Pending<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state.lock().unwrap();
        let status = match &*state {
            Ok(_) => "ready",
            Err(PendingError::NotCommitted) => "pending",
            Err(_) => "failed",
        };
        formatter
            .debug_struct("Pending")
            .field("state", &status)
            .finish_non_exhaustive()
    }
}
impl<T> Clone for Pending<T> {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}
impl<T> Pending<T> {
    /// Retained correlation proof from this answer's existing validation pass.
    pub fn correlation(
        &self,
    ) -> Result<Option<&type_bridge_contract::query_plan::BulkCorrelation>, PendingError> {
        self.get()?;
        Ok(self
            .state
            .correlation
            .get()
            .and_then(|proof| proof.as_deref()))
    }
    /// Read the answer, or its current lifecycle/execution failure.
    pub fn get(&self) -> Result<Arc<T>, PendingError> {
        self.state.lock().unwrap().clone()
    }
}
fn close_if_pending<T>(state: &AnswerState<T>) {
    let mut state = state.lock().unwrap();
    if matches!(*state, Err(PendingError::NotCommitted)) {
        *state = Err(PendingError::Closed);
    }
}

/// A crate-private read program run on the commit's provider transaction.
///
/// A program owns what it reads, so its later statements may consume its
/// earlier answers: a paged read's rematch consumes the selection's roots,
/// which fixed staged queries cannot express. It receives the commit's
/// bounded answer limits (row/byte caps and the commit deadline) and must
/// read under them, as fixed staged queries do.
#[cfg(test)]
pub(crate) type Program<T> = Box<
    dyn for<'t> FnOnce(
            &'t mut OwnedTransaction,
            BoundedAnswerLimits,
        ) -> BoxFuture<'t, Result<T, OrmError>>
        + Send,
>;

/// A program with its answer type erased, so one stack holds every kind.
/// `Sync` keeps [`Transaction`] shareable as it was before programs.
trait StagedProgram: Send + Sync {
    /// Run once and keep the answer until the commit succeeds.
    fn run<'t>(
        &'t mut self,
        transaction: &'t mut OwnedTransaction,
        limits: BoundedAnswerLimits,
        _reply_budget: &'t mut StagedBudget,
    ) -> BoxFuture<'t, Result<(), OrmError>>;
    fn remote_limits(&self) -> Option<&MatchExecutionLimits> {
        None
    }
    fn prepare(&mut self, _hydration: bool) -> Result<(usize, usize), OrmError> {
        Ok((0, 0))
    }
    fn preparation_error(&self, cause: OrmError, index: usize) -> CommitError {
        let mut error = CommitError::new(cause.into(), Some(index), Default::default());
        if let Some(limits) = self.remote_limits() {
            let mut origins = std::collections::BTreeMap::new();
            constrain_match_policy(
                &mut None,
                &mut origins,
                limits.policy(),
                "program",
                Some(index),
            );
            let code = error.diagnostic().code();
            annotate_match_limit(&mut error, code.as_str(), limits.policy(), &origins);
        }
        error
    }
    fn prepare_remote(
        &mut self,
        _proxy: &ProxyStaging,
        _offset: u32,
        _bounds: &BoundedAnswerLimits,
    ) -> Result<Vec<StagedPlan>, OrmError> {
        Err(OrmError::Transaction(
            "this staged program cannot run through a proxy".into(),
        ))
    }
    fn resolve_remote(
        &mut self,
        _plans: &mut dyn Iterator<Item = StagedPlan>,
        _answers: &[type_bridge_contract::query_remote::StagedAnswer],
    ) -> Result<(), OrmError> {
        Err(OrmError::Transaction(
            "this staged program cannot resolve proxy answers".into(),
        ))
    }
    fn publish(&mut self);
    fn fail(&self, error: PendingError);
    fn close_if_pending(&self);
}
#[cfg(test)]
struct ProgramSlot<T> {
    state: AnswerState<T>,
    // Only commit's exclusive borrow takes it; the mutex supplies `Sync`.
    program: Mutex<Option<Program<T>>>,
    answer: Option<T>,
}
#[cfg(test)]
impl<T: Send + Sync + 'static> StagedProgram for ProgramSlot<T> {
    fn run<'t>(
        &'t mut self,
        transaction: &'t mut OwnedTransaction,
        limits: BoundedAnswerLimits,
        _reply_budget: &'t mut StagedBudget,
    ) -> BoxFuture<'t, Result<(), OrmError>> {
        let program = self.program.get_mut().unwrap().take();
        Box::pin(async move {
            let program = program
                .ok_or_else(|| OrmError::Transaction("Staged program already ran".into()))?;
            self.answer = Some(program(transaction, limits).await?);
            Ok(())
        })
    }
    fn publish(&mut self) {
        if let Some(answer) = self.answer.take() {
            *self.state.lock().unwrap() = Ok(Arc::new(answer));
        }
    }
    fn fail(&self, error: PendingError) {
        *self.state.lock().unwrap() = Err(error);
    }
    fn close_if_pending(&self) {
        close_if_pending(&self.state);
    }
}

struct MatchProgram {
    state: AnswerState<ValidatedMatchResult>,
    input: Option<(
        crate::error::Result<DescriptorRegistry>,
        Arc<ValidatedMatchRequest>,
    )>,
    prepared: Option<(
        DescriptorRegistry,
        Arc<ValidatedMatchRequest>,
        crate::match_request::plan_adapter::AdaptedMatchRequest,
    )>,
    limits: MatchExecutionLimits,
    capabilities: crate::match_request::CapabilitySet,
    supports_given: bool,
    answer: Option<ValidatedMatchResult>,
}
impl StagedProgram for MatchProgram {
    fn remote_limits(&self) -> Option<&MatchExecutionLimits> {
        Some(&self.limits)
    }
    fn prepare(&mut self, hydration: bool) -> Result<(usize, usize), OrmError> {
        if let Some(deadline) = self.limits.deadline() {
            self.limits.capture_deadline(deadline);
        }
        let (registry, request) = self
            .input
            .take()
            .ok_or_else(|| OrmError::Transaction("staged model program already ran".into()))?;
        let registry = registry?;
        let executor =
            SelectedResultExecutor::new(&registry, self.capabilities.clone(), self.limits.clone());
        let stack = executor.adapt_owned(&request, self.supports_given)?;
        let deferred = if hydration {
            stack.hydration_partitions()
        } else {
            0
        };
        let fixed = stack.plans.len() - deferred;
        self.prepared = Some((registry, request, stack));
        Ok((fixed, deferred))
    }

    fn run<'t>(
        &'t mut self,
        transaction: &'t mut OwnedTransaction,
        bounds: BoundedAnswerLimits,
        reply_budget: &'t mut StagedBudget,
    ) -> BoxFuture<'t, Result<(), OrmError>> {
        let prepared = self.prepared.take();
        Box::pin(async move {
            let (registry, request, stack) = prepared
                .ok_or_else(|| OrmError::Transaction("staged model program already ran".into()))?;
            let limits = self.limits.clone().bounded_by(&bounds);
            self.answer = Some(
                SelectedResultExecutor::new(&registry, self.capabilities.clone(), limits)
                    .execute_adapted_staged(transaction, &request, &stack, reply_budget)
                    .await?,
            );
            Ok(())
        })
    }
    fn prepare_remote(
        &mut self,
        proxy: &ProxyStaging,
        offset: u32,
        _bounds: &BoundedAnswerLimits,
    ) -> Result<Vec<StagedPlan>, OrmError> {
        let (_, _, stack) = self.prepared.as_mut().expect("model program was prepared");
        let policy = self.limits.policy();
        let plans = stack
            .staged_entries(proxy.declared(), policy.bytes, proxy.supports_hydration())
            .and_then(|entries| {
                entries
                    .into_iter()
                    .map(|entry| entry.rebase_result_refs(offset))
                    .collect()
            })
            .map_err(plan_answer_error)?;
        stack.plans.clear();
        Ok(plans)
    }
    fn resolve_remote(
        &mut self,
        plans: &mut dyn Iterator<Item = StagedPlan>,
        answers: &[type_bridge_contract::query_remote::StagedAnswer],
    ) -> Result<(), OrmError> {
        let (registry, request, stack) = self
            .prepared
            .as_mut()
            .ok_or_else(|| OrmError::Transaction("staged model program was not prepared".into()))?;
        SelectedResultExecutor::new(registry, self.capabilities.clone(), self.limits.clone())
            .check_lifecycle_budget()?;
        stack
            .plans
            .extend(plans.take(answers.len()).map(StagedPlan::into_plan));
        let answers = answers
            .iter()
            .zip(&stack.plans)
            .map(|(answer, plan)| PlanAnswer::from_staged(answer, plan))
            .collect::<Result<Vec<_>, _>>()
            .map_err(plan_answer_error)?;
        self.answer = Some(
            crate::match_request::result_validation::validated_match_result_from_plan_stack(
                registry,
                request,
                stack,
                &answers,
                self.limits
                    .policy()
                    .for_adapter_statements(stack.plans.len()),
            )?,
        );
        Ok(())
    }
    fn publish(&mut self) {
        if let Some(answer) = self.answer.take() {
            *self.state.lock().unwrap() = Ok(Arc::new(answer));
        }
    }
    fn fail(&self, error: PendingError) {
        *self.state.lock().unwrap() = Err(error);
    }
    fn close_if_pending(&self) {
        close_if_pending(&self.state);
    }
}

pub(crate) trait SharedPlanSource: Send + Sync {
    fn plans(&self) -> &[QueryPlan];
}
impl<T: AsRef<[QueryPlan]> + Send + Sync> SharedPlanSource for T {
    fn plans(&self) -> &[QueryPlan] {
        self.as_ref()
    }
}
#[derive(Clone)]
pub(crate) enum PlanSource {
    Owned(Arc<QueryPlan>),
    Shared {
        source: Arc<dyn SharedPlanSource>,
        index: usize,
        identity: usize,
    },
}
impl std::fmt::Debug for PlanSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CanonicalPlanSource([REDACTED])")
    }
}
impl PlanSource {
    pub(crate) fn plan(&self) -> Result<&QueryPlan, Diagnostic> {
        match self {
            Self::Owned(plan) => Ok(plan),
            Self::Shared {
                source,
                index,
                identity,
            } => source
                .plans()
                .get(*index)
                .filter(|plan| std::ptr::from_ref(*plan) as usize == *identity)
                .ok_or_else(|| proxy_refusal("shared canonical plan source changed after staging")),
        }
    }
}

/// Where one staged item's answer goes, and how it resolves.
enum Slot {
    Query(AnswerState<QueryResult>),
    Plan {
        state: AnswerState<PlanAnswer>,
        plan: PlanSource,
    },
    Program(Box<dyn StagedProgram>),
}
/// An answer resolved during commit, published only after commit succeeds.
enum Resolved {
    Query(QueryResult),
    Plan {
        answer: Arc<PlanAnswer>,
        wire: Arc<type_bridge_contract::query_remote::StagedAnswer>,
        correlation: Option<Arc<type_bridge_contract::query_plan::BulkCorrelation>>,
    },
    /// The program holds its own answer.
    Program,
}
impl Slot {
    fn fail(&self, error: PendingError) {
        match self {
            Self::Query(state) => *state.lock().unwrap() = Err(error),
            Self::Plan { state, .. } => *state.lock().unwrap() = Err(error),
            Self::Program(program) => program.fail(error),
        }
    }
    fn close_if_pending(&self) {
        match self {
            Self::Query(state) => close_if_pending(state),
            Self::Plan { state, .. } => close_if_pending(state),
            Self::Program(program) => program.close_if_pending(),
        }
    }
    fn resolve(&self, answer: QueryResult) -> Result<Resolved, Diagnostic> {
        match self {
            Self::Query(_) => Ok(Resolved::Query(answer)),
            Self::Plan { plan, .. } => {
                let plan = plan.plan()?;
                let span = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.answer", fingerprint = tracing::field::Empty);
                if !span.is_disabled() {
                    span.record("fingerprint", plan.shape_fingerprint()?.digest().to_hex());
                }
                let _span = span.entered();
                let result = crate::query_plan_exec::resolve_plan_with_wire(plan, answer);
                tracing::debug!(target: "type_bridge.plan", outcome = if result.is_ok() { "ok" } else { "error" }, "plan answer resolved");
                result.map(|resolved| Resolved::Plan {
                    answer: Arc::new(resolved.answer),
                    wire: Arc::new(resolved.wire),
                    correlation: resolved.correlation,
                })
            }
            Self::Program(_) => unreachable!("programs resolve their own answers"),
        }
    }
    fn publish(&mut self, answer: Resolved) {
        match (self, answer) {
            (Self::Query(state), Resolved::Query(answer)) => {
                *state.lock().unwrap() = Ok(Arc::new(answer));
            }
            (
                Self::Plan { state, .. },
                Resolved::Plan {
                    answer,
                    correlation,
                    ..
                },
            ) => {
                let _ = state.correlation.set(correlation);
                *state.lock().unwrap() = Ok(answer);
            }
            (Self::Program(program), Resolved::Program) => program.publish(),
            _ => unreachable!("answers resolve through their own slot"),
        }
    }
}
/// One staged unit: a fixed query, or a program (no query) run on the
/// provider transaction itself.
struct Item {
    query: Option<StagedQuery>,
    /// The validated plan a proxy commit sends instead of `query`.
    remote: Option<StagedPlan>,
    deferred: Option<Box<DeferredPlan>>,
    /// The rows a staged entry's answer must have, proved before commit.
    answer_rows: Option<type_bridge_contract::query_remote::StagedAnswerRows>,
    /// Item, byte and statement ceilings for an authored value step.
    answer_budget: Option<(u64, u64, Option<u32>)>,
    slot: Slot,
}
struct DeferredPlan {
    schema: Arc<type_bridge_contract::schema::DeclaredSchema>,
    source_base: usize,
    local_index: usize,
}
impl Item {
    fn hydration_source(&self) -> Option<usize> {
        let dependency = self.remote.as_ref()?.hydration()?;
        Some(self.deferred.as_ref()?.source_base + dependency.source_plan as usize)
    }
    /// Guaranteed provider calls and deferred hydration entries in this slot.
    fn prepare_statement_counts(
        &mut self,
        index: usize,
        hydration: bool,
    ) -> Result<(usize, usize), CommitError> {
        if self.hydration_source().is_some() {
            return Ok((0, 1));
        }
        match &mut self.slot {
            Slot::Program(program) => program
                .prepare(hydration)
                .map_err(|cause| program.preparation_error(cause, index)),
            Slot::Plan { plan, .. } => {
                let plan = plan.plan().map_err(|cause| {
                    CommitError::new(
                        plan_answer_error(cause).into(),
                        Some(index),
                        Default::default(),
                    )
                })?;
                let (reads, writes) = plan.statement_counts();
                Ok((reads + writes, 0))
            }
            Slot::Query(_) => Ok((
                1 + usize::from(
                    self.query
                        .as_ref()
                        .is_some_and(|query| query.snapshot.is_some()),
                ),
                0,
            )),
        }
    }

    fn writes(&self) -> bool {
        self.query.as_ref().is_some_and(|query| query.writes)
            || self
                .remote
                .as_ref()
                .is_some_and(|entry| entry.plan().writes())
    }
    fn bind_source(
        &mut self,
        answers: &[Resolved],
        options: crate::execution_program::LowerOptions,
    ) -> Result<(), OrmError> {
        let Some(deferred) = &self.deferred else {
            return Ok(());
        };
        let entry = self.remote.as_ref().expect("deferred canonical entry");
        let index = deferred.source_base + entry.result_refs()[0].source_plan as usize;
        let Some(Resolved::Plan { wire, .. }) = answers.get(index) else {
            return Err(result_ref_error(proxy_refusal(
                "result reference source is not a preceding plan answer",
            )));
        };
        let bound = entry
            .bind_source_result(wire, &deferred.schema)
            .map_err(result_ref_error)?;
        let source = PlanSource::Owned(Arc::new(bound));
        let query = crate::query_plan_exec::prepare_statement_with_source(
            source.plan().map_err(result_ref_error)?,
            options,
            true,
            options.given.then_some(&source),
        )
        .map_err(result_ref_error)?;
        let Slot::Plan { plan, .. } = &mut self.slot else {
            unreachable!("deferred item is a plan")
        };
        *plan = source;
        self.query = Some(query);
        Ok(())
    }
    fn failure_context(&self) -> FailureContext {
        self.query
            .as_ref()
            .map(|query| query.failure_context.clone())
            .unwrap_or_default()
    }
}
trait FetchGroupSource: SharedPlanSource {
    fn fetch(&self) -> &crate::match_request::PlanFetchStack;
}
impl<T> FetchGroupSource for T
where
    T: AsRef<[QueryPlan]> + AsRef<crate::match_request::PlanFetchStack> + Send + Sync,
{
    fn fetch(&self) -> &crate::match_request::PlanFetchStack {
        self.as_ref()
    }
}
struct FetchGroup {
    source: Arc<dyn FetchGroupSource>,
    identity: usize,
    registry: Arc<DescriptorRegistry>,
    range: std::ops::Range<usize>,
    limits: crate::QueryExecutionResourceLimits,
    state: AnswerState<crate::match_request::OwnedPlanFetchResult>,
    answer: Option<Arc<crate::match_request::OwnedPlanFetchResult>>,
}
impl FetchGroup {
    fn stack(&self) -> Result<&crate::match_request::PlanFetchStack, Diagnostic> {
        let stack = self.source.fetch();
        if std::ptr::from_ref(stack) as usize != self.identity
            || !std::ptr::eq(stack.plans(), self.source.plans())
        {
            return Err(proxy_refusal(
                "shared model fetch source changed after staging",
            ));
        }
        Ok(stack)
    }
}
/// Queued entries, their fetch groups, and the tightest value step's (item cap, entry index).
#[derive(Default)]
struct Execution(Vec<Item>, Vec<FetchGroup>);
impl Execution {
    fn fail(&self, error: PendingError) {
        for item in &self.0 {
            item.slot.fail(error.clone());
        }
        for group in &self.1 {
            *group.state.lock().unwrap() = Err(error.clone());
        }
    }
    fn prepare_answers(
        &mut self,
        answers: &[Resolved],
        reply: Option<PrepareReply<'_>>,
    ) -> Result<(), (usize, OrmError)> {
        for group in &mut self.1 {
            let evidence = answers[group.range.clone()]
                .iter()
                .map(|answer| {
                    let Resolved::Plan {
                        answer,
                        wire,
                        correlation,
                    } = answer
                    else {
                        unreachable!("fetch groups stage only canonical plans")
                    };
                    (answer, wire, correlation)
                })
                .collect::<Vec<_>>();
            let stack = group
                .stack()
                .map_err(|error| (group.range.start, plan_answer_error(error)))?;
            let proof = stack
                .resolve_group(
                    &group.registry,
                    &evidence
                        .iter()
                        .map(|(answer, _, _)| Arc::clone(answer))
                        .collect::<Vec<_>>(),
                    &evidence
                        .iter()
                        .map(|(_, wire, _)| Arc::clone(wire))
                        .collect::<Vec<_>>(),
                    &evidence
                        .iter()
                        .map(|(_, _, proof)| proof.as_deref())
                        .collect::<Vec<_>>(),
                    stack.execution_limits(group.limits),
                )
                .map_err(|error| (group.range.start, OrmError::from(error)))?;
            group.answer = Some(Arc::new(proof));
        }
        if let Some((_, prepare)) = reply {
            let wire = answers
                .iter()
                .enumerate()
                .map(|(index, answer)| match answer {
                    Resolved::Plan { wire, .. } => Ok(wire.as_ref().clone()),
                    _ => Err((
                        index,
                        OrmError::Transaction("Signed replies require a staged plan stack".into()),
                    )),
                })
                .collect::<Result<_, _>>()?;
            prepare(wire).map_err(|error| (0, result_ref_error(error)))?;
        }
        Ok(())
    }
    fn publish_groups(&mut self) {
        for group in &mut self.1 {
            if let Some(answer) = group.answer.take() {
                *group.state.lock().unwrap() = Ok(answer);
            }
        }
    }
}
impl Drop for Execution {
    fn drop(&mut self) {
        // Also resolves handles when a commit future is cancelled.
        for item in &self.0 {
            item.slot.close_if_pending();
        }
        for group in &self.1 {
            close_if_pending(&group.state);
        }
    }
}

/// Keep a malformed plan answer's structured code in the commit error.
pub(crate) fn plan_answer_error(diagnostic: Diagnostic) -> OrmError {
    MatchError::new(diagnostic.code(), diagnostic.message())
        .at(MatchErrorPathSegment::Result)
        .into()
}

fn result_ref_error(diagnostic: Diagnostic) -> OrmError {
    crate::match_request::selected_result_executor::adapter_match_error(diagnostic).into()
}

/// Race a multi-statement read against the commit's cancellation and deadline.
pub(crate) async fn bounded<T>(
    limits: &BoundedAnswerLimits,
    future: impl std::future::Future<Output = Result<T, OrmError>>,
) -> Result<T, OrmError> {
    let cancelled = || {
        super::backend::provider_evidence_error(
            ErrorCode::PROVIDER_CANCELLED,
            "provider answer processing was cancelled",
        )
    };
    let expired = || {
        super::backend::provider_evidence_error(
            ErrorCode::TRANSACTION_DEADLINE_EXCEEDED,
            "provider transaction deadline expired",
        )
    };
    super::backend::BoundedAnswerReader::new(limits.clone()).check_before_read()?;
    let deadline = async {
        match limits.deadline {
            Some(deadline) => {
                tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
            }
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        biased;
        result = future => result,
        () = limits.cancellation.cancelled() => Err(cancelled()),
        () = deadline => Err(expired()),
    }
}

/// Refusal of work the proxy route cannot carry.
pub(crate) fn proxy_refusal(message: &'static str) -> Diagnostic {
    Diagnostic::new(ErrorCode::STAGED_PROXY_UNSUPPORTED, message)
}

/// Type a signed staged failure like the direct commit would: the released
/// commit codes keep their certainty and the provider code (`STC2`) its
/// typed failure; any other code stays a transaction failure under its code.
fn constrain_match_policy(
    current: &mut Option<crate::QueryExecutionResourceLimits>,
    origins: &mut std::collections::BTreeMap<&'static str, (&'static str, Option<usize>)>,
    candidate: crate::QueryExecutionResourceLimits,
    scope: &'static str,
    program: Option<usize>,
) {
    let previous = *current;
    let next = previous.map_or(candidate, |policy| policy.constrained_by(candidate));
    for field in type_bridge_contract::limits::ANSWER_LIMIT_FIELDS {
        let changed = previous.is_none_or(|policy| {
            if field.name == "statements" {
                policy.statements != next.statements
            } else {
                policy.get(field.name) != next.get(field.name)
            }
        });
        if changed {
            origins.insert(field.name, (scope, program));
        }
    }
    *current = Some(next);
}

fn annotate_match_limit(
    error: &mut CommitError,
    code: &str,
    policy: crate::QueryExecutionResourceLimits,
    origins: &std::collections::BTreeMap<&'static str, (&'static str, Option<usize>)>,
) {
    use type_bridge_contract::sdk_diagnostic::{
        SdkDiagnosticDetailValue, SdkDiagnosticName, SdkQueryDiagnosticIdentity,
    };
    let Some((limit, maximum, source)) =
        policy.refusal_details(crate::query_execution_limits::AnswerTransport::Proxy, code)
    else {
        return;
    };
    let Some((scope, program)) = origins.get(limit) else {
        return;
    };
    let mut diagnostic = error.diagnostic();
    for (name, value) in [
        (
            "limit",
            SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new(limit).expect("static limit"),
            ),
        ),
        ("maximum", SdkDiagnosticDetailValue::Count(maximum)),
        (
            "source",
            SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new(source).expect("static source"),
            ),
        ),
        (
            "limit_scope",
            SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new(*scope).expect("static scope"),
            ),
        ),
    ] {
        if let Ok(next) = diagnostic
            .clone()
            .try_with_detail(SdkDiagnosticName::new(name).expect("static detail"), value)
        {
            diagnostic = next;
        }
    }
    if let Some(index) = program
        && let Ok(next) = diagnostic.clone().try_with_detail(
            SdkDiagnosticName::new("program_index").expect("static detail"),
            SdkDiagnosticDetailValue::Count(*index as u64),
        )
    {
        diagnostic = next;
    }
    error.remote = Some(Box::new(diagnostic));
}

pub(crate) fn proxy_failure(projection: &SdkDiagnosticProjection) -> CommitError {
    let json = projection.host_json().unwrap_or_default();
    // The server signs `commit_outcome_unknown` for anything that may have
    // committed, so every other signed failure applied nothing.
    let unknown = projection.code() == "commit_outcome_unknown";
    let definite = !unknown;
    let error = ClassifiedCommitError::Driver {
        certainty: if definite {
            crate::error::CommitFailureCertainty::DefinitelyAborted
        } else {
            crate::error::CommitFailureCertainty::Unknown
        },
        // Driver errors are public through CommitError::Display, too.
        message: match projection.code() {
            "commit_outcome_unknown" => "The server could not establish the staged commit outcome",
            "commit_definitely_aborted" => "The server aborted the staged transaction",
            _ => "The server refused the staged transaction",
        }
        .to_owned(),
    };
    let op_index = json
        .get("path")
        .and_then(serde_json::Value::as_array)
        .and_then(|path| path.iter().find_map(serde_json::Value::as_u64))
        .and_then(|index| usize::try_from(index).ok());
    let mut commit = CommitError::new(error, op_index, Default::default());
    if !unknown && projection.code() != "commit_definitely_aborted" {
        if let Ok(diagnostic) = projection.to_query_diagnostic() {
            commit.failure = diagnostic.failure().cloned().map(Box::new);
            commit.remote = Some(Box::new(diagnostic));
            return commit;
        }
        commit.remote = SdkExecutionDiagnostic::from_remote_code(projection.code()).map(Box::new);
    }
    // The signed details carry the failure the server classified, so a
    // refusal is typed exactly as the direct commit would be; the refusal
    // keeps its own code and category.
    if let Some(failure) = projection.failure() {
        if let Some(remote) = commit.remote.take() {
            commit.remote = Some(Box::new(remote.with_failure(&failure, Default::default())));
        }
        commit.failure = Some(Box::new(failure));
    }
    commit
}

fn provider_consumed() -> OrmError {
    OrmError::Transaction("Staged program consumed the provider transaction".into())
}

type PrepareReply<'a> = (
    &'a str,
    &'a mut (dyn FnMut(Vec<StagedAnswer>) -> Result<(), Diagnostic> + Send),
);

/// A reusable logical transaction. Each commit is one atomic provider transaction.
/// Nothing opens until commit; drop discards staged work without committing.
pub struct Transaction {
    backend: Backend,
    options: TransactionOptions,
    stack: Execution,
    empty: Vec<(AnswerState<PlanAnswer>, Arc<PlanAnswer>)>,
    hydration_provider_bytes: u64,
    hydration_read_statements: Option<u32>,
    closed: bool,
}
enum Backend {
    Local(super::Database),
    Proxy(Arc<ProxyStaging>),
}
impl std::fmt::Debug for Transaction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Transaction")
            .field("kind", &self.options.kind)
            .field("staged_queries", &self.stack.0.len())
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}
impl Transaction {
    pub(crate) fn new(database: super::Database, options: TransactionOptions) -> Self {
        Self::with_backend(Backend::Local(database), options)
    }
    /// A transaction whose commit is one signed `query-remote/v3` exchange.
    pub(crate) fn new_proxy(proxy: ProxyStaging, options: TransactionOptions) -> Self {
        Self::with_backend(Backend::Proxy(Arc::new(proxy)), options)
    }
    /// A transaction over a caller-owned proxy exchange: `exchange` sends
    /// the exact request bytes to `/v3/staged` and returns the exact reply
    /// bytes; `staged_advertisement` is the `/v3/capabilities` body and
    /// `declared` the schema the plans validate under.
    ///
    /// Only [`Self::stage_plan`] stages on it. Each [`Self::commit`] sends
    /// one envelope with a fresh nonce; a commit whose reply is lost has an
    /// unknown outcome, and the caller checks the database.
    ///
    /// # Errors
    ///
    /// Returns the decode failure of the advertisement.
    pub fn over_proxy(
        declared: type_bridge_contract::schema::DeclaredSchema,
        staged_advertisement: &[u8],
        exchange: super::StagedExchangeFn,
        options: TransactionOptions,
    ) -> Result<Self, Diagnostic> {
        let limits = crate::query_execution_limits::QueryExecutionResourceLimits::default();
        let proxy =
            ProxyStaging::new(None, Some(exchange), staged_advertisement, declared, limits)?;
        Ok(Self::new_proxy(proxy, options))
    }
    fn with_backend(backend: Backend, mut options: TransactionOptions) -> Self {
        if let Some(deadline) = options.answer_limits.answer.deadline.take() {
            let timeout = deadline.saturating_duration_since(Instant::now());
            options.answer_timeout = Some(
                options
                    .answer_timeout
                    .map_or(timeout, |existing| existing.min(timeout)),
            );
        }
        Self {
            backend,
            options,
            stack: Execution::default(),
            empty: Vec::new(),
            hydration_provider_bytes: crate::QueryExecutionResourceLimits::default().bytes,
            hydration_read_statements: None,
            closed: false,
        }
    }
    /// Set the receiving executor's ceilings for result-dependent hydration.
    /// Static read statements also consume the transaction's read budget.
    #[doc(hidden)]
    pub fn set_hydration_limits(&mut self, provider_bytes: u64, read_statements: u32) {
        self.hydration_provider_bytes = provider_bytes;
        self.hydration_read_statements = Some(read_statements);
    }

    fn local(&self) -> Result<&Arc<dyn DriverBackend>, PendingError> {
        match &self.backend {
            Backend::Local(db) => Ok(&db.backend),
            Backend::Proxy(_) => Err(PendingError::InvalidPlan(Box::new(proxy_refusal(
                "only plans stage on a proxy transaction",
            )))),
        }
    }
    /// Queue one query without opening a provider transaction.
    ///
    /// A proxy transaction refuses raw queries: only plans travel.
    pub fn stage(&mut self, query: StagedQuery) -> Result<Pending<QueryResult>, PendingError> {
        self.admit(query.writes)?;
        self.local()?;
        let state = Arc::new(PendingState::new());
        self.stack.0.push(Item {
            answer_budget: None,
            query: Some(query),
            remote: None,
            deferred: None,
            answer_rows: None,
            slot: Slot::Query(Arc::clone(&state)),
        });
        Ok(Pending { state })
    }
    /// Queue one validated `query-plan/v3` program as one provider query.
    ///
    /// The plan lowers now, so an unrepresentable plan fails here and stages
    /// nothing. Its answer resolves at commit from the pipeline's own answer
    /// stream: `Matched` counts the rows a write produced, `Rows` carries
    /// the projection appended to the same pipeline. A plan that writes
    /// makes an inferred kind `Write`.
    ///
    /// A `Schema` transaction refuses plans; the schema transaction stays
    /// in eager mode.
    pub fn stage_plan(&mut self, plan: &QueryPlan) -> Result<Pending<PlanAnswer>, PendingError> {
        self.stage_plan_source(PlanSource::Owned(Arc::new(plan.clone())))
    }

    /// Stage one step statement with the same answer constraints on every chunk.
    pub(crate) fn stage_plan_rows(
        &mut self,
        plans: &[QueryPlan],
        rows: Option<StagedAnswerRows>,
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<Vec<Pending<PlanAnswer>>, PendingError> {
        self.stage_plan_group(plans.len(), false, |tx, index| {
            let slot = tx.stack.0.len();
            let pending = tx.stage_plan(&plans[index])?;
            tx.require_rows(slot, slot, rows)?;
            tx.stack.0[slot].answer_budget = Some((limits.items, limits.bytes, limits.statements));
            Ok(pending)
        })
    }

    /// Retain one chunk of a shared canonical plan source without copying it.
    ///
    /// The source can be one plan or a generated plan batch implementing
    /// `AsRef<[QueryPlan]>`; erasing its type retains the same Arc allocation.
    pub fn stage_shared_plan<T>(
        &mut self,
        source: Arc<T>,
        index: usize,
    ) -> Result<Pending<PlanAnswer>, PendingError>
    where
        T: AsRef<[QueryPlan]> + Send + Sync + 'static,
    {
        let identity = source
            .as_ref()
            .as_ref()
            .get(index)
            .map(|plan| std::ptr::from_ref(plan) as usize)
            .ok_or_else(|| {
                PendingError::InvalidPlan(Box::new(proxy_refusal(
                    "shared plan chunk index is outside its canonical source",
                )))
            })?;
        self.stage_plan_source(PlanSource::Shared {
            source,
            index,
            identity,
        })
    }

    /// Stage a complete model projection on the existing canonical plan path.
    ///
    /// Direct and borrowed targets resolve the proof before provider commit;
    /// proof failure rolls back prior writes. A proxy resolves after its verified
    /// atomic reply; proof failure leaves every pending outcome unknown.
    /// The source retains its original Arc allocation and must expose the stack's
    /// exact plan slice through both AsRef implementations.
    pub fn stage_plan_fetch<T>(
        &mut self,
        source: Arc<T>,
        registry: Arc<DescriptorRegistry>,
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<Pending<crate::match_request::OwnedPlanFetchResult>, PendingError>
    where
        T: AsRef<[QueryPlan]> + AsRef<crate::match_request::PlanFetchStack> + Send + Sync + 'static,
    {
        let stack = <T as AsRef<crate::match_request::PlanFetchStack>>::as_ref(source.as_ref());
        let plans = <T as AsRef<[QueryPlan]>>::as_ref(source.as_ref());
        if !std::ptr::eq(plans, stack.plans()) {
            return Err(PendingError::InvalidPlan(Box::new(proxy_refusal(
                "fetch group must retain its canonical plan slice",
            ))));
        }
        self.admit(stack.writes())?;
        self.admit_typed()?;
        let execution_limits = stack.execution_limits(limits);
        let identity = std::ptr::from_ref(stack) as usize;
        let start = self.stack.0.len();
        // A selected-once stack hydrates its columns by literal IID; a proxy
        // without hydration runs a read's plans as they are, but nothing
        // else reads a write's things back.
        let hydration = match stack.hydration_entries() {
            Some(_) if !self.stages_hydration() => {
                if stack.writes() {
                    return Err(PendingError::InvalidPlan(Box::new(proxy_refusal(
                        "a write's model columns hydrate by IID, which the proxy does not advertise",
                    ))));
                }
                None
            }
            entries => entries,
        };
        // Reserve only guaranteed calls. A deferred column costs one
        // statement per nonempty chunk, including zero for a missing row.
        let need = plans
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                hydration
                    .as_ref()
                    .is_none_or(|(entries, _)| entries[*index].hydration().is_none())
            })
            .map(|(_, plan)| {
                let (read, write) = plan.statement_counts();
                read + write
            })
            .sum::<usize>();
        if need > execution_limits.statement_limit() as usize {
            return Err(PendingError::InvalidPlan(Box::new(
                type_bridge_contract::execution_limits::diagnostic(
                    type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
                    type_bridge_contract::execution_limits::scope::MODEL_FETCH_GROUP,
                    need as u64,
                    u64::from(execution_limits.statement_limit()),
                ),
            )));
        }
        for index in 0..plans.len() {
            let staged = match &hydration {
                Some((entries, schema)) if entries[index].hydration().is_some() => {
                    let mut entry = entries[index].clone();
                    entry.constrain_hydration_bytes(execution_limits.bytes);
                    self.stage_deferred_plan(entry, Arc::clone(schema), start, index)
                }
                _ => self.stage_shared_plan(Arc::clone(&source), index),
            };
            if let Err(error) = staged {
                self.stack.0.truncate(start);
                return Err(error);
            }
        }
        self.require_rows(start, start + stack.selection.unwrap_or(0), stack.rows)?;
        let state = Arc::new(PendingState::new());
        self.stack.1.push(FetchGroup {
            source,
            identity,
            registry,
            range: start..self.stack.0.len(),
            limits,
            state: Arc::clone(&state),
            answer: None,
        });
        Ok(Pending { state })
    }

    // Apply the same check while each route can still roll back preceding writes.
    fn require_rows(
        &mut self,
        start: usize,
        row_plan: usize,
        rows: Option<StagedAnswerRows>,
    ) -> Result<(), PendingError> {
        if let Some(rows) = rows {
            self.stack.0[row_plan].answer_rows = Some(rows);
            if let Some(entry) = self.stack.0[row_plan].remote.take() {
                match entry.with_answer_rows(rows) {
                    Ok(entry) => self.stack.0[row_plan].remote = Some(entry),
                    Err(error) => {
                        self.stack.0.truncate(start);
                        return Err(PendingError::InvalidPlan(Box::new(error)));
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether a fetch group's literal-IID hydrations stage as such: always
    /// on a direct target, over a proxy when it advertises hydration.
    /// The lint levels statements staged here run under.
    #[must_use]
    pub fn lints(&self) -> &type_bridge_contract::query_plan::lint::LintLevels {
        self.options
            .lints
            .as_deref()
            .unwrap_or(&type_bridge_contract::query_plan::lint::DEFAULT_LINT_LEVELS)
    }

    /// The query limits this transaction's connection was given, which
    /// bound the step statements staged here; `None` leaves them the
    /// released defaults. A proxy's own ceiling is checked at commit.
    #[doc(hidden)]
    #[must_use]
    pub fn given_query_limits(&self) -> Option<type_bridge_contract::limits::QueryLimits> {
        match &self.backend {
            Backend::Local(database) => database.given_query_limits(),
            Backend::Proxy(proxy) => proxy.given_query_limits(),
        }
    }

    pub(crate) fn stages_hydration(&self) -> bool {
        match &self.backend {
            Backend::Proxy(proxy) => proxy.supports_hydration(),
            Backend::Local(_) => true,
        }
    }

    fn stage_plan_source(
        &mut self,
        source: PlanSource,
    ) -> Result<Pending<PlanAnswer>, PendingError> {
        self.stage_plan_source_with_entry(source, None)
    }

    fn stage_plan_source_with_entry(
        &mut self,
        source: PlanSource,
        remote_entry: Option<StagedPlan>,
    ) -> Result<Pending<PlanAnswer>, PendingError> {
        let plan = source
            .plan()
            .map_err(|d| PendingError::InvalidPlan(Box::new(d)))?;
        let _performance = tracing::info_span!("tb.orm.plan").entered();
        let stage = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.stage", fingerprint = tracing::field::Empty, writes = plan.writes(), stages = plan.pipeline().len(), outcome = "refused");
        if !stage.is_disabled() {
            let fingerprint = plan
                .shape_fingerprint()
                .map_err(|d| PendingError::InvalidPlan(Box::new(d)))?
                .digest()
                .to_hex();
            stage.record("fingerprint", &fingerprint);
        }
        let _stage = stage.entered();
        self.admit(plan.writes())?;
        self.admit_typed()?;
        let invalid = |diagnostic| PendingError::InvalidPlan(Box::new(diagnostic));
        crate::execution_program::apply_lints(plan.lints(), self.lints()).map_err(invalid)?;
        let answer_rows = remote_entry.as_ref().and_then(StagedPlan::answer_rows);
        let (query, remote) = match &self.backend {
            Backend::Local(db) => {
                crate::query_plan_exec::check_provider(plan, db.server_version())
                    .map_err(invalid)?;
                let options = db.lower_options();
                // Local staged plans retain their explicit source even when
                // the provider cannot send rows. Remote entries may inline.
                let query = if remote_entry.is_some() && !options.given {
                    crate::query_plan_exec::prepare_statement(plan, options, true)
                } else {
                    crate::query_plan_exec::staged_query_with_source(&source, options)
                };
                (Some(query.map_err(invalid)?), None)
            }
            Backend::Proxy(proxy) => {
                let entry = match remote_entry {
                    Some(entry) => entry,
                    None => StagedPlan::new(
                        plan,
                        plan.given_rows().unwrap_or_default().to_vec(),
                        proxy.declared(),
                    )
                    .map_err(invalid)?,
                };
                #[cfg(type_bridge_test_plan_capture)]
                crate::debug::plan_capture::record(plan, None);
                (None, Some(entry))
            }
        };
        let state = Arc::new(PendingState::new());
        self.stack.0.push(Item {
            answer_budget: None,
            query,
            remote,
            deferred: None,
            answer_rows,
            slot: Slot::Plan {
                state: Arc::clone(&state),
                plan: source,
            },
        });
        tracing::Span::current().record("outcome", "ok");
        Ok(Pending { state })
    }

    /// Queue an authored static stack, including block-local IID dependencies.
    ///
    /// All graph and provider admission checks finish before anything opens.
    /// Source indexes are relative to this block; proxy framing rebases them
    /// when earlier staged operations expand to several wire plans. Referenced
    /// values bind inside the transaction, and answers publish only on commit.
    pub fn stage_plan_stack(
        &mut self,
        entries: Vec<StagedPlan>,
        schema: Arc<type_bridge_contract::schema::DeclaredSchema>,
    ) -> Result<Vec<Pending<PlanAnswer>>, PendingError> {
        self.admit(false)?;
        self.admit_typed()?;
        type_bridge_contract::query_remote::validate_staged_result_refs(&entries, &schema)
            .map_err(|error| PendingError::InvalidPlan(Box::new(error)))?;
        let start = self.stack.0.len();
        let mut pending = Vec::with_capacity(entries.len());
        for (local_index, entry) in entries.into_iter().enumerate() {
            let staged = if entry.result_refs().is_empty() && entry.hydration().is_none() {
                entry
                    .bound_plan(&schema)
                    .map_err(|error| PendingError::InvalidPlan(Box::new(error)))
                    .and_then(|plan| {
                        self.stage_plan_source_with_entry(
                            PlanSource::Owned(Arc::new(plan)),
                            Some(entry),
                        )
                    })
            } else {
                self.stage_deferred_plan(entry, Arc::clone(&schema), start, local_index)
            };
            match staged {
                Ok(answer) => pending.push(answer),
                Err(error) => {
                    self.stack.0.truncate(start);
                    return Err(error);
                }
            }
        }
        Ok(pending)
    }

    fn stage_deferred_plan(
        &mut self,
        entry: StagedPlan,
        schema: Arc<type_bridge_contract::schema::DeclaredSchema>,
        source_base: usize,
        local_index: usize,
    ) -> Result<Pending<PlanAnswer>, PendingError> {
        self.admit(entry.plan().writes())?;
        self.admit_typed()?;
        crate::execution_program::apply_lints(entry.plan().lints(), self.lints())
            .map_err(|error| PendingError::InvalidPlan(Box::new(error)))?;
        if let Backend::Local(backend) = &self.backend {
            crate::query_plan_exec::check_provider(entry.plan(), backend.server_version())
                .map_err(|error| PendingError::InvalidPlan(Box::new(error)))?;
        }
        let state = Arc::new(PendingState::new());
        let plan = PlanSource::Owned(Arc::new(entry.plan().clone()));
        self.stack.0.push(Item {
            answer_budget: None,
            query: None,
            answer_rows: entry.answer_rows(),
            remote: Some(entry),
            deferred: Some(Box::new(DeferredPlan {
                schema,
                source_base,
                local_index,
            })),
            slot: Slot::Plan {
                state: Arc::clone(&state),
                plan,
            },
        });
        Ok(Pending { state })
    }

    /// Stage one authored call's plans atomically. An empty bulk uses a local
    /// result barrier, with no provider query or proxy request. The source Arc
    /// is retained directly; empty_documents selects the empty bulk answer kind.
    pub fn stage_plans<T>(
        &mut self,
        source: Arc<T>,
        empty_documents: bool,
    ) -> Result<Vec<Pending<PlanAnswer>>, PendingError>
    where
        T: AsRef<[QueryPlan]> + Send + Sync + 'static,
    {
        self.stage_plan_group(
            source.as_ref().as_ref().len(),
            empty_documents,
            |tx, index| tx.stage_shared_plan(Arc::clone(&source), index),
        )
    }

    // A split write is one admission unit. Even a zero-row write needs
    // write permission and must wait for its transaction's outcome.
    fn stage_plan_group(
        &mut self,
        count: usize,
        empty_documents: bool,
        mut stage: impl FnMut(&mut Self, usize) -> Result<Pending<PlanAnswer>, PendingError>,
    ) -> Result<Vec<Pending<PlanAnswer>>, PendingError> {
        if count == 0 {
            self.admit(true)?;
            self.admit_typed()?;
            let state = Arc::new(PendingState::new());
            self.empty.push((
                Arc::clone(&state),
                Arc::new(if empty_documents {
                    PlanAnswer::Documents(vec![])
                } else {
                    PlanAnswer::Matched(0)
                }),
            ));
            return Ok(vec![Pending { state }]);
        }
        let start = self.stack.0.len();
        let mut pending = Vec::with_capacity(count);
        for index in 0..count {
            match stage(self, index) {
                Ok(answer) => pending.push(answer),
                Err(error) => {
                    self.stack.0.truncate(start);
                    return Err(error);
                }
            }
        }
        Ok(pending)
    }
    /// Queue one validated selected-row read, run at commit on the commit's
    /// provider transaction.
    ///
    /// A `Write` transaction allows it: commit is the only executor, so
    /// no mutation can interleave a paged read's selection, total and
    /// rematch, and the answer resolves only after the commit succeeds.
    /// It sees the writes staged before it. A `Schema` transaction refuses
    /// it. Execution failures abort the commit and keep their typed
    /// [`OrmError`] in [`CommitError::error`].
    pub fn stage_match(
        &mut self,
        registry: &DescriptorRegistry,
        validated: ValidatedMatchRequest,
    ) -> Result<Pending<ValidatedMatchResult>, PendingError> {
        self.stage_match_with_limits(registry, validated, MatchExecutionLimits::default())
    }
    /// [`Self::stage_match`] with caller-tightened limits.
    pub fn stage_match_with_limits(
        &mut self,
        registry: &DescriptorRegistry,
        validated: ValidatedMatchRequest,
        limits: MatchExecutionLimits,
    ) -> Result<Pending<ValidatedMatchResult>, PendingError> {
        self.stage_shared_match_with_limits(registry, Arc::new(validated), limits)
    }

    /// Queue a typed read while sharing its immutable request proof with the
    /// result decoder. The request is not rebuilt or revalidated in a binding.
    pub fn stage_shared_match_with_limits(
        &mut self,
        registry: &DescriptorRegistry,
        validated: Arc<ValidatedMatchRequest>,
        limits: MatchExecutionLimits,
    ) -> Result<Pending<ValidatedMatchResult>, PendingError> {
        self.admit(false)?;
        self.admit_typed()?;
        let (capabilities, supports_given) = match &self.backend {
            Backend::Local(db) => (db.backend.match_capabilities(), db.supports_given_stage()),
            Backend::Proxy(_) => (
                crate::match_request::Capability::ALL.into_iter().collect(),
                true,
            ),
        };
        let state = Arc::new(PendingState::new());
        self.stack.0.push(Item {
            answer_budget: None,
            query: None,
            remote: None,
            deferred: None,
            answer_rows: None,
            slot: Slot::Program(Box::new(MatchProgram {
                state: Arc::clone(&state),
                input: Some((registry.owned_registry_snapshot(), validated)),
                prepared: None,
                limits,
                capabilities,
                supports_given,
                answer: None,
            })),
        });
        Ok(Pending { state })
    }

    /// Queue one crate-private read program.
    #[cfg(test)]
    pub(crate) fn stage_program<T: Send + Sync + 'static>(
        &mut self,
        program: Program<T>,
    ) -> Result<Pending<T>, PendingError> {
        self.admit(false)?;
        self.admit_typed()?;
        let state = Arc::new(PendingState::new());
        self.stack.0.push(Item {
            answer_budget: None,
            query: None,
            remote: None,
            deferred: None,
            answer_rows: None,
            slot: Slot::Program(Box::new(ProgramSlot {
                state: Arc::clone(&state),
                program: Mutex::new(Some(program)),
                answer: None,
            })),
        });
        Ok(Pending { state })
    }
    /// Refuse typed work in an explicit `Schema` transaction, reusing the
    /// released borrowed-target code.
    fn admit_typed(&self) -> Result<(), PendingError> {
        if self.options.kind == Some(TransactionKind::Schema) {
            return Err(PendingError::NotAllowedInKind(Box::new(Diagnostic::new(
                ErrorCode::BORROWED_TARGET_NOT_READ_ONLY,
                "typed reads and plans cannot be staged in a schema transaction",
            ))));
        }
        Ok(())
    }
    fn admit(&self, writes: bool) -> Result<(), PendingError> {
        if self.closed {
            return Err(PendingError::Closed);
        }
        if writes && self.options.kind == Some(TransactionKind::Read) {
            return Err(PendingError::ReadOnly);
        }
        Ok(())
    }
    /// Fire queued queries in order and expose their answers after success only.
    pub async fn commit(&mut self) -> Result<(), CommitError> {
        self.commit_with_deadline(crate::QueryExecutionDeadline::from_timeout(
            crate::QueryTimeout::NONE,
        ))
        .await
    }

    /// Commit within an already-running call's absolute deadline.
    ///
    /// Time spent preparing or staging after that deadline was captured counts
    /// against the same call. The given deadline can tighten the transaction's
    /// configured timeout but cannot extend it. A dispatched provider commit
    /// always runs to its actual outcome.
    pub async fn commit_with_deadline(
        &mut self,
        deadline: crate::QueryExecutionDeadline,
    ) -> Result<(), CommitError> {
        self.commit_controlled(deadline, None, None).await
    }

    /// Prepare a staged server's signed success from the resolved local plans
    /// while its write can still roll back. Deliver the bytes only after commit.
    pub async fn commit_preparing_reply(
        &mut self,
        deadline: crate::QueryExecutionDeadline,
        request: &StagedRequest,
        mut build: impl FnMut(Vec<StagedAnswer>) -> Result<Vec<u8>, Diagnostic> + Send,
    ) -> Result<Vec<u8>, CommitError> {
        self.local().map_err(CommitError::lifecycle)?;
        let mut bytes = Vec::new();
        let mut prepare = |answers| {
            bytes = build(answers)?;
            Ok(())
        };
        self.commit_controlled(deadline, None, Some((request.nonce(), &mut prepare)))
            .await?;
        Ok(bytes)
    }

    /// Commit a staged stack with its caller's answer policy and cancellation.
    /// A dispatched write without a verified reply retains its unknown outcome.
    #[doc(hidden)]
    pub async fn commit_with_policy(
        &mut self,
        deadline: crate::QueryExecutionDeadline,
        limits: &MatchExecutionLimits,
    ) -> Result<(), CommitError> {
        self.commit_controlled(deadline, Some(limits), None).await
    }

    async fn commit_controlled(
        &mut self,
        deadline: crate::QueryExecutionDeadline,
        limits: Option<&MatchExecutionLimits>,
        reply: Option<PrepareReply<'_>>,
    ) -> Result<(), CommitError> {
        use tracing::Instrument;
        let deadline = self.commit_deadline(deadline)?;
        let span = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.commit", plans = self.stack.0.len(), nonce = tracing::field::Empty, outcome = tracing::field::Empty);
        let collect = self.options.collect_phase_timestamps
            || limits.is_some_and(|limits| limits.policy().collect_phase_timestamps)
            || self.stack.0.iter().any(|item| match &item.slot {
                Slot::Program(program) => program
                    .remote_limits()
                    .is_some_and(|limits| limits.policy().collect_phase_timestamps),
                _ => false,
            });
        let (mut result, phases) = crate::execution_phases::observe_result(
            deadline.started(),
            collect,
            self.commit_inner(deadline, limits, reply),
        )
        .instrument(span.clone())
        .await;
        if let (Err(error), Some(phases)) = (&mut result, phases) {
            let original = error.diagnostic();
            let diagnostic = phases.diagnostic(original.clone());
            if diagnostic != original {
                error.remote = Some(Box::new(diagnostic));
            }
        }
        span.record("outcome", if result.is_ok() { "ok" } else { "error" });
        result
    }

    async fn commit_inner(
        &mut self,
        deadline: crate::QueryExecutionDeadline,
        limits: Option<&MatchExecutionLimits>,
        reply: Option<PrepareReply<'_>>,
    ) -> Result<(), CommitError> {
        let empty = std::mem::take(&mut self.empty);
        let result = self.commit_work(deadline, limits, reply).await;
        for (state, answer) in empty {
            *state.lock().unwrap() = match &result {
                Ok(()) => Ok(answer),
                Err(error) => Err(error.pending()),
            };
        }
        result
    }

    async fn commit_work(
        &mut self,
        deadline: crate::QueryExecutionDeadline,
        limits: Option<&MatchExecutionLimits>,
        reply: Option<PrepareReply<'_>>,
    ) -> Result<(), CommitError> {
        if self.closed {
            return Err(CommitError::lifecycle(PendingError::Closed));
        }
        let mut execution = std::mem::take(&mut self.stack);
        if execution.0.is_empty() {
            match execution.prepare_answers(&[], reply) {
                Ok(()) => {
                    execution.publish_groups();
                    return Ok(());
                }
                Err((index, error)) => {
                    let error = CommitError::new(error.into(), Some(index), Default::default());
                    execution.fail(error.pending());
                    return Err(error);
                }
            }
        }
        for (index, item) in execution.0.iter().enumerate() {
            if let Slot::Plan { plan, .. } = &item.slot
                && let Err(diagnostic) = plan.plan()
            {
                let error = CommitError::new(
                    plan_answer_error(diagnostic).into(),
                    Some(index),
                    Default::default(),
                );
                execution.fail(error.pending());
                return Err(error);
            }
        }
        for group in &execution.1 {
            if let Err(diagnostic) = group.stack() {
                let error = CommitError::new(
                    plan_answer_error(diagnostic).into(),
                    Some(group.range.start),
                    Default::default(),
                );
                execution.fail(error.pending());
                return Err(error);
            }
        }
        let timeout = deadline.instant().map(|instant| {
            instant.saturating_duration_since(tokio::time::Instant::now().into_std())
        });
        let mut policy = None;
        let mut origins = std::collections::BTreeMap::new();
        let programs = execution.0.iter().enumerate().filter_map(|(index, item)| {
            let Slot::Program(program) = &item.slot else {
                return None;
            };
            Some((index, program.remote_limits()?.policy()))
        });
        for (index, candidate) in limits
            .into_iter()
            .map(|limits| (0, limits.policy()))
            .chain(
                execution
                    .1
                    .iter()
                    .map(|group| (group.range.start, group.limits)),
            )
            .chain(programs)
        {
            constrain_match_policy(&mut policy, &mut origins, candidate, "program", Some(index));
        }
        // Plain plans share the transaction's item, byte and statement ceilings.
        let model_policy = policy.is_some();
        let connection = match &self.backend {
            Backend::Local(db) => db.answer_limits(),
            Backend::Proxy(proxy) => match proxy.match_limits() {
                Ok(connection) => Some(connection),
                Err(diagnostic) => {
                    let pending = PendingError::InvalidPlan(Box::new(diagnostic));
                    execution.fail(pending.clone());
                    return Err(CommitError::lifecycle(pending));
                }
            },
        };
        if let Some(connection) = connection {
            constrain_match_policy(&mut policy, &mut origins, connection, "connection", None);
        }
        let bounds = &self.options.answer_limits;
        let transaction = crate::QueryExecutionResourceLimits {
            collect_phase_timestamps: false,
            timeout_milliseconds: timeout.map_or(crate::QueryTimeout::NONE, |value| {
                crate::QueryTimeout::from_milliseconds(
                    u64::try_from(value.as_millis()).unwrap_or(u64::MAX),
                )
            }),
            items: bounds.answer.max_items,
            bytes: bounds.answer.max_bytes,
            graph_nodes: bounds.max_graph_nodes,
            attribute_values: bounds.max_attribute_values,
            collection_members: bounds.max_collection_members,
            role_players: bounds.max_role_players,
            statements: None,
        };
        constrain_match_policy(&mut policy, &mut origins, transaction, "transaction", None);

        for (index, item) in execution.0.iter().enumerate() {
            if let Some((items, bytes, statements)) = item.answer_budget {
                let candidate = crate::QueryExecutionResourceLimits {
                    items,
                    bytes,
                    statements,
                    ..transaction
                };
                constrain_match_policy(
                    &mut policy,
                    &mut origins,
                    candidate,
                    "program",
                    Some(index),
                );
            }
        }
        let effective = policy.expect("the transaction supplies its answer limits");
        if effective.items == 0 || effective.bytes == 0 {
            let code = ErrorCode::QUERY_REMOTE_LIMITS;
            let error = CommitError::staging(PendingError::InvalidPlan(Box::new(Diagnostic::new(
                code,
                code.message(),
            ))));
            execution.fail(error.pending());
            return Err(error);
        }
        // Only fixed statements are known before opening the transaction.
        // Local slots retain their plans even when no proxy entry is present.
        let hydration = self.stages_hydration();
        let mut need = 0;
        let mut deferred = 0;
        for (index, item) in execution.0.iter_mut().enumerate() {
            match item.prepare_statement_counts(index, hydration) {
                Ok((fixed, partitions)) => {
                    need += fixed;
                    deferred += partitions;
                }
                Err(error) => {
                    execution.fail(error.pending());
                    return Err(error);
                }
            }
        }
        if let Some(cap) = effective.statements
            && need > cap as usize
        {
            let code = ErrorCode::STATEMENT_COUNT_LIMIT;
            let cause = MatchError::new(code, "Statement count limit exceeded").measurement(
                type_bridge_contract::execution_limits::scope::STAGED_MODEL_STACK,
                need as u64,
                u64::from(cap),
            );
            let mut error =
                CommitError::new(OrmError::from(cause).into(), None, Default::default());
            annotate_match_limit(&mut error, code.as_str(), effective, &origins);
            execution.fail(error.pending());
            return Err(error);
        }
        let policy = (model_policy || effective.statements.is_some())
            .then(|| effective.for_read_program(need, deferred));
        let database = match &self.backend {
            Backend::Local(db) => db,
            Backend::Proxy(proxy) => {
                return self
                    .commit_proxy(
                        Arc::clone(proxy),
                        execution,
                        deadline,
                        limits,
                        policy.as_ref().unwrap_or(&effective),
                        policy.is_some(),
                        &origins,
                    )
                    .await;
            }
        };
        let kind = self.options.kind.unwrap_or_else(|| {
            if execution.0.iter().any(Item::writes) {
                TransactionKind::Write
            } else {
                TransactionKind::Read
            }
        });
        let mut answer_limits = self.options.answer_limits.answer.clone();
        answer_limits.max_items = effective.items;
        answer_limits.max_bytes = effective.bytes;
        let nonce_len = reply.as_ref().map_or(
            type_bridge_contract::query_remote::STAGED_NONCE_BYTES * 2,
            |(nonce, _)| nonce.len(),
        );
        // The proxy protocol can separately constrain reads. All writes
        // are fixed and already included in the SDK's statement total.
        let writes = execution.0.iter().filter(|item| item.writes()).count();
        let read_cap = self
            .hydration_read_statements
            .unwrap_or(if policy.is_some() {
                crate::query_execution_limits::MAX_QUERY_STATEMENTS
            } else {
                type_bridge_contract::limits::DEFAULT_STAGED_READ_STATEMENTS
            });
        let statement_limit = policy
            .unwrap_or(effective)
            .statements
            .unwrap_or(u32::MAX)
            .min(read_cap.saturating_add(u32::try_from(writes).unwrap_or(u32::MAX)));
        let mut budget = StagedBudget {
            reply: type_bridge_contract::query_remote::StagedReplyBudget::new(
                nonce_len,
                effective.bytes,
            ),
            statements: need,
            statement_limit,
        };
        let result = async {
            answer_limits.deadline = deadline.instant();
            let opened = bounded(&answer_limits, async {
                database.backend.open_with_options(database.database_name(), kind.into(), &self.options).await
            })
            .await
            .map_err(|error| CommitError::new(error.into(), None, Default::default()))?;
            // A program borrows the provider as an owned transaction and
            // hands it back; `None` means it was consumed.
            crate::execution_phases::record(type_bridge_contract::execution_timeline::ExecutionPhase::Accepted);
            crate::execution_phases::record(type_bridge_contract::execution_timeline::ExecutionPhase::ExecutionStarted);
            let mut provider = Some(opened);
            let server_version = database.server_version();
            let options = database.lower_options();
            let mut answers = Vec::with_capacity(execution.0.len());

            let mut plan_meter = crate::answer_meter::PlanMeter::new(&self.options.answer_limits);
            let policy = crate::QueryExecutionResourceLimits {
                bytes: self.hydration_provider_bytes,
                items: answer_limits.max_items,
                statements: Some(statement_limit),
                ..Default::default()
            };
            let mut hydration = crate::iid_hydration::HydrationBudget::new(policy);
            for (index, item) in execution.0.iter_mut().enumerate() {
                let resolved = if let Some(source) = item.hydration_source() {
                    let hydrated = match (provider.as_mut(), answers.get(source)) {
                        (None, _) => Err(provider_consumed()),
                        (Some(ops), Some(Resolved::Plan { wire, .. })) => {
                            let limits = AnswerLimits { answer: answer_limits.clone(), ..self.options.answer_limits.clone() };
                            Box::pin(hydration.execute(item.remote.as_ref().expect("hydration entry"), source, wire, ops.as_mut(), limits, &mut budget.statements)).await
                        }
                        _ => Err(result_ref_error(proxy_refusal("hydration requires an earlier selected row answer"))),
                    };
                    hydrated.and_then(|answer| {
                        crate::answer_meter::meter_result(&answer, &answer_limits)?;
                        item.slot.resolve(answer).map_err(plan_answer_error)
                    })
                } else {
                let prepared = item.bind_source(&answers, options);
                match prepared { Err(error) => Err(error), Ok(()) => match (&item.query, provider.as_mut()) {
                    (_, None) => Err(provider_consumed()),
                    (Some(query), Some(ops)) => {
                        let result = query
                            .execute(
                                ops.as_mut(),
                                &AnswerLimits {
                                    answer: answer_limits.clone(),
                                    ..self.options.answer_limits.clone()
                                },
                            )
                            .await;
                        // Plan answers resolve before the provider commit, so a
                        // malformed answer aborts instead of surfacing after writes.
                        result.and_then(|answer| {
                            let _answer = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.answer", fingerprint = query.fingerprint.as_deref().unwrap_or("")).entered();
                            if matches!(item.slot, Slot::Plan { .. }) {
                                crate::answer_meter::meter_result(&answer, &answer_limits)?;
                            }
                            item.slot.resolve(answer).map_err(plan_answer_error)
                        })
                    }
                    (None, Some(_)) => {
                        let Slot::Program(program) = &mut item.slot else {
                            unreachable!("only programs stage without a query")
                        };
                        let ops = provider.take().expect("the provider was just matched");
                        let mut owned = OwnedTransaction::from_eager(EagerTransaction::new(
                            ops,
                            kind.into(),
                            server_version.clone(),
                        ));
                        // The program's own budget reports precise limits; this
                        // race keeps the commit's cancellation and deadline
                        // binding between its statements too.
                        let ran = bounded(
                            &answer_limits,
                            program.run(&mut owned, answer_limits.clone(), &mut budget),
                        )
                        .await;
                        provider = owned.into_provider();
                        ran.map(|()| Resolved::Program)
                    }
                }}
                };
                // A staged entry's answer has the rows its result accepts,
                // or the write rolls back here, before the provider commits.
                let resolved = resolved.and_then(|resolved| {
                    let Resolved::Plan { wire, .. } = &resolved else {
                        return Ok(resolved);
                    };
                    budget.reply.charge(wire, effective.items).map_err(result_ref_error)?;
                    plan_meter.accept(wire)?;
                    let Some(range) = item.answer_rows else {
                        return Ok(resolved);
                    };
                    let actual = match wire.as_ref() {
                        type_bridge_contract::query_remote::StagedAnswer::Rows { rows } => rows.len(),
                        type_bridge_contract::query_remote::StagedAnswer::Documents { documents } => {
                            documents.len()
                        }
                        _ => return Ok(resolved),
                    };
                    if (range.min as usize..=range.max as usize).contains(&actual) {
                        Ok(resolved)
                    } else {
                        Err(MatchError::new(
                            ErrorCode::QUERY_MODEL_EXACTLY_ONE,
                            "The query did not select exactly one result",
                        )
                        .with_detail("actual", actual as u64)
                        .into())
                    }
                });
                match resolved {
                    Ok(answer) => answers.push(answer),
                    Err(error) => {
                        if let Some(ops) = provider.as_mut() {
                            if kind != TransactionKind::Read {
                                let _ = bounded(&answer_limits, ops.rollback()).await;
                            }
                            let _ = bounded(&answer_limits, ops.close()).await;
                        }
                        let mut error = CommitError::new(error.into(), Some(index), item.failure_context());
                        error.operation = Some(if item.writes() {
                            SdkProviderOperation::Write
                        } else {
                            SdkProviderOperation::Read
                        });
                        return Err(error);
                    }
                }
            }
            if let Err((index, error)) = execution.prepare_answers(&answers, reply) {
                if let Some(ops) = provider.as_mut() {
                    if kind != TransactionKind::Read { let _ = bounded(&answer_limits, ops.rollback()).await; }
                    let _ = bounded(&answer_limits, ops.close()).await;
                }
                return Err(CommitError::new(error.into(), Some(index), Default::default()));
            }
            let provider = provider.as_mut().ok_or_else(|| {
                CommitError::new(provider_consumed().into(), None, Default::default())
            })?;
            crate::execution_phases::record(type_bridge_contract::execution_timeline::ExecutionPhase::BeforeCommit);
            if let Err(error) = super::backend::BoundedAnswerReader::new(answer_limits.clone()).check_before_read() {
                if kind != TransactionKind::Read { let _ = bounded(&answer_limits, provider.rollback()).await; }
                let _ = bounded(&answer_limits, provider.close()).await;
                return Err(CommitError::new(error.into(), None, Default::default()));
            }
            if self.options.never_commit || kind == TransactionKind::Read {
                provider
                    .close()
                    .await
                    .map_err(|error| CommitError::new(error.into(), None, Default::default()))?;
            } else {
                let commit = provider.commit_classified().await;
                let close = provider.close().await;
                commit.map_err(|error| CommitError::new(error, None, Default::default()))?;
                if close.is_err() {
                    tracing::warn!(code = "transaction_close_failed");
                }
            }
            Ok(answers)
        }
        .await;
        match result {
            Ok(answers) => {
                for (item, answer) in execution.0.iter_mut().zip(answers) {
                    item.slot.publish(answer);
                }
                execution.publish_groups();
                Ok(())
            }
            Err(mut error) => {
                // A dynamic refusal is discovered only after the selection.
                // Keep the same limit origin as for the pre-dispatch check.
                if effective.statements.is_some()
                    && error.diagnostic().code() == ErrorCode::STATEMENT_COUNT_LIMIT
                {
                    annotate_match_limit(
                        &mut error,
                        ErrorCode::STATEMENT_COUNT_LIMIT.as_str(),
                        effective,
                        &origins,
                    );
                }
                execution.fail(error.pending());
                Err(error)
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn commit_proxy(
        &mut self,
        proxy: Arc<ProxyStaging>,
        mut execution: Execution,
        deadline: crate::QueryExecutionDeadline,
        limits: Option<&MatchExecutionLimits>,
        effective: &crate::QueryExecutionResourceLimits,
        apply_policy: bool,
        origins: &std::collections::BTreeMap<&'static str, (&'static str, Option<usize>)>,
    ) -> Result<(), CommitError> {
        // Static and deferred adapters resolve the statement ceiling once.
        // Reuse that policy through request construction and reply validation.
        let policy = apply_policy.then_some(effective);
        let kind = self.options.kind.unwrap_or_else(|| {
            if execution.0.iter().any(|item| {
                item.remote
                    .as_ref()
                    .is_some_and(|plan| plan.plan().writes())
            }) {
                TransactionKind::Write
            } else {
                TransactionKind::Read
            }
        });
        let mut plans = Vec::new();
        let mut counts = Vec::with_capacity(execution.0.len());
        for (index, item) in execution.0.iter_mut().enumerate() {
            match &mut item.slot {
                Slot::Program(program) => {
                    match program.prepare_remote(
                        &proxy,
                        u32::try_from(plans.len()).unwrap_or(u32::MAX),
                        &self.options.answer_limits.answer,
                    ) {
                        Ok(remote) => {
                            counts.push(remote.len());
                            plans.extend(remote);
                        }
                        Err(cause) => {
                            let error = program.preparation_error(cause, index);
                            execution.fail(error.pending());
                            return Err(error);
                        }
                    }
                }
                _ => {
                    counts.push(1);
                    let entry = item.remote.take().expect("proxy plan entry");
                    let entry = if let Some(deferred) = &item.deferred {
                        let base = plans.len() - deferred.local_index;
                        match u32::try_from(base)
                            .map_err(|_| proxy_refusal("result reference block offset is invalid"))
                            .and_then(|base| entry.rebase_result_refs(base))
                        {
                            Ok(entry) => entry,
                            Err(diagnostic) => {
                                let error = CommitError::lifecycle(PendingError::InvalidPlan(
                                    Box::new(diagnostic),
                                ));
                                execution.fail(error.pending());
                                return Err(error);
                            }
                        }
                    } else {
                        entry
                    };
                    plans.push(entry);
                }
            }
        }
        if let Some(held) = policy {
            for entry in &mut plans {
                entry.constrain_hydration_bytes(held.bytes);
            }
        }
        if let Err(diagnostic) = deadline.check(&self.options.answer_limits.answer.cancellation) {
            let error = CommitError::new(
                OrmError::ExecutionDiagnostic(Box::new(diagnostic)).into(),
                None,
                Default::default(),
            );
            execution.fail(error.pending());
            return Err(error);
        }
        let timeout = deadline.instant().map(|instant| {
            instant.saturating_duration_since(tokio::time::Instant::now().into_std())
        });
        let timeout = if policy.is_some() {
            let now = tokio::time::Instant::now().into_std();
            let program = execution
                .0
                .iter()
                .filter_map(|item| match &item.slot {
                    Slot::Program(program) => program
                        .remote_limits()
                        .and_then(MatchExecutionLimits::deadline),
                    _ => None,
                })
                .min()
                .map(|deadline| deadline.saturating_duration_since(now));
            match (timeout, program) {
                (Some(left), Some(right)) => Some(left.min(right)),
                (left, right) => left.or(right),
            }
        } else {
            timeout
        };
        let deadline_ms = timeout.map(|timeout| {
            u64::try_from(timeout.as_millis())
                .unwrap_or(u64::MAX)
                .max(1)
        });
        let built = proxy
            .request_with_policy(plans, kind, deadline_ms, *effective, policy.copied())
            .and_then(|request| request.encode().map(|bytes| (request, bytes)));
        let (request, bytes) = match built {
            Ok(built) => built,
            Err(diagnostic) => {
                // A request over the advertised budgets (e.g. more plans than
                // a staged request admits) keeps its contract diagnostic;
                // nothing was sent.
                let error = CommitError::staging(PendingError::InvalidPlan(Box::new(diagnostic)));
                execution.fail(error.pending());
                return Err(error);
            }
        };
        let span = tracing::Span::current();
        if !span.is_disabled() {
            span.record("nonce", request.nonce());
        }
        Self::attempt(
            &proxy,
            (request, bytes),
            execution,
            timeout,
            counts,
            policy,
            origins,
            limits,
        )
        .await
    }
    fn commit_deadline(
        &self,
        given: crate::QueryExecutionDeadline,
    ) -> Result<crate::QueryExecutionDeadline, CommitError> {
        let Some(timeout) = self.commit_timeout() else {
            return Ok(given);
        };
        let deadline = given.started().checked_add(timeout).ok_or_else(|| {
            CommitError::lifecycle(PendingError::Failed {
                diagnostic: Box::new(SdkExecutionDiagnostic::internal_failure()),
                op_index: None,
                message: "Transaction deadline exceeds the supported range".into(),
                failure: None,
                context: Default::default(),
            })
        })?;
        Ok(given.with_ceiling(deadline))
    }

    fn commit_timeout(&self) -> Option<Duration> {
        let timeout = self
            .options
            .timeout
            .unwrap_or_else(|| {
                if self.options.answer_timeout.is_some()
                    || !self
                        .stack
                        .0
                        .iter()
                        .any(|item| matches!(item.slot, Slot::Plan { .. } | Slot::Program(_)))
                {
                    crate::QueryTimeout::NONE
                } else {
                    crate::QueryTimeout::default()
                }
            })
            .milliseconds()
            .map(Duration::from_millis);
        [timeout, self.options.deadline, self.options.answer_timeout]
            .into_iter()
            .flatten()
            .min()
    }
    #[allow(clippy::too_many_arguments)]
    async fn attempt(
        proxy: &ProxyStaging,
        encoded: (StagedRequest, Vec<u8>),
        mut execution: Execution,
        timeout: Option<Duration>,
        counts: Vec<usize>,
        policy: Option<&crate::QueryExecutionResourceLimits>,
        origins: &std::collections::BTreeMap<&'static str, (&'static str, Option<usize>)>,
        limits: Option<&MatchExecutionLimits>,
    ) -> Result<(), CommitError> {
        let (request, bytes) = encoded;
        let writes = request.kind() == type_bridge_contract::query_remote::StagedKind::Write;
        let unverified = move |message| {
            if writes {
                CommitError::unknown(message)
            } else {
                CommitError::new(
                    OrmError::ExecutionDiagnostic(Box::new(
                        SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Read),
                    ))
                    .into(),
                    None,
                    Default::default(),
                )
            }
        };
        let projection_error = move |(index, error): (usize, OrmError)| {
            if writes {
                CommitError::unknown("proxy model projection failed after commit")
            } else {
                CommitError::new(error.into(), Some(index), Default::default())
            }
        };
        // Recomputed after the send rather than kept across its await, so the
        // proxy future stays small.
        fn cancellations<'a>(
            limits: Option<&'a MatchExecutionLimits>,
            execution: &'a Execution,
        ) -> impl Iterator<Item = &'a super::backend::AnswerCancellation> {
            limits
                .into_iter()
                .chain(execution.0.iter().filter_map(|item| match &item.slot {
                    Slot::Program(program) => program.remote_limits(),
                    _ => None,
                }))
                .map(MatchExecutionLimits::cancellation)
        }
        // Unknown from before the first byte is sent: a cancelled commit
        // leaves its handles unknown.
        execution.fail(unverified("the proxy commit outcome is not known").pending());
        let sent = {
            let mut cancellations = cancellations(limits, &execution)
                .map(|token| Box::pin(token.cancelled()))
                .collect::<Vec<_>>();
            let cancelled = std::future::poll_fn(|context| {
                for cancellation in &mut cancellations {
                    if std::future::Future::poll(cancellation.as_mut(), context).is_ready() {
                        return std::task::Poll::Ready(());
                    }
                }
                std::task::Poll::Pending
            });
            let expired = async {
                match (policy, timeout) {
                    (Some(_), Some(timeout)) => tokio::time::sleep(timeout).await,
                    _ => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                biased;
                () = cancelled => Err(crate::QueryTargetError::Interrupted(SdkExecutionDiagnostic::internal_failure())),
                () = expired => Err(crate::QueryTargetError::Interrupted(SdkExecutionDiagnostic::internal_failure())),
                result = proxy.send(bytes, timeout) => result,
            }
        };
        let outcome = match sent {
            Err(cause) => {
                let mut error = unverified("the proxy reply was not received");
                error.source_error = Some(Box::new(cause));
                Err(error)
            }
            Ok(reply) => match proxy.verify(&reply, &request) {
                Err(_) => Err(unverified("the proxy reply could not be verified")),
                Ok(verified) => match verified.diagnostic() {
                    Some(projection) => {
                        let mut failure = proxy_failure(projection);
                        if let Some(policy) = policy {
                            annotate_match_limit(&mut failure, projection.code(), *policy, origins);
                        }
                        Err(failure)
                    }
                    None => {
                        let mut entries = request.into_plans().into_iter();
                        let mut cursor = 0;
                        let mut resolved = Vec::with_capacity(execution.0.len());
                        let mut error = None;
                        for (index, (item, count)) in execution.0.iter_mut().zip(counts).enumerate()
                        {
                            let Some(answers) = verified.answers().get(cursor..cursor + count)
                            else {
                                error = Some(unverified("proxy model answer ranges are invalid"));
                                break;
                            };
                            cursor += count;
                            let result = match &mut item.slot {
                                Slot::Program(program) => program
                                    .resolve_remote(&mut entries, answers)
                                    .map(|()| Resolved::Program),
                                Slot::Plan { plan, .. } => {
                                    let entry = entries.next().expect("verified plan entry");
                                    let bound = if entry.result_refs().is_empty() {
                                        Ok(())
                                    } else {
                                        entry
                                            .bind_results(
                                                &verified.answers()[..cursor - count],
                                                proxy.declared(),
                                            )
                                            .map(|bound| *plan = PlanSource::Owned(Arc::new(bound)))
                                    };
                                    bound
                                        .and_then(|()| plan.plan())
                                        .and_then(|plan| {
                                            PlanAnswer::from_verified_staged(&answers[0], plan)
                                        })
                                        .map(|answer| Resolved::Plan {
                                            answer: Arc::new(answer),
                                            wire: Arc::new(answers[0].clone()),
                                            correlation: verified.correlations()[cursor - count]
                                                .clone(),
                                        })
                                        .map_err(plan_answer_error)
                                }
                                Slot::Query(_) => unreachable!("proxy stages canonical plans"),
                            };
                            match result {
                                Ok(answer) => resolved.push(answer),
                                Err(cause) => {
                                    error = Some(projection_error((index, cause)));
                                    break;
                                }
                            }
                        }
                        match error {
                            Some(error) => Err(error),
                            None => execution
                                .prepare_answers(&resolved, None)
                                .map(|()| resolved)
                                .map_err(projection_error),
                        }
                    }
                },
            },
        };
        // A read has no outcome to lose: its caller's cancellation is the
        // answer. A cancelled write stays unknown, since it may have landed.
        let outcome = if !writes
            && cancellations(limits, &execution)
                .any(super::backend::AnswerCancellation::is_cancelled)
        {
            Err(CommitError::new(
                OrmError::ExecutionDiagnostic(Box::new(
                    SdkExecutionDiagnostic::data_operation_cancelled(),
                ))
                .into(),
                None,
                Default::default(),
            ))
        } else {
            outcome
        };
        let outcome = outcome.and_then(|answers| {
            if limits.is_some_and(|limits| {
                limits.cancellation().is_cancelled()
                    || limits
                        .deadline()
                        .is_some_and(|deadline| tokio::time::Instant::now().into_std() >= deadline)
            }) {
                Err(unverified(
                    "proxy answer processing exceeded the invocation budget",
                ))
            } else {
                Ok(answers)
            }
        });
        match outcome {
            Ok(answers) => {
                for (item, answer) in execution.0.iter_mut().zip(answers) {
                    item.slot.publish(answer);
                }
                execution.publish_groups();
                Ok(())
            }
            Err(error) => {
                execution.fail(error.pending());
                Err(error)
            }
        }
    }
    /// Discard queued work and retain the logical transaction for reuse.
    pub fn rollback(&mut self) -> Result<(), PendingError> {
        if self.closed {
            return Err(PendingError::Closed);
        }
        self.stack.fail(PendingError::RolledBack);
        self.stack = Execution::default();
        for (state, _) in self.empty.drain(..) {
            *state.lock().unwrap() = Err(PendingError::RolledBack);
        }
        Ok(())
    }
    /// Discard queued work and make this logical transaction terminal.
    pub fn close(&mut self) -> Result<(), PendingError> {
        if self.closed {
            return Err(PendingError::Closed);
        }
        self.stack.fail(PendingError::Closed);
        self.stack = Execution::default();
        for (state, _) in self.empty.drain(..) {
            *state.lock().unwrap() = Err(PendingError::Closed);
        }
        self.closed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {

    use super::super::backend::{BoxFuture, TransactionOps};
    use super::*;
    use type_bridge_contract::query_plan::Operation;

    fn signed(diagnostic: &SdkExecutionDiagnostic) -> SdkDiagnosticProjection {
        let host = serde_json::to_value(diagnostic.host_json()).expect("host json");
        serde_json::from_value(host).expect("a valid projection")
    }

    #[test]
    fn untyped_query_failure_names_the_statement_operation() {
        for (operation, label) in [
            (Some(SdkProviderOperation::Read), "read"),
            (Some(SdkProviderOperation::Write), "write"),
            (None, "write"),
        ] {
            let source = OrmError::QueryExecution("[INF11] Provider query failed".into());
            let mut error = CommitError::new(source.into(), Some(0), Default::default());
            error.operation = operation;
            let diagnostic = error.diagnostic();
            assert!(diagnostic.failure().is_none());
            assert_eq!(diagnostic.code().as_str(), "provider_operation_failed");
            assert_eq!(
                serde_json::json!(diagnostic.host_json())["details"]["operation"]["value"],
                label
            );
            assert!(error.to_string().contains("[INF11]"));
        }
    }

    #[test]
    fn only_a_typed_commit_failure_names_its_staged_index() {
        use type_bridge_contract::failure::{LockKind, Phase, Reason};
        use type_bridge_contract::sdk_diagnostic::SdkDiagnosticPathSegment;
        let has_index = |error: &CommitError| {
            error
                .diagnostic()
                .path()
                .iter()
                .any(|segment| matches!(segment, SdkDiagnosticPathSegment::Index(3)))
        };
        let mut typed = CommitError::new(
            ClassifiedCommitError::Orm(crate::OrmError::QueryExecution("x".into())),
            Some(3),
            FailureContext::default(),
        );
        typed.failure = Some(Box::new(Failure::Rejected {
            phase: Phase::Commit,
            reason: Reason::Conflict {
                lock: LockKind::Exclusive,
            },
            op_index: Some(3),
        }));
        assert!(has_index(&typed));
        let untyped = CommitError::new(
            ClassifiedCommitError::Orm(crate::OrmError::QueryExecution("x".into())),
            Some(3),
            FailureContext::default(),
        );
        assert!(untyped.failure.is_none());
        assert!(!has_index(&untyped));
    }

    #[test]
    fn every_pending_failure_has_one_sdk_diagnostic_in_every_binding() {
        for (error, code) in [
            (PendingError::NotCommitted, "transaction_not_committed"),
            (PendingError::Closed, "transaction_closed"),
            (PendingError::RolledBack, "transaction_rolled_back"),
            (PendingError::ReadOnly, "transaction_read_only"),
        ] {
            let diagnostic = error.sdk_diagnostic().expect("a lifecycle diagnostic");
            assert_eq!(diagnostic.code().as_str(), code);
            assert_eq!(
                diagnostic.category(),
                type_bridge_contract::error_code::ErrorCategory::Transaction
            );
        }
        let invalid = PendingError::InvalidPlan(Box::new(proxy_refusal("unsupported")));
        assert!(invalid.sdk_diagnostic().is_none());
    }

    #[test]
    fn a_server_refusal_keeps_its_code_and_the_code_text() {
        use type_bridge_contract::sdk_diagnostic::{
            SdkDiagnosticDetailValue, SdkDiagnosticName, SdkQueryDiagnosticIdentity,
        };
        let known = SdkExecutionDiagnostic::from_remote_code("request_byte_limit").unwrap();
        assert_eq!(known.code().as_str(), "request_byte_limit");
        assert_eq!(known.message().as_str(), "Request byte limit exceeded");
        let other = SdkExecutionDiagnostic::from_remote_code("server_future_refusal").unwrap();
        assert_eq!(other.code().as_str(), "remote_code_unknown");
        assert_eq!(
            other.details()[&SdkDiagnosticName::new("remote_code").unwrap()],
            SdkDiagnosticDetailValue::QueryIdentity(
                SdkQueryDiagnosticIdentity::new("server_future_refusal").unwrap()
            )
        );
    }

    #[test]
    fn typed_provider_errors_keep_a_leading_code_and_their_error_class() {
        let query = StagedQuery::new("match $x isa item;", false).canonical();
        for code in ["STC2", "REP254"] {
            let raw = format!("[{code}] echoed private-value");
            let OrmError::QueryExecution(safe) =
                query.provider_error(OrmError::QueryExecution(raw))
            else {
                panic!("lost query failure class")
            };
            assert_eq!(safe, format!("[{code}] Provider query failed"));
            let raw = format!("[{code}] echoed private-value");
            let OrmError::Connection(safe) =
                query.provider_error(OrmError::Connection(raw.clone()))
            else {
                panic!("lost connection class")
            };
            assert_eq!(safe, format!("[{code}] Provider connection failed"));
            let OrmError::Transaction(safe) = query.provider_error(OrmError::Transaction(raw))
            else {
                panic!("lost transaction class")
            };
            assert_eq!(safe, format!("[{code}] Provider transaction failed"));
        }
    }

    #[test]
    fn proxy_refusals_keep_the_typed_failure_the_server_signed() {
        use type_bridge_contract::failure::{Phase, Reason};
        for failure in [
            Failure::Rejected {
                phase: Phase::Query,
                reason: Reason::Unique,
                op_index: Some(0),
            },
            Failure::Rejected {
                phase: Phase::Commit,
                reason: Reason::Cardinality,
                op_index: None,
            },
        ] {
            let projection = signed(&SdkExecutionDiagnostic::from_failure(
                &failure,
                Default::default(),
            ));
            let commit = proxy_failure(&projection);
            assert_eq!(commit.failure.as_deref(), Some(&failure));
            let diagnostic = commit.diagnostic();
            assert_eq!(diagnostic.failure(), Some(&failure));
            assert_eq!(diagnostic.code().as_str(), projection.code());
            assert_eq!(commit.pending().failure(), Some(&failure));
        }
        // The operation alone does not classify a provider failure.
        let plain = SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write);
        let commit = proxy_failure(&signed(&plain));
        assert_eq!(commit.diagnostic().details(), plain.details());
        assert!(commit.failure.is_none());
        assert!(commit.diagnostic().failure().is_none());
        assert_eq!(
            commit.diagnostic().code().as_str(),
            "provider_operation_failed"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn proxy_deadline_keeps_the_server_phase_and_clock() {
        let (diagnostic, _) =
            crate::execution_phases::observe(tokio::time::Instant::now().into_std(), true, async {
                crate::execution_phases::received();
                tokio::time::advance(Duration::from_millis(7)).await;
                crate::execution_phases::annotate(
                    crate::QueryExecutionDeadline::expired()
                        .check(&Default::default())
                        .unwrap_err(),
                )
            })
            .await;
        let mapped = proxy_failure(&signed(&diagnostic)).diagnostic();
        assert_eq!(mapped.code(), diagnostic.code());
        assert_eq!(mapped.details(), diagnostic.details());
        let json = serde_json::to_value(mapped.host_json()).unwrap();
        assert_eq!(json["details"]["execution_phase"]["value"], "accepted");
        assert_eq!(json["details"]["elapsed_milliseconds"]["value"], "7");
    }

    #[test]
    fn proxy_cancellation_keeps_its_typed_category_and_code() {
        use type_bridge_contract::error_code::ErrorCategory;
        let projection = signed(&SdkExecutionDiagnostic::data_operation_cancelled());
        let commit = proxy_failure(&projection);
        for diagnostic in [
            commit.diagnostic(),
            commit.pending().diagnostic().unwrap().clone(),
        ] {
            assert_eq!(diagnostic.category(), ErrorCategory::Cancelled);
            assert_eq!(diagnostic.code().as_str(), "provider_cancelled");
        }
    }

    #[test]
    fn signed_proxy_failure_messages_never_reach_public_errors() {
        use type_bridge_contract::error_code::ErrorCode;
        use type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage;
        for code in [
            ErrorCode::PROVIDER_OPERATION_FAILED,
            ErrorCode::COMMIT_DEFINITELY_ABORTED,
            ErrorCode::COMMIT_OUTCOME_UNKNOWN,
        ] {
            let diagnostic = SdkExecutionDiagnostic::new(
                code,
                SdkDiagnosticMessage::new("signed-server-secret").unwrap(),
            );
            let projection = signed(&diagnostic);
            let error = proxy_failure(&projection);
            for rendered in [
                error.to_string(),
                format!("{:?}", error),
                error.pending().to_string(),
                serde_json::to_string(&error.pending().diagnostic().unwrap().host_json()).unwrap(),
                serde_json::to_string(&error.diagnostic().host_json()).unwrap(),
            ] {
                assert!(!rendered.contains("signed-server-secret"), "{rendered}");
            }
            assert_eq!(error.diagnostic().code(), code);
        }
    }

    #[test]
    fn staged_query_debug_omits_caller_text_and_transport_cells() {
        for marker in ["first_caller_value", "second_caller_value"] {
            let mut query = StagedQuery::new(format!("match $x has name \"{marker}\";"), false);
            query.rows = Some(GivenRowsSpec {
                variables: vec![marker.to_owned()],
                rows: vec![vec![super::super::backend::GivenValue::String(
                    marker.to_owned(),
                )]],
            });
            let rendered = format!("{query:#?}");
            assert!(rendered.contains("row_count"));
            assert!(!rendered.contains(marker));
        }
    }

    fn proxy_match_fixture(
        options: TransactionOptions,
        bad_projection: bool,
        pending_reply: Option<Arc<tokio::sync::Notify>>,
    ) -> (Transaction, DescriptorRegistry, Arc<Mutex<usize>>) {
        proxy_match_fixture_with_transport(options, bad_projection, pending_reply, None, None, true)
    }

    fn proxy_match_fixture_with_transport(
        options: TransactionOptions,
        bad_projection: bool,
        pending_reply: Option<Arc<tokio::sync::Notify>>,
        transport: Option<Arc<dyn super::super::staged_proxy::StagedTransport>>,
        connection_bytes: Option<u64>,
        hydration: bool,
    ) -> (Transaction, DescriptorRegistry, Arc<Mutex<usize>>) {
        use type_bridge_contract::query_remote::{RemoteCapabilities, RemoteExecutorBinding};
        use type_bridge_contract::query_remote::{
            StagedAnswer, StagedOutcome, StagedReply, StagedRequest,
        };
        let registry = DescriptorRegistry::new();
        registry
            .register_entity(crate::_descriptor::EntityDescriptor {
                type_name: "person".into(),
                is_abstract: false,
                parent_type: None,
                owned_attributes: vec![],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
        let authority =
            crate::match_request::descriptor_plan::MatchRequestAdapterAuthority::from_registry(
                &registry,
            )
            .unwrap();
        let schema = authority.declared().clone();
        let mut capabilities = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
        for name in [
            type_bridge_contract::query_remote::CAP_QUERY_STAGE_HYDRATION_V1,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_WRITE,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_ANSWER_DIMENSIONS,
        ]
        .into_iter()
        .filter(|name| {
            hydration || *name != type_bridge_contract::query_remote::CAP_QUERY_STAGE_HYDRATION_V1
        }) {
            capabilities.insert(type_bridge_contract::capability::CapabilityId::new(name).unwrap());
        }
        let signer =
            Arc::new(crate::remote_signing::RemoteReplySigningKey::from_secret_bytes([0x45; 32]));
        let advertisement = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("proxy-match-tests", "epoch-00000000001").unwrap(),
            signer.public_key(),
        );
        let ad_bytes = advertisement.encode().unwrap();
        let committed = Arc::new(Mutex::new(0));
        let observed = Arc::clone(&committed);
        let captured_schema = schema.clone();
        let exchange: super::super::staged_proxy::StagedExchangeFn = Arc::new(move |bytes| {
            let schema = captured_schema.clone();
            let ad = advertisement.clone();
            let signer = Arc::clone(&signer);
            let committed = Arc::clone(&observed);
            let pending_reply = pending_reply.clone();
            Box::pin(async move {
                if let Some(entered) = pending_reply {
                    *committed.lock().unwrap() += 1;
                    entered.notify_one();
                    std::future::pending::<()>().await;
                }
                // This closure simulates a server; count only client verification spans.
                let _server_tracing = tracing::dispatcher::set_default(&tracing::Dispatch::none());
                let request = StagedRequest::decode(&bytes, &schema, &ad).unwrap();
                let (outcome, answers) = if request.plans().len() as u64
                    > request.limits().max_items
                {
                    (
                        StagedOutcome::Failed {
                            diagnostic: SdkExecutionDiagnostic::from_code(
                                type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT,
                            ),
                        },
                        vec![],
                    )
                } else {
                    *committed.lock().unwrap() += 1;
                    (
                        StagedOutcome::Committed,
                        request
                            .plans()
                            .iter()
                            .map(|entry| if entry.plan().fetch_document_shape().is_some() {
                                PlanAnswer::Documents(vec![serde_json::json!({"_iid":"0x01", "_type":"person", "attributes":{}})])
                                    .to_staged(entry.plan()).unwrap()
                            } else { StagedAnswer::Rows {
                                rows: vec![vec![
                                    type_bridge_contract::query_remote::RemoteValue::Value {
                                        value: type_bridge_contract::value::CanonicalValue::Long(
                                            if bad_projection { -1 } else { 7 },
                                        ),
                                    },
                                ]],
                            } })
                            .collect(),
                    )
                };
                Ok(StagedReply::new(&request, outcome, answers)
                    .unwrap()
                    .encode_signed(&request, &ad, signer.as_ref())
                    .unwrap())
            })
        });
        let mut connection_limits = crate::QueryExecutionResourceLimits::default_for(
            crate::query_execution_limits::AnswerTransport::Proxy,
        );
        if let Some(bytes) = connection_bytes {
            connection_limits.bytes = bytes;
        }
        let proxy = super::super::staged_proxy::ProxyStaging::new(
            None,
            Some(exchange),
            &ad_bytes,
            schema,
            connection_limits,
        )
        .unwrap();
        let proxy = match transport {
            Some(transport) => ProxyStaging::with_route(
                super::super::staged_proxy::Route::Transport(transport),
                &ad_bytes,
                Arc::new(proxy.declared().clone()),
                connection_limits,
            )
            .unwrap(),
            None => proxy,
        };
        (Transaction::new_proxy(proxy, options), registry, committed)
    }
    fn proxy_count_request(registry: &DescriptorRegistry) -> ValidatedMatchRequest {
        use crate::match_request::*;
        validate_match_request(
            registry,
            MatchRequest::v1(
                MatchPlan {
                    bindings: vec![MatchBinding {
                        id: BindingId::new(0),
                        descriptor: DescriptorId::new("entity:person"),
                        thing_kind: ThingKind::Entity,
                        match_mode: MatchMode::Exact,
                    }],
                    predicate: None,
                    allowed_cross_joins: Default::default(),
                },
                // A global count reduction answers one projected row the
                // client validates (a plain count answers only its number).
                MatchOperation::ReduceBy {
                    root: BindingId::new(0),
                    group: None,
                    reducers: vec![ReduceTerm {
                        reduction: Reduction::Count,
                        input: None,
                    }],
                },
            ),
        )
        .unwrap()
    }
    #[tokio::test]
    async fn proxy_clamps_hydration_to_the_negotiated_connection_budget() {
        use crate::match_request::*;
        const CONNECTION_BYTES: u64 = 1 << 20;
        struct Capture(std::sync::Mutex<Option<serde_json::Value>>);
        impl super::super::staged_proxy::StagedTransport for Capture {
            fn staged_capabilities(
                &self,
            ) -> BoxFuture<'_, Result<Vec<u8>, crate::QueryTargetError>> {
                panic!("fixture supplied capabilities")
            }
            fn exchange_staged<'a>(
                &'a self,
                bytes: &'a [u8],
            ) -> BoxFuture<'a, Result<Vec<u8>, crate::QueryTargetError>> {
                *self.0.lock().unwrap() = Some(serde_json::from_slice(bytes).unwrap());
                Box::pin(async {
                    Err(crate::QueryTargetError::Callback(Box::new(
                        std::io::Error::other("captured request"),
                    )))
                })
            }
        }
        let capture = Arc::new(Capture(Default::default()));
        let (mut tx, registry, _) = proxy_match_fixture_with_transport(
            Default::default(),
            false,
            None,
            Some(capture.clone()),
            Some(CONNECTION_BYTES),
            true,
        );
        let mut raw = proxy_count_request(&registry).request().clone();
        let root = BindingId::new(0);
        let witness = BindingId::new(1);
        let mut second = raw.plan.bindings[0].clone();
        second.id = witness;
        raw.plan.bindings.push(second);
        raw.plan
            .allowed_cross_joins
            .insert(BindingPair::new(root, witness));
        raw.operation = MatchOperation::FetchRows {
            output: FetchShape::Positional {
                slots: vec![FetchSlot::One { binding: root }],
            },
            order: vec![],
            window: Window {
                offset: 0,
                limit: 2,
            },
            cardinality: RowCardinality::BoundedMany,
        };
        let request = validate_match_request(&registry, raw).unwrap();
        tx.stage_match(&registry, request).unwrap();
        tx.commit().await.unwrap_err();
        let captured = capture.0.lock().unwrap();
        let wire = captured.as_ref().expect("staged request");
        assert_eq!(wire["limits"]["max_bytes"], CONNECTION_BYTES);
        assert_eq!(
            wire["plans"][1]["hydration"]["provider_bytes"],
            CONNECTION_BYTES
        );
    }

    #[tokio::test]
    async fn staged_match_and_plan_share_connection_and_invocation_item_limits() {
        use crate::match_request::{BindingId, MatchOperation, validate_match_request};
        let (_, registry, _) = proxy_match_fixture(Default::default(), false, None);
        let mut request = proxy_count_request(&registry).request().clone();
        request.operation = MatchOperation::ExistsBy {
            root: BindingId::new(0),
        };
        let policy = |items| crate::QueryExecutionResourceLimits {
            items,
            ..Default::default()
        };
        for (connection, invocation) in [(1, 2), (2, 1), (2, 2)] {
            let state = Arc::new(Mutex::new(State::default()));
            let db = crate::Database::with_backend_answer_limits(
                Box::new(Fake(Arc::clone(&state))),
                "test",
                policy(connection),
            );
            let mut tx = db.transaction(Default::default());
            tx.stage_plan(&crate::query_plan_exec::race::touch())
                .unwrap();
            // A false exists answer costs one canonical item even for an empty provider stream.
            tx.stage_match(
                &registry,
                validate_match_request(&registry, request.clone()).unwrap(),
            )
            .unwrap();
            let result = tx
                .commit_with_policy(
                    crate::QueryExecutionDeadline::for_limits(policy(invocation)),
                    &MatchExecutionLimits::from_policy(policy(invocation), Default::default()),
                )
                .await;
            if connection.min(invocation) == 1 {
                assert_eq!(
                    result.unwrap_err().diagnostic().code(),
                    ErrorCode::PROCESSED_ITEM_LIMIT
                );
                assert!(
                    state
                        .lock()
                        .unwrap()
                        .events
                        .ends_with(&["rollback".into(), "close".into()])
                );
            } else {
                result.unwrap();
                assert!(
                    state
                        .lock()
                        .unwrap()
                        .events
                        .ends_with(&["commit".into(), "close".into()])
                );
            }
        }
    }

    #[tokio::test]
    async fn proxy_match_aggregate_limit_names_the_tighter_program_or_transaction() {
        for transaction_bound in [false, true] {
            let options = if transaction_bound {
                TransactionOptions::default().with_answer_limits(BoundedAnswerLimits {
                    max_items: 1,
                    ..Default::default()
                })
            } else {
                TransactionOptions::default()
            };
            let (mut tx, registry, committed) = proxy_match_fixture(options, false, None);
            let limits = |items| {
                MatchExecutionLimits::from_policy(
                    crate::QueryExecutionResourceLimits {
                        items,
                        ..Default::default()
                    },
                    super::super::backend::AnswerCancellation::default(),
                )
            };
            let first = tx
                .stage_match_with_limits(&registry, proxy_count_request(&registry), limits(20))
                .unwrap();
            let second = tx
                .stage_match_with_limits(
                    &registry,
                    proxy_count_request(&registry),
                    limits(if transaction_bound { 10 } else { 1 }),
                )
                .unwrap();
            let error = tx.commit().await.unwrap_err();
            assert_eq!(*committed.lock().unwrap(), 0);
            let host = serde_json::to_value(error.diagnostic().host_json()).unwrap();
            assert_eq!(host["details"]["limit"]["value"], "items");
            assert_eq!(
                host["details"]["limit_scope"]["value"],
                if transaction_bound {
                    "transaction"
                } else {
                    "program"
                }
            );
            if !transaction_bound {
                assert_eq!(host["details"]["program_index"]["value"], "1");
            }
            assert!(first.get().is_err());
            assert!(second.get().is_err());
        }
    }
    #[tokio::test]
    async fn proxy_match_publishes_all_or_keeps_every_projection_unknown() {
        for bad in [false, true] {
            let (mut tx, registry, committed) = proxy_match_fixture(
                TransactionOptions::default().with_kind(TransactionKind::Write),
                bad,
                None,
            );
            let first = tx
                .stage_match(&registry, proxy_count_request(&registry))
                .unwrap();
            let second = tx
                .stage_match(&registry, proxy_count_request(&registry))
                .unwrap();
            assert!(matches!(first.get(), Err(PendingError::NotCommitted)));
            let outcome = tx.commit().await;
            assert_eq!(*committed.lock().unwrap(), 1);
            if bad {
                assert!(outcome.is_err());
                assert!(matches!(first.get(), Err(PendingError::Failed { .. })));
                assert!(matches!(second.get(), Err(PendingError::Failed { .. })));
                assert_eq!(
                    outcome.unwrap_err().diagnostic().code().as_str(),
                    "commit_outcome_unknown"
                );
            } else {
                outcome.unwrap();
                assert!(first.get().is_ok());
                assert!(second.get().is_ok());
            }
        }
    }

    #[tokio::test]
    async fn proxy_commit_keeps_the_application_cause_and_unknown_outcome() {
        struct Fails;
        impl super::super::staged_proxy::StagedTransport for Fails {
            fn staged_capabilities(
                &self,
            ) -> BoxFuture<'_, Result<Vec<u8>, crate::QueryTargetError>> {
                panic!("fixture already has its advertisement")
            }
            fn exchange_staged<'a>(
                &'a self,
                _: &'a [u8],
            ) -> BoxFuture<'a, Result<Vec<u8>, crate::QueryTargetError>> {
                Box::pin(async {
                    Err(crate::QueryTargetError::Callback(Box::new(
                        std::io::Error::other("application-secret"),
                    )))
                })
            }
        }
        let (mut tx, registry, _) = proxy_match_fixture_with_transport(
            TransactionOptions::default().with_kind(TransactionKind::Write),
            false,
            None,
            Some(Arc::new(Fails)),
            None,
            true,
        );
        let pending = tx
            .stage_match(&registry, proxy_count_request(&registry))
            .unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(error.diagnostic().code().as_str(), "commit_outcome_unknown");
        assert!(matches!(
            error.error.as_ref(),
            ClassifiedCommitError::Driver {
                certainty: crate::error::CommitFailureCertainty::Unknown,
                ..
            }
        ));
        assert!(matches!(
            pending.get().unwrap_err().failure(),
            Some(Failure::Indeterminate { .. })
        ));
        assert!(!format!("{error:?} {error}").contains("application-secret"));
        let target = std::error::Error::source(&error)
            .unwrap()
            .downcast_ref::<crate::QueryTargetError>()
            .unwrap();
        let cause = std::error::Error::source(target)
            .unwrap()
            .downcast_ref::<std::io::Error>()
            .unwrap();
        assert_eq!(cause.to_string(), "application-secret");
    }

    #[tokio::test(start_paused = true)]
    async fn proxy_match_cancel_and_absolute_deadline_interrupt_a_pending_reply_as_unknown() {
        for cancel in [true, false] {
            let entered = Arc::new(tokio::sync::Notify::new());
            let (mut tx, registry, committed) = proxy_match_fixture(
                TransactionOptions::default().with_kind(TransactionKind::Write),
                false,
                Some(Arc::clone(&entered)),
            );
            let cancellation = super::super::backend::AnswerCancellation::default();
            let limits = MatchExecutionLimits::from_policy(
                crate::QueryExecutionResourceLimits {
                    timeout_milliseconds: crate::QueryTimeout::from_milliseconds(5000),
                    ..Default::default()
                },
                cancellation.clone(),
            )
            .with_absolute_deadline(crate::QueryExecutionDeadline::from_instant(
                (tokio::time::Instant::now() + Duration::from_secs(5)).into_std(),
            ));
            let first = tx
                .stage_match_with_limits(&registry, proxy_count_request(&registry), limits)
                .unwrap();
            let second = tx
                .stage_match(&registry, proxy_count_request(&registry))
                .unwrap();
            let execution = tokio::spawn(async move { tx.commit().await });
            entered.notified().await;
            assert_eq!(*committed.lock().unwrap(), 1);
            if cancel {
                cancellation.cancel();
            } else {
                tokio::time::advance(Duration::from_secs(5)).await;
            }
            tokio::task::yield_now().await;
            assert!(execution.is_finished());
            let error = execution.await.unwrap().unwrap_err();
            assert!(matches!(
                error.error.as_ref(),
                ClassifiedCommitError::Driver {
                    certainty: crate::error::CommitFailureCertainty::Unknown,
                    ..
                }
            ));
            for pending in [first, second] {
                assert!(matches!(pending.get(), Err(PendingError::Failed { .. })));
                assert!(matches!(
                    pending.get().unwrap_err().failure(),
                    Some(Failure::Indeterminate { .. })
                ));
            }
        }
    }

    #[tokio::test]
    async fn proxy_read_cancelled_while_its_reply_is_pending_reports_the_cancellation() {
        let entered = Arc::new(tokio::sync::Notify::new());
        let (mut tx, registry, committed) = proxy_match_fixture(
            TransactionOptions::default().with_kind(TransactionKind::Read),
            false,
            Some(Arc::clone(&entered)),
        );
        let cancellation = super::super::backend::AnswerCancellation::default();
        let limits = MatchExecutionLimits::from_policy(
            crate::QueryExecutionResourceLimits::default(),
            cancellation.clone(),
        );
        let pending = tx
            .stage_match_with_limits(&registry, proxy_count_request(&registry), limits)
            .unwrap();
        let execution = tokio::spawn(async move { tx.commit().await });
        entered.notified().await;
        assert_eq!(*committed.lock().unwrap(), 1);
        cancellation.cancel();
        let error = execution.await.unwrap().unwrap_err();
        assert_eq!(error.diagnostic().code().as_str(), "provider_cancelled");
        assert!(pending.get().is_err());
    }

    #[tokio::test]
    async fn proxy_match_aggregate_statement_refusal_names_its_program_before_send() {
        let (mut tx, registry, committed) =
            proxy_match_fixture(TransactionOptions::default(), false, None);
        let limits = MatchExecutionLimits::from_policy(
            crate::QueryExecutionResourceLimits {
                statements: Some(1),
                ..Default::default()
            },
            super::super::backend::AnswerCancellation::default(),
        );
        let first = tx
            .stage_match_with_limits(&registry, proxy_count_request(&registry), limits)
            .unwrap();
        let second = tx
            .stage_match(&registry, proxy_count_request(&registry))
            .unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(*committed.lock().unwrap(), 0);
        let host = serde_json::to_value(error.diagnostic().host_json()).unwrap();
        assert_eq!(
            host["code"],
            type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str()
        );
        assert_eq!(host["details"]["limit_scope"]["value"], "program");
        assert_eq!(host["details"]["program_index"]["value"], "0");
        assert!(first.get().is_err());
        assert!(second.get().is_err());
    }

    #[derive(Default)]
    struct State {
        events: Vec<String>,
        pending_writes: usize,
        visible_writes: usize,
        kinds: Vec<TxType>,
        fail_close: bool,
        pending_cleanup: bool,
        given: bool,
        rows: usize,
        row_values: Option<Vec<serde_json::Value>>,
        answer_ok: bool,
        snapshot_documents: Option<Vec<serde_json::Value>>,
        snapshot_batches: std::collections::VecDeque<Vec<serde_json::Value>>,
        fail_delete: bool,
        given_payloads: Vec<GivenRowsSpec>,
        given_queries: Vec<String>,
    }
    struct Fake(Arc<Mutex<State>>);
    impl DriverBackend for Fake {
        fn match_capabilities(&self) -> crate::match_request::CapabilitySet {
            use crate::match_request::Capability;
            [
                Capability::ExactEntityTarget,
                Capability::DistinctRootExists,
                Capability::ResourceBoundedStreaming,
            ]
            .into_iter()
            .collect()
        }
        fn open_transaction(
            &self,
            _: &str,
            kind: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            self.0.lock().unwrap().kinds.push(kind);
            Box::pin(async { Ok(Box::new(Fake(Arc::clone(&self.0))) as Box<dyn TransactionOps>) })
        }
        fn is_open(&self) -> bool {
            true
        }
        fn supports_given_rows(&self) -> bool {
            self.0.lock().unwrap().given
        }
        fn server_version(&self) -> Option<type_bridge_core_lib::version::Version> {
            "3.13.6".parse().ok()
        }
    }
    impl Fake {
        fn record_write(&self, query: &str) {
            if query == "earlier-write" || query.split_whitespace().any(|part| part == "update") {
                self.0.lock().unwrap().pending_writes += 1;
            }
        }
        fn documents(&self) -> Option<QueryResult> {
            let mut state = self.0.lock().unwrap();
            state
                .snapshot_batches
                .pop_front()
                .or_else(|| state.snapshot_documents.clone())
                .map(QueryResult::Documents)
        }
        /// A count statement answers its one reduced row: the row count.
        fn answer_to(&self, query: &str) -> QueryResult {
            match self.answer() {
                QueryResult::Rows(rows) if query.contains("$PlanCount = count") => {
                    QueryResult::Rows(vec![serde_json::json!({"PlanCount": {
                        "category": "value", "value_type": "integer", "value": rows.len()
                    }})])
                }
                answer => answer,
            }
        }
        fn answer(&self) -> QueryResult {
            let state = self.0.lock().unwrap();
            if state.answer_ok {
                QueryResult::Ok
            } else {
                QueryResult::Rows(
                    state
                        .row_values
                        .clone()
                        .unwrap_or_else(|| vec![serde_json::json!({}); state.rows]),
                )
            }
        }
    }
    impl TransactionOps for Fake {
        fn query(&mut self, query: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            self.0.lock().unwrap().events.push(query.to_owned());
            self.record_write(query);
            let fail =
                query == "fail" || (self.0.lock().unwrap().fail_delete && query.contains("delete"));
            let typed = query == "typed-fail";
            let answer = if query.contains("fetch") {
                self.documents()
            } else {
                None
            }
            .unwrap_or_else(|| self.answer_to(query));
            Box::pin(async move {
                if typed {
                    Err(OrmError::QueryExecution(
                        "[CNT9] TypeDB query rejected: unique constraint".into(),
                    ))
                } else if fail {
                    Err(OrmError::QueryExecution("failure".into()))
                } else {
                    Ok(answer)
                }
            })
        }
        fn query_with_rows(
            &mut self,
            typeql: &str,
            rows: GivenRowsSpec,
        ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            self.record_write(typeql);
            self.0.lock().unwrap().given_payloads.push(rows.clone());
            self.0.lock().unwrap().given_queries.push(typeql.to_owned());
            self.0
                .lock()
                .unwrap()
                .events
                .push(format!("given:{}", rows.rows.len()));
            let captured = if typeql.contains("fetch") {
                self.documents()
            } else {
                None
            };
            let answer = captured.unwrap_or_else(|| self.answer_to(typeql));
            Box::pin(async move { Ok(answer) })
        }
        fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            let mut state = self.0.lock().unwrap();
            state.events.push("commit".into());
            let pending = state.pending_writes;
            state.visible_writes += pending;
            state.pending_writes = 0;
            Box::pin(async { Ok(()) })
        }
        fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            let mut state = self.0.lock().unwrap();
            state.events.push("rollback".into());
            state.pending_writes = 0;
            let pending = state.pending_cleanup;
            Box::pin(async move {
                if pending {
                    std::future::pending().await
                } else {
                    Ok(())
                }
            })
        }
        fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            let mut state = self.0.lock().unwrap();
            state.events.push("close".into());
            let fail = state.fail_close;
            let pending = state.pending_cleanup;
            Box::pin(async move {
                if pending {
                    std::future::pending().await
                } else if fail {
                    Err(OrmError::QueryExecution("close failed".into()))
                } else {
                    Ok(())
                }
            })
        }
    }
    #[test]
    fn implicit_timeout_applies_to_typed_plans_but_not_raw_queries() {
        let (mut raw, _) = fixture(TransactionOptions::default());
        raw.stage(StagedQuery::new("raw read", false)).unwrap();
        assert_eq!(raw.commit_timeout(), None);
        let (mut typed, _) = fixture(TransactionOptions::default());
        typed
            .stage_plan(&crate::query_plan_exec::race::touch())
            .unwrap();
        assert_eq!(typed.commit_timeout(), Some(Duration::from_secs(60)));
    }

    #[tokio::test(start_paused = true)]
    async fn absolute_commit_deadline_counts_time_spent_staging() {
        let call = crate::QueryExecutionDeadline::from_timeout_milliseconds(10);
        let (mut transaction, state) =
            fixture(TransactionOptions::default().with_timeout(crate::QueryTimeout::NONE));
        let pending = transaction.stage(StagedQuery::new("write", true)).unwrap();
        tokio::time::advance(Duration::from_millis(11)).await;
        let error = transaction.commit_with_deadline(call).await.unwrap_err();
        assert_eq!(
            error.diagnostic().code().as_str(),
            "transaction_deadline_exceeded"
        );
        assert!(pending.get().is_err());
        assert!(
            state.lock().unwrap().events.is_empty(),
            "expired call must not open or write"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn absolute_commit_deadline_only_tightens_and_none_is_unbounded() {
        let now = tokio::time::Instant::now().into_std();
        let (transaction, _) = fixture(
            TransactionOptions::default().with_timeout(crate::QueryTimeout::from_milliseconds(10)),
        );
        let looser = crate::QueryExecutionDeadline::from_timeout_milliseconds(100);
        assert_eq!(
            transaction.commit_deadline(looser).unwrap().instant(),
            Some(now + Duration::from_millis(10))
        );
        let tighter = crate::QueryExecutionDeadline::from_timeout_milliseconds(1);
        assert_eq!(
            transaction.commit_deadline(tighter).unwrap().instant(),
            tighter.instant()
        );
        let none = crate::QueryExecutionDeadline::from_timeout(crate::QueryTimeout::NONE);
        assert!(
            transaction
                .commit_deadline(none)
                .unwrap()
                .instant()
                .is_some()
        );
        let (unbounded, _) =
            fixture(TransactionOptions::default().with_timeout(crate::QueryTimeout::NONE));
        assert_eq!(unbounded.commit_deadline(none).unwrap().instant(), None);
        assert_eq!(
            unbounded.commit_deadline(tighter).unwrap().instant(),
            tighter.instant()
        );
    }

    fn fixture(options: TransactionOptions) -> (Transaction, Arc<Mutex<State>>) {
        let state = Arc::new(Mutex::new(State::default()));
        (
            crate::Database::with_backend(Box::new(Fake(Arc::clone(&state))), "test")
                .transaction(options),
            state,
        )
    }
    fn iid_reference_stack(
        rows: usize,
    ) -> (
        Vec<StagedPlan>,
        Arc<type_bridge_contract::schema::DeclaredSchema>,
    ) {
        use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
        use type_bridge_contract::migration_assertion::{
            AssertionBinding, BindingId, QueryVariable,
        };
        use type_bridge_contract::query_plan::{
            InputColumn, InputColumnId, InputRow, QueryOperand, QueryOutput, QueryPattern,
        };
        use type_bridge_contract::query_plan::{
            Operation, PlanSpec, QueryPlan, Set, Stage, WriteReturns,
        };
        use type_bridge_contract::query_remote::StagedResultRef;
        use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};
        let schema = Arc::new(crate::query_plan_exec::race::schema());
        let account = TypeId::new(TypeKind::Entity, "account").unwrap();
        let root = BindingId::new(0).unwrap();
        let mut spec = PlanSpec {
            bindings: vec![AssertionBinding::new(
                root,
                QueryVariable::new("root").unwrap(),
            )],
            inputs: vec![],
            given_rows: None,
            operation: Operation::Rows,
            pipeline: vec![Stage::Match {
                patterns: vec![
                    QueryPattern::Isa {
                        binding: root,
                        type_id: account.clone(),
                        include_subtypes: false,
                    }
                    .into(),
                ],
            }],
            output: QueryOutput::Rows {
                columns: vec![root],
            },
            managed_semantics: crate::query_plan_exec::race::touch()
                .managed_semantics()
                .clone(),
            functions: vec![],
        };
        let source = QueryPlan::new(spec.clone(), &schema).unwrap();
        spec.inputs = vec![InputColumn::new(
            InputColumnId::new(0),
            QueryVariable::new("target_iid").unwrap(),
            ValueTypeTag::String,
            false,
        )];
        let Stage::Match { patterns } = &mut spec.pipeline[0] else {
            unreachable!()
        };
        patterns.push(
            QueryPattern::Iid {
                binding: root,
                iid: QueryOperand::Input {
                    column: InputColumnId::new(0),
                },
            }
            .into(),
        );
        spec.pipeline.push(Stage::Update {
            sets: vec![Set::Field {
                optional: false,
                owner: root,
                field: type_bridge_contract::schema::OwnsFactId::new(
                    account.clone(),
                    AttributeId::new("balance").unwrap(),
                )
                .unwrap(),
                operand: QueryOperand::Literal {
                    value: CanonicalValue::Long(7),
                },
            }],
        });
        spec.operation = Operation::Write {
            returns: WriteReturns::Rows,
        };
        let target = QueryPlan::new(spec, &schema).unwrap();
        (
            vec![
                StagedPlan::new(&source, vec![], &schema).unwrap(),
                StagedPlan::new_with_result_refs(
                    &target,
                    vec![InputRow::new(vec![None]); rows],
                    vec![StagedResultRef {
                        input: InputColumnId::new(0),
                        source_plan: 0,
                        source_column: 0,
                        expected_types: vec![account],
                    }],
                    &schema,
                )
                .unwrap(),
            ],
            schema,
        )
    }

    fn iid_reference_answer(iids: &[&str]) -> Vec<serde_json::Value> {
        iids.iter().map(|iid| serde_json::json!({"root": type_bridge_contract::query_remote::RemoteValue::Thing {
            iid: (*iid).into(), type_id: type_bridge_contract::id::TypeId::new(type_bridge_contract::id::TypeKind::Entity, "account").unwrap(),
        }})).collect()
    }

    fn hydration_stack(
        root_type: type_bridge_contract::id::TypeId,
        fetch: Option<QueryPlan>,
    ) -> (
        Vec<StagedPlan>,
        Arc<type_bridge_contract::schema::DeclaredSchema>,
    ) {
        use type_bridge_contract::{query_plan::PlanBuilder, query_remote::StagedHydration};
        let schema = Arc::new(crate::query_plan_exec::race::schema());
        let semantics = crate::query_plan_exec::race::purchase_template()
            .managed_semantics()
            .clone();
        let mut source = PlanBuilder::new();
        let root = source.exact(root_type.clone());
        source.returning(vec![root]);
        let source = source.build(&schema, semantics.clone()).unwrap();
        let fetch = fetch.unwrap_or_else(|| {
            let mut plan = PlanBuilder::new();
            let root = plan.exact(root_type);
            plan.fetch(root, vec![]);
            plan.build(&schema, semantics).unwrap()
        });
        (
            vec![
                StagedPlan::new(&source, vec![], &schema).unwrap(),
                StagedPlan::new_with_hydration(
                    &fetch,
                    StagedHydration {
                        source_plan: 0,
                        source_column: 0,
                        provider_bytes: None,
                    },
                    &schema,
                )
                .unwrap(),
            ],
            schema,
        )
    }

    #[tokio::test]
    async fn hydration_meters_the_combined_answer_before_resolving() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        let doctor = TypeId::new(TypeKind::Entity, "doctor").unwrap();
        let (entries, schema) = hydration_stack(doctor.clone(), None);
        let ids: Vec<_> = (0..400).map(|i| format!("0x{i:04x}")).collect();
        let (mut tx, state) = fixture(TransactionOptions::default().with_answer_limits(
            BoundedAnswerLimits {
                max_bytes: 215_000,
                ..Default::default()
            },
        ));
        {
            let mut state = state.lock().unwrap();
            state.row_values = Some(ids.iter().map(|iid| serde_json::json!({"doctor":
                type_bridge_contract::query_remote::RemoteValue::Thing { iid: iid.clone(), type_id: doctor.clone() }
            })).collect());
            state.snapshot_batches = ids.chunks(256).map(|chunk| chunk.iter().map(|iid|
                serde_json::json!({"_iid":iid,"_type":"doctor","attributes":{"name":"x".repeat(700)}})
            ).collect()).collect();
        }
        let pending = tx.stage_plan_stack(entries, schema).unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(
            error.diagnostic().code().as_str(),
            type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT.as_str(),
            "{error:?}"
        );
        assert!(state.lock().unwrap().snapshot_batches.is_empty());
        assert!(pending[1].get().is_err());
    }

    #[tokio::test]
    async fn hydration_retains_multiple_role_players_for_one_relation() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        let purchase = TypeId::new(TypeKind::Relation, "purchase").unwrap();
        let (entries, schema) = hydration_stack(
            purchase.clone(),
            Some(crate::query_plan_exec::race::purchase_fetch()),
        );
        let (mut tx, state) = fixture(Default::default());
        {
            let mut state = state.lock().unwrap();
            state.row_values = Some(vec![serde_json::json!({"purchase":
                type_bridge_contract::query_remote::RemoteValue::Thing { iid: "0x01".into(), type_id: purchase }
            })]);
            state.snapshot_documents = Some(vec![serde_json::json!({
                "_iid":"0x01","_type":"purchase","attributes":{},
                "_role_0_players":[
                    {"_iid":"0x10", "_type":"account", "attributes":{}},
                    {"_iid":"0x20", "_type":"account", "attributes":{}}
                ],
                "_role_1_players":[],
            })]);
        }
        let pending = tx.stage_plan_stack(entries, schema).unwrap();
        tx.commit().await.unwrap();
        let result = pending[1].get().unwrap();
        let PlanAnswer::Documents(documents) = result.as_ref() else {
            panic!("expected documents")
        };
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0]["_role_0_players"][0]["_iid"], "0x10");
        assert_eq!(documents[0]["_role_0_players"][1]["_iid"], "0x20");
    }

    #[tokio::test]
    async fn staged_iid_refs_bind_broadcasts_and_zips_on_the_existing_commit_path() {
        for given in [false, true] {
            for (ids, templates) in [(vec!["0x10"], 3), (vec!["0x10", "0x20"], 2)] {
                let (mut tx, state) = fixture(Default::default());
                {
                    let mut state = state.lock().unwrap();
                    state.given = given;
                    state.row_values = Some(iid_reference_answer(&ids));
                }
                let (stack, schema) = iid_reference_stack(templates);
                let pending = tx.stage_plan_stack(stack, schema).unwrap();
                assert!(
                    pending
                        .iter()
                        .all(|answer| matches!(answer.get(), Err(PendingError::NotCommitted)))
                );
                tx.commit().await.unwrap();
                assert!(pending.iter().all(|answer| answer.get().is_ok()));
                let state = state.lock().unwrap();
                assert_eq!(state.kinds, [TxType::Write]);
                assert_eq!((state.visible_writes, state.pending_writes), (1, 0));
                if given {
                    let expected = (0..templates)
                        .map(|index| {
                            vec![super::super::backend::GivenValue::String(
                                ids[if ids.len() == 1 { 0 } else { index }].into(),
                            )]
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(state.given_payloads[0].rows, expected);
                } else {
                    assert!(state.given_payloads.is_empty());
                    for iid in ids {
                        assert!(state.events[1].contains(iid));
                    }
                }
                assert_eq!(&state.events[state.events.len() - 2..], ["commit", "close"]);
            }
        }
    }

    #[tokio::test]
    async fn a_missing_iid_ref_rolls_back_prior_writes_before_target_dispatch() {
        let (mut tx, state) = fixture(Default::default());
        state.lock().unwrap().given = true;
        tx.stage(StagedQuery::new("earlier-write", true)).unwrap();
        let (stack, schema) = iid_reference_stack(1);
        let pending = tx.stage_plan_stack(stack, schema).unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(error.op_index, Some(2));
        assert_eq!(
            error.diagnostic().code().as_str(),
            "query_stage_result_ref_missing"
        );
        assert!(pending.iter().all(|answer| answer.get().is_err()));
        let state = state.lock().unwrap();
        assert!(state.given_payloads.is_empty());
        assert_eq!((state.visible_writes, state.pending_writes), (0, 0));
        assert_eq!(
            &state.events[state.events.len() - 2..],
            ["rollback", "close"]
        );
    }

    #[tokio::test]
    async fn a_later_failure_never_publishes_an_iid_ref_write() {
        let (mut tx, state) = fixture(Default::default());
        {
            let mut state = state.lock().unwrap();
            state.given = true;
            state.row_values = Some(iid_reference_answer(&["0x10"]));
        }
        let (stack, schema) = iid_reference_stack(1);
        let pending = tx.stage_plan_stack(stack, schema).unwrap();
        tx.stage(StagedQuery::new("fail", true)).unwrap();
        assert_eq!(tx.commit().await.unwrap_err().op_index, Some(2));
        assert!(pending.iter().all(|answer| answer.get().is_err()));
        let state = state.lock().unwrap();
        assert_eq!((state.visible_writes, state.pending_writes), (0, 0));
        assert_eq!(
            &state.events[state.events.len() - 3..],
            ["fail", "rollback", "close"]
        );
    }

    #[tokio::test]
    async fn proxy_iid_refs_preserve_authored_bytes_and_rebase_after_earlier_plans() {
        use type_bridge_contract::query_remote::{
            CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_WRITE, CAP_QUERY_STAGE_RESULT_REF,
            StagedAnswer, StagedOutcome, StagedReply, StagedRequestSpec,
        };
        use type_bridge_contract::query_remote::{
            RemoteCapabilities, RemoteExecutorBinding, RemoteValue,
        };
        for prefix in [false, true] {
            let (stack, schema) = iid_reference_stack(3);
            let mut expected = Vec::new();
            if prefix {
                expected.push(stack[0].clone());
            }
            expected.extend(
                stack
                    .iter()
                    .cloned()
                    .map(|entry| entry.rebase_result_refs(u32::from(prefix)).unwrap()),
            );
            let mut capabilities =
                type_bridge_contract::query_plan::query_plan_capability_vocabulary();
            for cap in [
                CAP_QUERY_REMOTE_STAGED,
                CAP_QUERY_REMOTE_WRITE,
                CAP_QUERY_STAGE_RESULT_REF,
            ] {
                capabilities
                    .insert(type_bridge_contract::capability::CapabilityId::new(cap).unwrap());
            }
            let signer = Arc::new(
                crate::remote_signing::RemoteReplySigningKey::from_secret_bytes([0x46; 32]),
            );
            let advertisement = RemoteCapabilities::new(
                capabilities,
                RemoteExecutorBinding::new("proxy-iid-ref-tests", "epoch-00000000001").unwrap(),
                signer.public_key(),
            )
            .with_query_limits(type_bridge_contract::limits::QueryLimits::PLAN)
            .unwrap();
            let ad_bytes = advertisement.encode().unwrap();
            let calls = Arc::new(Mutex::new(0));
            let recorded = Arc::clone(&calls);
            let captured_schema = Arc::clone(&schema);
            let exchange: super::super::staged_proxy::StagedExchangeFn = Arc::new(move |bytes| {
                let schema = Arc::clone(&captured_schema);
                let ad = advertisement.clone();
                let signer = Arc::clone(&signer);
                let expected = expected.clone();
                let recorded = Arc::clone(&recorded);
                Box::pin(async move {
                    *recorded.lock().unwrap() += 1;
                    let request = StagedRequest::decode(&bytes, &schema, &ad).unwrap();
                    let manual = StagedRequest::new(
                        StagedRequestSpec {
                            nonce: request.nonce().to_owned(),
                            kind: Some(request.kind()),
                            limits: request.limits(),
                            prepared_at_unix_ms: request.expires_at_unix_ms()
                                - request.limits().admission_window_milliseconds,
                            plans: expected,
                        },
                        &schema,
                        &ad,
                    )
                    .unwrap();
                    assert_eq!(bytes, manual.encode().unwrap());
                    assert_eq!(
                        request.plans().last().unwrap().result_refs()[0].source_plan,
                        u32::from(prefix)
                    );
                    assert!(
                        request
                            .plans()
                            .last()
                            .unwrap()
                            .rows()
                            .iter()
                            .all(|row| row.values()[0].is_none())
                    );
                    let answers = request
                        .plans()
                        .iter()
                        .map(|_| StagedAnswer::Rows {
                            rows: vec![vec![RemoteValue::Thing {
                                iid: "0x10".into(),
                                type_id: type_bridge_contract::id::TypeId::new(
                                    type_bridge_contract::id::TypeKind::Entity,
                                    "account",
                                )
                                .unwrap(),
                            }]],
                        })
                        .collect();
                    Ok(
                        StagedReply::new(&request, StagedOutcome::Committed, answers)
                            .unwrap()
                            .encode_signed(&request, &ad, signer.as_ref())
                            .unwrap(),
                    )
                })
            });
            let mut tx = Transaction::over_proxy(
                schema.as_ref().clone(),
                &ad_bytes,
                exchange,
                Default::default(),
            )
            .unwrap();
            let earlier = prefix.then(|| tx.stage_plan(stack[0].plan()).unwrap());
            let pending = tx.stage_plan_stack(stack, schema).unwrap();
            assert!(
                pending
                    .iter()
                    .all(|answer| matches!(answer.get(), Err(PendingError::NotCommitted)))
            );
            tx.commit().await.unwrap();
            assert_eq!(*calls.lock().unwrap(), 1);
            assert!(pending.iter().all(|answer| answer.get().is_ok()));
            if let Some(earlier) = earlier {
                assert!(earlier.get().is_ok());
            }
        }
    }

    #[test]
    fn invalid_iid_ref_graph_never_opens_or_leaves_a_partial_staged_block() {
        let (mut tx, state) = fixture(Default::default());
        let (mut stack, schema) = iid_reference_stack(1);
        let invalid = stack.pop().unwrap().rebase_result_refs(1).unwrap();
        stack.push(invalid);
        let error = tx.stage_plan_stack(stack, schema).err().unwrap();
        let PendingError::InvalidPlan(diagnostic) = error else {
            panic!("invalid result reference graph")
        };
        assert_eq!(diagnostic.code().as_str(), "query_stage_result_ref_order");
        assert!(tx.stack.0.is_empty());
        assert!(state.lock().unwrap().events.is_empty());
        assert!(state.lock().unwrap().kinds.is_empty());
    }

    fn model_fetch_stack(
        registry: &DescriptorRegistry,
    ) -> Arc<crate::match_request::PlanFetchStack> {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        let authority =
            crate::match_request::descriptor_plan::MatchRequestAdapterAuthority::from_registry(
                registry,
            )
            .unwrap();
        let mut builder = PlanBuilder::new();
        let thing = builder.exact(TypeId::new(TypeKind::Entity, "person").unwrap());
        builder.fetch(thing, vec![]);
        let plan = builder
            .build(
                authority.declared(),
                authority
                    .context()
                    .managed_state()
                    .managed_semantic_schema()
                    .clone(),
            )
            .unwrap();
        Arc::new(
            crate::match_request::build_plan_fetch_stack(
                registry,
                &plan,
                &[(
                    thing,
                    crate::match_request::DescriptorId::new("entity:person"),
                )],
            )
            .unwrap(),
        )
    }

    #[tokio::test]
    async fn fetch_groups_resolve_before_commit_and_publish_one_owned_proof() {
        for fail in [false, true] {
            let registry = Arc::new(DescriptorRegistry::new());
            registry
                .register_entity(crate::_descriptor::EntityDescriptor {
                    type_name: "person".into(),
                    is_abstract: false,
                    parent_type: None,
                    owned_attributes: vec![],
                    doc: None,
                    meta: Default::default(),
                })
                .unwrap();
            let source = model_fetch_stack(&registry);
            let (mut tx, state) = fixture(TransactionOptions::default());
            state.lock().unwrap().snapshot_documents = Some(vec![
                serde_json::json!({"_iid":"0x01", "_type":"person", "attributes":{}}),
            ]);
            let write = tx.stage(StagedQuery::new("earlier-write", true)).unwrap();
            let first = tx
                .stage_plan_fetch(
                    Arc::clone(&source),
                    Arc::clone(&registry),
                    Default::default(),
                )
                .unwrap();
            let second = tx
                .stage_plan_fetch(
                    Arc::clone(&source),
                    Arc::clone(&registry),
                    crate::QueryExecutionResourceLimits {
                        items: if fail { 1 } else { 10 },
                        ..Default::default()
                    },
                )
                .unwrap();
            for item in &tx.stack.0[1..] {
                let Slot::Plan { plan, .. } = &item.slot else {
                    panic!("plan slot")
                };
                assert!(std::ptr::eq(plan.plan().unwrap(), &source.plans()[0]));
            }
            crate::query_plan_exec::take_document_validation_count();
            assert!(matches!(first.get(), Err(PendingError::NotCommitted)));
            let outcome = tx.commit().await;
            assert_eq!(crate::query_plan_exec::take_document_validation_count(), 2);
            let events = state.lock().unwrap().events.clone();
            if fail {
                assert_eq!(
                    outcome.unwrap_err().diagnostic().code().as_str(),
                    type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT.as_str()
                );
                assert_eq!(&events[3..], ["rollback", "close"]);
                for pending in [&first, &second] {
                    let error = pending.get().err().unwrap();
                    assert_eq!(
                        error.diagnostic().unwrap().code().as_str(),
                        type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT.as_str()
                    );
                }
                assert!(write.get().is_err());
            } else {
                outcome.unwrap();
                assert_eq!(&events[3..], ["commit", "close"]);
                assert!(write.get().is_ok());
                let proof = first.get().unwrap();
                assert!(Arc::ptr_eq(&proof, &first.get().unwrap()));
                assert_eq!(proof.model_rows(), &[0]);
                assert_eq!(
                    proof.model_ordinal(
                        0,
                        type_bridge_contract::migration_assertion::BindingId::new(0).unwrap()
                    ),
                    Some((0, 0))
                );
                assert!(second.get().is_ok());
                tx.commit().await.unwrap();
                assert!(Arc::ptr_eq(&proof, &first.get().unwrap()));
            }
        }
    }

    #[tokio::test]
    async fn bulk_correlation_runs_once_per_answer_for_direct_and_verified_proxy_replies() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tracing::instrument::WithSubscriber;
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        for proxy in [false, true] {
            let (remote, registry, _) = proxy_match_fixture(Default::default(), false, None);
            let authority =
                crate::match_request::descriptor_plan::MatchRequestAdapterAuthority::from_registry(
                    &registry,
                )
                .unwrap();
            let mut builder = PlanBuilder::new();
            let person = builder.insert(TypeId::new(TypeKind::Entity, "person").unwrap());
            builder
                .bind_model_rows(person, vec![vec![], vec![]])
                .fetch_held(person, vec![]);
            let plans = Arc::new(
                builder
                    .build_plans(
                        authority.declared(),
                        authority
                            .context()
                            .managed_state()
                            .managed_semantic_schema()
                            .clone(),
                        false,
                        type_bridge_contract::split::SplitLimits::CANONICAL,
                    )
                    .unwrap(),
            );
            assert_eq!(plans.plans().len(), 2);
            let mut tx = if proxy {
                remote
            } else {
                let (tx, state) = fixture(Default::default());
                state.lock().unwrap().snapshot_documents = Some(vec![
                    serde_json::json!({"_iid":"0x01", "_type":"person", "attributes":{}}),
                ]);
                tx
            };
            let pending = tx.stage_plans(Arc::clone(&plans), true).unwrap();
            let count = Arc::new(AtomicUsize::new(0));
            let observed = Arc::clone(&count);
            let dispatch = crate::debug::dispatch(Arc::new(move |event| {
                if event.name == "type_bridge.plan.correlate" {
                    observed.fetch_add(1, Ordering::Relaxed);
                }
            }));
            tx.commit().with_subscriber(dispatch.clone()).await.unwrap();
            assert_eq!(count.load(Ordering::Relaxed), 2, "proxy={proxy}");
            let answers = pending
                .iter()
                .map(Pending::get)
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let correlations = pending
                .iter()
                .map(Pending::correlation)
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert!(correlations.iter().all(Option::is_some));
            let merged = tracing::dispatcher::with_default(&dispatch, || {
                merge_plan_answers(&plans, &answers, &correlations)
            })
            .unwrap();
            assert!(
                matches!(merged.as_ref(), PlanAnswer::Documents(documents) if documents.len() == 2)
            );
            assert_eq!(
                count.load(Ordering::Relaxed),
                2,
                "merging repeated correlation, proxy={proxy}"
            );
        }
    }

    #[tokio::test]
    async fn bulk_fetch_group_correlates_once_before_commit_and_empty_bulk_uses_no_provider() {
        use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::schema::OwnsFactId;
        use type_bridge_contract::value::{CanonicalString, CanonicalValue};
        for empty in [false, true] {
            let (registry, _) = crate::plan_adapter_tests::generic_model_selection(&[0, 1], false);
            let authority =
                crate::match_request::descriptor_plan::MatchRequestAdapterAuthority::from_registry(
                    &registry,
                )
                .unwrap();
            let mut builder = PlanBuilder::new();
            let type_id = TypeId::new(TypeKind::Entity, "person").unwrap();
            let thing = builder.insert(type_id.clone());
            let field = OwnsFactId::new(type_id, AttributeId::new("person-name").unwrap()).unwrap();
            let names = if empty {
                vec![]
            } else {
                vec!["Alice", "Bob", "Carol"]
            };
            builder.bind_model_rows(
                thing,
                names
                    .iter()
                    .map(|name| {
                        vec![(
                            field.clone(),
                            CanonicalValue::String(CanonicalString::new(*name).unwrap()),
                        )]
                    })
                    .collect(),
            );
            builder.fetch_held(thing, vec![]);
            let built = builder
                .build_plans(
                    authority.declared(),
                    authority
                        .context()
                        .managed_state()
                        .managed_semantic_schema()
                        .clone(),
                    false,
                    type_bridge_contract::split::SplitLimits::new(2, usize::MAX),
                )
                .unwrap();
            let source = Arc::new(
                crate::match_request::build_bulk_plan_fetch_stack(
                    &registry,
                    built,
                    (
                        thing,
                        crate::match_request::DescriptorId::new("entity:person"),
                    ),
                )
                .unwrap(),
            );
            assert_eq!(source.plans().len(), if empty { 0 } else { 2 });
            let (mut tx, state) = fixture(Default::default());
            state.lock().unwrap().given = true;
            let document = |iid, name| serde_json::json!({"_iid":iid,"_type":"person","attributes":{"person-name":name}});
            state.lock().unwrap().snapshot_batches = [
                vec![document("0x02", "Bob"), document("0x01", "Alice")],
                vec![document("0x03", "Carol")],
            ]
            .into();
            let pending = tx
                .stage_plan_fetch(source, registry, Default::default())
                .unwrap();
            assert!(matches!(pending.get(), Err(PendingError::NotCommitted)));
            crate::query_plan_exec::take_document_validation_count();
            tx.commit().await.unwrap();
            assert_eq!(
                crate::query_plan_exec::take_document_validation_count(),
                names.len()
            );
            let result = pending.get().unwrap();
            let PlanAnswer::Documents(documents) = result.selection() else {
                panic!("model documents")
            };
            assert_eq!(documents.len(), names.len());
            assert_eq!(result.model_rows().len(), names.len());
            for (document, name) in documents.iter().zip(names) {
                assert_eq!(document["attributes"]["person-name"], name);
            }
            if empty {
                assert!(state.lock().unwrap().events.is_empty());
            } else {
                assert_eq!(&state.lock().unwrap().events[2..], ["commit", "close"]);
            }
        }
    }

    #[tokio::test]
    async fn bulk_put_sends_every_row_and_answers_what_typedb_answers() {
        use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::schema::OwnsFactId;
        use type_bridge_contract::value::{CanonicalString, CanonicalValue};
        let (registry, _) = crate::plan_adapter_tests::generic_model_selection(&[0, 1], false);
        let authority =
            crate::match_request::descriptor_plan::MatchRequestAdapterAuthority::from_registry(
                &registry,
            )
            .unwrap();
        let mut builder = PlanBuilder::new();
        let type_id = TypeId::new(TypeKind::Entity, "person").unwrap();
        let thing = builder.put(type_id.clone());
        let field = OwnsFactId::new(type_id, AttributeId::new("person-name").unwrap()).unwrap();
        let names = ["Alice", "Alice", "Bob"];
        builder.bind_model_rows(
            thing,
            names
                .iter()
                .map(|name| {
                    vec![(
                        field.clone(),
                        CanonicalValue::String(CanonicalString::new(*name).unwrap()),
                    )]
                })
                .collect(),
        );
        builder.fetch_held(thing, vec![]);
        let built = builder
            .build_plans(
                authority.declared(),
                authority
                    .context()
                    .managed_state()
                    .managed_semantic_schema()
                    .clone(),
                false,
                type_bridge_contract::split::SplitLimits::new(3, usize::MAX),
            )
            .unwrap();
        // Every row is sent, the repeated Alice too: one statement of three.
        assert_eq!(built.plans().len(), 1);
        assert_eq!(built.plans()[0].given_rows().map(<[_]>::len), Some(3));
        let source = Arc::new(
            crate::match_request::build_bulk_plan_fetch_stack(
                &registry,
                built,
                (
                    thing,
                    crate::match_request::DescriptorId::new("entity:person"),
                ),
            )
            .unwrap(),
        );
        let (mut tx, state) = fixture(Default::default());
        state.lock().unwrap().given = true;
        let document = |iid, name| serde_json::json!({"_iid":iid,"_type":"person","attributes":{"person-name":name}});
        // Each Alice row puts its own Alice, as TypeDB's put does not see
        // what it put for an earlier row; two stored people are named Bob,
        // and the put matches both.
        state.lock().unwrap().snapshot_batches = [vec![
            document("0x04", "Alice"),
            document("0x05", "Alice"),
            document("0x02", "Bob"),
            document("0x03", "Bob"),
        ]]
        .into();
        let pending = tx
            .stage_plan_fetch(source, registry, Default::default())
            .unwrap();
        tx.commit().await.unwrap();
        let result = pending.get().unwrap();
        let PlanAnswer::Documents(documents) = result.selection() else {
            panic!("model documents")
        };
        let iids: Vec<_> = documents
            .iter()
            .map(|document| document["_iid"].clone())
            .collect();
        // What the provider answers, in its order.
        assert_eq!(iids, ["0x04", "0x05", "0x02", "0x03"]);
        assert_eq!(result.model_rows(), &[0, 1, 2, 3]);
    }

    #[tokio::test]
    async fn authored_ordered_model_fetch_refuses_population_before_commit_and_rolls_back_all_writes()
     {
        use crate::_descriptor::{OwnedAttributeDescriptor, RoleDescriptor, TypeDescriptor};
        use crate::match_request::{DescriptorId, MatchResult, SlotValue};
        use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::query_plan::QueryOperand;
        use type_bridge_contract::schema::OwnsFactId;
        use type_bridge_contract::value::CanonicalValue;
        for ordered in [false, true] {
            for populated in [false, true] {
                let (original, _) = crate::plan_adapter_tests::generic_model_selection(&[0], false);
                let registry = Arc::new(DescriptorRegistry::new());
                for descriptor in original.snapshot() {
                    match descriptor {
                        TypeDescriptor::Entity(entity) => {
                            registry.register_entity(entity).unwrap();
                        }
                        TypeDescriptor::Relation(mut relation) => {
                            if relation.type_name == "employment" {
                                relation.roles[0].ordered = ordered;
                                relation.roles.push(RoleDescriptor {
                                    role_name: "anchor".into(),
                                    player_type_names: vec!["person".into()],
                                    cardinality: Some((1, Some(1))),
                                    ..Default::default()
                                });
                                relation.owned_attributes.push(OwnedAttributeDescriptor {
                                    field_name: "status".into(),
                                    attr_name: "status".into(),
                                    value_type: crate::ValueType::Long,
                                    annotations: vec![],
                                    is_optional: true,
                                    is_ordered: false,
                                    doc: None,
                                    meta: Default::default(),
                                });
                            }
                            registry.register_relation(relation).unwrap();
                        }
                    }
                }
                let authority = crate::match_request::descriptor_plan::MatchRequestAdapterAuthority::from_registry(&registry).unwrap();
                let employment = TypeId::new(TypeKind::Relation, "employment").unwrap();
                let mut builder = PlanBuilder::new();
                let thing = builder.exact(employment.clone());
                builder.update(
                    thing,
                    OwnsFactId::new(employment, AttributeId::new("status").unwrap()).unwrap(),
                    QueryOperand::Literal {
                        value: CanonicalValue::Long(2),
                    },
                );
                builder.fetch_held(
                    thing,
                    ["anchor", "worker"]
                        .into_iter()
                        .map(|name| RoleId::new("employment", name).unwrap())
                        .collect(),
                );
                let plan = builder
                    .build(
                        authority.declared(),
                        authority
                            .context()
                            .managed_state()
                            .managed_semantic_schema()
                            .clone(),
                    )
                    .unwrap();
                plan.validate_model_projection().unwrap();
                assert!(plan.writes());
                let source = Arc::new(
                    crate::match_request::build_plan_fetch_stack(
                        &registry,
                        &plan,
                        &[(thing, DescriptorId::new("relation:employment"))],
                    )
                    .unwrap(),
                );
                assert_eq!(source.plans().len(), 1);
                let (mut tx, state) = fixture(Default::default());
                // The write's values travel as parameters.
                state.lock().unwrap().given = true;
                let mut document = serde_json::json!({
                    "_iid":"0x20", "_type":"employment", "attributes":{"status":2},
                    "_role_0_players":[{"_iid":"0x01", "_type":"person", "attributes":{"person-name":"Alice"}}],
                    "_role_1_players":[],
                });
                if populated {
                    document["_role_1_players"] = serde_json::json!([{
                        "_iid":"0x02", "_type":"person", "attributes":{"person-name":"Bob"}
                    }]);
                }
                state.lock().unwrap().snapshot_documents = Some(vec![document]);
                let earlier = tx.stage(StagedQuery::new("earlier-write", true)).unwrap();
                let pending = tx
                    .stage_plan_fetch(source, registry, Default::default())
                    .unwrap();
                assert!(matches!(pending.get(), Err(PendingError::NotCommitted)));
                let outcome = tx.commit().await;
                let recorded = state.lock().unwrap();
                assert_eq!(recorded.kinds, [TxType::Write]);
                assert_eq!(recorded.pending_writes, 0);
                if ordered && populated {
                    let error = outcome.unwrap_err();
                    assert_eq!(
                        error.diagnostic().code().as_str(),
                        "query_plan_hydration_ordered_role"
                    );
                    assert_eq!(recorded.visible_writes, 0);
                    assert!(!recorded.events.iter().any(|event| event == "commit"));
                    assert_eq!(
                        &recorded.events[recorded.events.len() - 2..],
                        ["rollback", "close"]
                    );
                    assert!(earlier.get().is_err());
                    assert_eq!(
                        pending
                            .get()
                            .err()
                            .unwrap()
                            .diagnostic()
                            .unwrap()
                            .code()
                            .as_str(),
                        "query_plan_hydration_ordered_role"
                    );
                } else {
                    outcome.unwrap();
                    assert_eq!(recorded.visible_writes, 2);
                    assert_eq!(
                        &recorded.events[recorded.events.len() - 2..],
                        ["commit", "close"]
                    );
                    earlier.get().unwrap();
                    let result = pending.get().unwrap();
                    let MatchResult::Rows { rows } =
                        result.result().for_request(result.request()).unwrap()
                    else {
                        panic!("model rows")
                    };
                    let SlotValue::One(model) = &rows[0].slots()[0] else {
                        panic!("one model")
                    };
                    let workers = model
                        .roles()
                        .iter()
                        .find(|role| role.role().name == "worker")
                        .unwrap()
                        .players();
                    assert_eq!(workers.len(), usize::from(populated));
                }
            }
        }
    }

    #[tokio::test]
    async fn mixed_fetch_group_seals_duplicates_and_rejects_unmatched_documents_before_commit() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::migration_assertion::BindingId;
        use type_bridge_contract::query_remote::RemoteValue;
        use type_bridge_contract::value::CanonicalValue;
        for fail in [false, true] {
            let (registry, plan) =
                crate::plan_adapter_tests::generic_model_selection(&[0, 1], false);
            let source = Arc::new(
                crate::match_request::build_plan_fetch_stack(
                    &registry,
                    &plan,
                    &[(
                        BindingId::new(0).unwrap(),
                        crate::match_request::DescriptorId::new("entity:person"),
                    )],
                )
                .unwrap(),
            );
            assert!(source.plans().len() > 1);
            let (mut tx, state) = fixture(Default::default());
            let row = serde_json::json!({
                "b0": RemoteValue::Thing { iid: "0x01".into(), type_id: TypeId::new(TypeKind::Entity, "person").unwrap() },
                "b1": RemoteValue::Value { value: CanonicalValue::Long(7) },
            });
            state.lock().unwrap().row_values = Some(vec![row.clone(), row]);
            state.lock().unwrap().snapshot_documents = Some(vec![serde_json::json!({
                "_iid": if fail { "0x02" } else { "0x01" }, "_type":"person", "attributes":{"person-name":"Alice"}
            })]);
            let write = tx.stage(StagedQuery::new("earlier-write", true)).unwrap();
            let pending = tx
                .stage_plan_fetch(source, registry, Default::default())
                .unwrap();
            crate::query_plan_exec::take_document_validation_count();
            let outcome = tx.commit().await;
            assert_eq!(crate::query_plan_exec::take_document_validation_count(), 1);
            let events = state.lock().unwrap().events.clone();
            if fail {
                let error = outcome.unwrap_err();
                assert_eq!(
                    error.diagnostic().code().as_str(),
                    "selected_root_set_mismatch"
                );
                assert_eq!(&events[events.len() - 2..], ["rollback", "close"]);
                assert!(write.get().is_err());
                assert_eq!(
                    pending
                        .get()
                        .err()
                        .unwrap()
                        .diagnostic()
                        .unwrap()
                        .code()
                        .as_str(),
                    "selected_root_set_mismatch"
                );
            } else {
                outcome.unwrap();
                assert_eq!(&events[events.len() - 2..], ["commit", "close"]);
                let result = pending.get().unwrap();
                assert_eq!(result.model_rows(), &[0, 0]);
                assert_eq!(result.columns().len(), 2);
                assert!(matches!(
                    result.cell(1, BindingId::new(0).unwrap()),
                    Some(crate::match_request::PlanFetchCell::Model { row: 0, slot: 0 })
                ));
                assert!(matches!(
                    result.cell(1, BindingId::new(1).unwrap()),
                    Some(crate::match_request::PlanFetchCell::Scalar(
                        CanonicalValue::Long(7)
                    ))
                ));
                assert!(result.cell(2, BindingId::new(1).unwrap()).is_none());

                assert_eq!(
                    result.model_ordinal(1, BindingId::new(0).unwrap()),
                    Some((0, 0))
                );
                assert!(matches!(result.selection(), PlanAnswer::Rows(rows) if rows.len() == 2));
            }
        }
    }

    #[tokio::test]
    async fn proxy_fetch_group_limits_reach_the_adapter_before_commit() {
        let (mut tx, registry, committed) = proxy_match_fixture(Default::default(), false, None);
        let registry = Arc::new(registry);
        let source = model_fetch_stack(&registry);
        let first = tx
            .stage_plan_fetch(
                Arc::clone(&source),
                Arc::clone(&registry),
                Default::default(),
            )
            .unwrap();
        let pending = tx
            .stage_plan_fetch(
                source,
                registry,
                crate::QueryExecutionResourceLimits {
                    items: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(
            error.diagnostic().code().as_str(),
            type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT.as_str()
        );
        assert_eq!(*committed.lock().unwrap(), 0);
        assert!(first.get().is_err());
        assert_eq!(
            pending
                .get()
                .err()
                .unwrap()
                .diagnostic()
                .unwrap()
                .code()
                .as_str(),
            type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT.as_str()
        );
    }

    #[tokio::test]
    async fn proxy_fetch_group_default_statements_do_not_cap_the_whole_transaction() {
        for statements in [None, Some(3)] {
            let (mut tx, registry, committed) =
                proxy_match_fixture(Default::default(), false, None);
            let registry = Arc::new(registry);
            let source = model_fetch_stack(&registry);
            let pending = (0..4)
                .map(|_| {
                    tx.stage_plan_fetch(
                        Arc::clone(&source),
                        Arc::clone(&registry),
                        crate::QueryExecutionResourceLimits {
                            statements,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let outcome = tx.commit().await;
            if statements.is_none() {
                outcome.unwrap();
                assert_eq!(*committed.lock().unwrap(), 1);
                for answer in pending {
                    assert_eq!(answer.get().unwrap().model_rows(), &[0]);
                }
            } else {
                assert_eq!(
                    outcome.unwrap_err().diagnostic().code().as_str(),
                    type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str()
                );
                assert_eq!(*committed.lock().unwrap(), 0);
                for answer in pending {
                    assert_eq!(
                        answer
                            .get()
                            .err()
                            .unwrap()
                            .diagnostic()
                            .unwrap()
                            .code()
                            .as_str(),
                        type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str()
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn proxy_fetch_groups_publish_together_or_leave_all_pending_unknown() {
        for fail in [false, true] {
            let (mut tx, registry, committed) = proxy_match_fixture(
                TransactionOptions::default().with_kind(TransactionKind::Write),
                fail,
                None,
            );
            let registry = Arc::new(registry);
            let source = model_fetch_stack(&registry);
            let ordinary = tx
                .stage_match(&registry, proxy_count_request(&registry))
                .unwrap();
            let first = tx
                .stage_plan_fetch(
                    Arc::clone(&source),
                    Arc::clone(&registry),
                    Default::default(),
                )
                .unwrap();
            let second = tx
                .stage_plan_fetch(
                    source,
                    registry,
                    crate::QueryExecutionResourceLimits {
                        items: 10,
                        ..Default::default()
                    },
                )
                .unwrap();
            let outcome = tx.commit().await;
            assert_eq!(*committed.lock().unwrap(), 1);
            if fail {
                assert_eq!(
                    outcome.unwrap_err().diagnostic().code().as_str(),
                    "commit_outcome_unknown"
                );
                assert_eq!(
                    ordinary
                        .get()
                        .err()
                        .unwrap()
                        .diagnostic()
                        .unwrap()
                        .code()
                        .as_str(),
                    "commit_outcome_unknown"
                );
                for pending in [&first, &second] {
                    assert_eq!(
                        pending
                            .get()
                            .err()
                            .unwrap()
                            .diagnostic()
                            .unwrap()
                            .code()
                            .as_str(),
                        "commit_outcome_unknown"
                    );
                }
            } else {
                outcome.unwrap();
                assert!(ordinary.get().is_ok());
                let proof = first.get().unwrap();
                assert!(Arc::ptr_eq(&proof, &first.get().unwrap()));
                assert_eq!(proof.model_rows(), &[0]);
                assert!(second.get().is_ok());
            }
        }
    }

    #[test]
    fn fetch_group_rollback_close_and_drop_resolve_every_pending() {
        for action in [0, 1, 2] {
            let registry = Arc::new(DescriptorRegistry::new());
            registry
                .register_entity(crate::_descriptor::EntityDescriptor {
                    type_name: "person".into(),
                    is_abstract: false,
                    parent_type: None,
                    owned_attributes: vec![],
                    doc: None,
                    meta: Default::default(),
                })
                .unwrap();
            let source = model_fetch_stack(&registry);
            let (mut tx, state) = fixture(Default::default());
            let pending = tx
                .stage_plan_fetch(source, registry, Default::default())
                .unwrap();
            match action {
                0 => tx.rollback().unwrap(),
                1 => tx.close().unwrap(),
                _ => drop(tx),
            }
            assert!(matches!(
                pending.get(),
                Err(PendingError::RolledBack | PendingError::Closed)
            ));
            assert!(state.lock().unwrap().events.is_empty());
        }
    }

    #[test]
    fn shared_plan_stage_retains_the_original_batch_allocation() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let source = Arc::new(vec![crate::query_plan_exec::race::stock_read(
            type_bridge_contract::query_plan::Operation::Rows,
        )]);
        tx.stage_shared_plan(Arc::clone(&source), 0).unwrap();
        assert_eq!(Arc::strong_count(&source), 2);
        let Slot::Plan { plan, .. } = &tx.stack.0[0].slot else {
            panic!("plan slot");
        };
        assert!(std::ptr::eq(plan.plan().unwrap(), &source[0]));
        assert!(state.lock().unwrap().events.is_empty());
        assert!(matches!(
            tx.stage_shared_plan(Arc::clone(&source), 1),
            Err(PendingError::InvalidPlan(_))
        ));
        assert_eq!(Arc::strong_count(&source), 2);
    }

    #[test]
    fn authored_batch_retains_the_original_source_for_every_chunk() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let source = Arc::new(vec![
            crate::query_plan_exec::race::stock_read(
                type_bridge_contract::query_plan::Operation::Rows,
            ),
            crate::query_plan_exec::race::stock_read(
                type_bridge_contract::query_plan::Operation::Count,
            ),
        ]);
        assert_eq!(tx.stage_plans(Arc::clone(&source), false).unwrap().len(), 2);
        assert_eq!(Arc::strong_count(&source), 3);
        for (index, item) in tx.stack.0.iter().enumerate() {
            let Slot::Plan { plan, .. } = &item.slot else {
                panic!("plan slot");
            };
            assert!(std::ptr::eq(plan.plan().unwrap(), &source[index]));
        }
        assert!(state.lock().unwrap().events.is_empty());
    }

    #[test]
    fn shared_snapshot_stage_reuses_the_original_plan_for_capture_validation() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let source = Arc::new(crate::query_plan_exec::race::delete_doctors_returning());
        tx.stage_shared_plan(Arc::clone(&source), 0).unwrap();
        let item = &tx.stack.0[0];
        let (_, capture, _) = item.query.as_ref().unwrap().snapshot.as_deref().unwrap();
        assert!(std::ptr::eq(capture.plan().unwrap(), source.as_ref()));
        let Slot::Plan { plan, .. } = &item.slot else {
            panic!("plan slot");
        };
        assert!(std::ptr::eq(plan.plan().unwrap(), source.as_ref()));
        assert_eq!(Arc::strong_count(&source), 3);
        assert!(state.lock().unwrap().events.is_empty());
    }

    #[tokio::test]
    async fn shared_plan_source_changes_refuse_before_opening_the_provider() {
        struct Switching {
            changed: std::sync::atomic::AtomicBool,
            original: Vec<QueryPlan>,
        }
        impl AsRef<[QueryPlan]> for Switching {
            fn as_ref(&self) -> &[QueryPlan] {
                if self.changed.load(std::sync::atomic::Ordering::SeqCst) {
                    &[]
                } else {
                    &self.original
                }
            }
        }
        let (mut tx, state) = fixture(TransactionOptions::default());
        let source = Arc::new(Switching {
            changed: std::sync::atomic::AtomicBool::new(false),
            original: vec![crate::query_plan_exec::race::stock_read(
                type_bridge_contract::query_plan::Operation::Rows,
            )],
        });
        let pending = tx.stage_shared_plan(Arc::clone(&source), 0).unwrap();
        source
            .changed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(tx.commit().await.is_err());
        assert!(pending.get().is_err());
        assert!(state.lock().unwrap().events.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn interrupted_write_diagnostics_keep_phases_and_roll_back() {
        for collect in [false, true] {
            for cancel in [false, true] {
                let cancellation = super::super::backend::AnswerCancellation::default();
                let trigger = cancellation.clone();
                let (mut tx, state) = fixture(
                    TransactionOptions::default()
                        .with_timeout(crate::QueryTimeout::from_milliseconds(20))
                        .with_collect_phase_timestamps(collect)
                        .with_answer_limits(BoundedAnswerLimits {
                            cancellation,
                            ..Default::default()
                        }),
                );
                state.lock().unwrap().pending_cleanup = true;
                let first = tx.stage(StagedQuery::new("earlier-write", true)).unwrap();
                let stalled: Program<()> = Box::new(move |_, _| {
                    if cancel {
                        trigger.cancel();
                    }
                    Box::pin(std::future::pending::<Result<(), OrmError>>())
                });
                tx.stage_program(stalled).unwrap();
                let error = tx.commit().await.unwrap_err();
                let host = serde_json::to_value(error.diagnostic().host_json()).unwrap();
                assert_eq!(
                    host["code"],
                    if cancel {
                        "provider_cancelled"
                    } else {
                        "transaction_deadline_exceeded"
                    }
                );
                assert_eq!(host["details"]["execution_phase"]["value"], "db_write");
                assert_eq!(
                    host["details"]["elapsed_milliseconds"]["value"],
                    if cancel { "0" } else { "20" }
                );
                let timeline = host["details"].get("execution_timeline");
                assert_eq!(timeline.is_some(), collect);
                if let Some(timeline) = timeline {
                    let stamps = timeline["value"]["stamps"].as_array().unwrap();
                    assert_eq!(
                        stamps
                            .iter()
                            .map(|stamp| stamp["phase"].as_str().unwrap())
                            .collect::<Vec<_>>(),
                        [
                            "fired",
                            "accepted",
                            "execution_started",
                            "db_write",
                            "failed"
                        ]
                    );
                    assert_eq!(stamps[3]["statement_index"], 0);
                    assert_eq!(stamps[4]["failing_phase"], "db_write");
                    assert_eq!(
                        stamps[4]["offset_milliseconds"],
                        if cancel { 0 } else { 20 }
                    );
                }
                let pending = first.get().unwrap_err();
                let pending_host =
                    serde_json::to_value(pending.diagnostic().unwrap().host_json()).unwrap();
                assert_eq!(
                    pending_host["details"]["execution_phase"]["value"],
                    "db_write"
                );
                let state = state.lock().unwrap();
                assert_eq!(state.events, ["earlier-write", "rollback", "close"]);
                assert_eq!(state.pending_writes, 0);
                assert_eq!(state.visible_writes, 0);
            }
        }
    }

    #[tokio::test]
    async fn plan_trace_records_seams_and_metering_without_given_values() {
        use tracing::instrument::WithSubscriber;
        let records = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&records);
        let dispatch = crate::debug::dispatch(Arc::new(move |event| {
            captured.lock().unwrap().push(event.clone())
        }));
        async {
            let (mut tx, state) = fixture(TransactionOptions::default());
            state.lock().unwrap().given = true;
            state.lock().unwrap().rows = 2;
            for order in ["TRACE_SECRET", "OTHER_SECRET"] {
                let plan = crate::query_plan_exec::race::purchase(order, "I1", "A1");
                tx.stage_plan(&plan).unwrap();
                tx.commit().await.unwrap();
            }
        }
        .with_subscriber(dispatch)
        .await;
        let records = records.lock().unwrap();
        let phases = records
            .iter()
            .filter(|record| record.name == "type_bridge.plan.phase")
            .collect::<Vec<_>>();
        assert_eq!(phases.len(), 12);
        for call in phases.chunks(6) {
            assert_eq!(
                call.iter()
                    .map(|record| record.fields["phase"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                [
                    "fired",
                    "accepted",
                    "execution_started",
                    "db_write",
                    "before_commit",
                    "committed"
                ]
            );
            assert_eq!(call[3].fields["statement_index"], serde_json::json!(0));
            let offsets = call
                .iter()
                .map(|record| record.fields["offset_milliseconds"].as_u64().unwrap())
                .collect::<Vec<_>>();
            assert!(offsets.windows(2).all(|pair| pair[0] <= pair[1]));
        }
        let expected = crate::query_plan_exec::race::purchase("TRACE_SECRET", "I1", "A1")
            .shape_fingerprint()
            .unwrap()
            .digest()
            .to_hex();
        for record in records.iter() {
            assert!(!record.fields.contains_key("request_fingerprint"));
            if let Some(fingerprint) = record.fields.get("fingerprint") {
                assert_eq!(fingerprint, &serde_json::json!(expected));
            }
        }
        for name in ["lower", "stage", "commit", "answer"] {
            assert!(
                records
                    .iter()
                    .any(|record| record.name == format!("type_bridge.plan.{name}")),
                "missing {name}"
            );
        }
        assert!(
            records
                .iter()
                .any(|record| record.name == "type_bridge.io.provider")
        );
        // The matched write answers one server-counted row for its two
        // matched rows.
        let counted = serde_json::to_vec(&serde_json::json!({"PlanCount": {
            "category": "value", "value_type": "integer", "value": 2
        }}))
        .unwrap()
        .len();
        assert!(
            records.iter().any(
                |record| record.fields.get("items") == Some(&serde_json::json!(1))
                    && record.fields.get("bytes") == Some(&serde_json::json!(counted))
            ),
            "{records:?}"
        );
        assert!(
            !serde_json::to_string(&*records)
                .unwrap()
                .contains("TRACE_SECRET")
        );
    }

    #[tokio::test]
    async fn explained_statements_are_the_recorded_provider_program() {
        for snapshot in [false, true] {
            let (mut tx, state) = fixture(TransactionOptions::default());
            state.lock().unwrap().given = true;
            state.lock().unwrap().snapshot_documents = Some(vec![]);
            let plan = if snapshot {
                crate::query_plan_exec::race::delete_named_doctors_returning(&["EXPLAIN_SECRET"])
            } else {
                crate::query_plan_exec::race::purchase("EXPLAIN_SECRET", "I1", "A1")
            };
            let explanation = crate::plan_explain::explain(&plan).unwrap();
            assert!(
                !String::from_utf8(explanation.canonical_bytes().unwrap())
                    .unwrap()
                    .contains("EXPLAIN_SECRET")
            );
            tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            let state = state.lock().unwrap();
            let expected: Vec<_> = state
                .given_queries
                .iter()
                .map(|wire| {
                    type_bridge_core_lib::__internal::render_remote_inspection(
                        type_bridge_core_lib::__internal::parse(wire).unwrap(),
                    )
                    .unwrap()
                })
                .collect();
            assert_eq!(explanation.statements, expected);
            assert_eq!(explanation.read_statements, usize::from(snapshot));
            assert_eq!(explanation.write_statements, 1);
        }
    }

    #[tokio::test]
    async fn counted_plan_trace_uses_redacted_regex_and_one_event_per_statement() {
        use tracing::instrument::WithSubscriber;
        use type_bridge_contract::migration_assertion::ValueComparator;
        for snapshot in [false, true] {
            let plan = if snapshot {
                crate::query_plan_exec::race::delete_named_doctors_returning(&["DELETE_SECRET"])
            } else {
                crate::query_plan_exec::race::string_read(ValueComparator::Like, &["REGEX_SECRET"])
            };
            let query = crate::query_plan_exec::staged_query(&plan, true).unwrap();
            let explanation = crate::plan_explain::explain(&plan).unwrap();
            let state = Arc::new(Mutex::new(State {
                given: true,
                snapshot_documents: Some(vec![]),
                ..Default::default()
            }));
            let mut provider = Fake(Arc::clone(&state));
            let (events, dispatch) = crate::debug::capture_statements();
            query
                .execute_counted(&mut provider, AnswerLimits::default(), None)
                .with_subscriber(dispatch)
                .await
                .unwrap();
            let events = events.lock().unwrap();
            assert_eq!(*events, explanation.statements);
            assert_eq!(events.len(), state.lock().unwrap().given_queries.len());
            assert!(!events.join("\n").contains("SECRET"));
        }
    }

    #[tokio::test]
    async fn explained_regex_statements_equal_the_redacted_provider_program() {
        use type_bridge_contract::migration_assertion::ValueComparator;
        for comparator in [
            ValueComparator::StartsWith,
            ValueComparator::EndsWith,
            ValueComparator::Like,
        ] {
            let (mut tx, state) = fixture(TransactionOptions::default());
            state.lock().unwrap().given = true;
            state.lock().unwrap().snapshot_documents = Some(vec![]);
            let plan = crate::query_plan_exec::race::string_read(
                comparator,
                &["REGEX_SECRET_A", "REGEX_SECRET_B"],
            );
            let explanation = crate::plan_explain::explain(&plan).unwrap();
            tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            let recorded = &state.lock().unwrap().given_queries;
            let redacted: Vec<_> = recorded
                .iter()
                .map(|wire| {
                    type_bridge_core_lib::__internal::render_remote_inspection(
                        type_bridge_core_lib::__internal::parse(wire).unwrap(),
                    )
                    .unwrap()
                })
                .collect();
            assert_eq!(explanation.statements, redacted);
        }
    }

    fn empty_bulk(documents: bool) -> type_bridge_contract::query_plan::BuiltPlans {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        let mut builder = PlanBuilder::new();
        let thing = builder.insert(TypeId::new(TypeKind::Entity, "doctor").unwrap());
        builder.bind_model_rows(thing, vec![]);
        if documents {
            builder.fetch_held(thing, vec![]);
        }
        builder
            .build_plans(
                &crate::query_plan_exec::race::schema(),
                crate::query_plan_exec::race::purchase_template()
                    .managed_semantics()
                    .clone(),
                false,
                type_bridge_contract::split::SplitLimits::CANONICAL,
            )
            .unwrap()
    }

    #[tokio::test]
    async fn empty_bulk_resolves_after_commit_without_provider_work() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let pending = tx
            .stage_plans(Arc::new(empty_bulk(true)), true)
            .unwrap()
            .remove(0);
        assert!(matches!(pending.get(), Err(PendingError::NotCommitted)));
        assert_eq!(tx.stack.0.len(), 0);
        tx.commit().await.unwrap();
        assert_eq!(*pending.get().unwrap(), PlanAnswer::Documents(vec![]));
        assert!(state.lock().unwrap().events.is_empty());
        assert!(state.lock().unwrap().kinds.is_empty());
        let rolled = tx
            .stage_plans(Arc::new(empty_bulk(false)), false)
            .unwrap()
            .remove(0);
        tx.rollback().unwrap();
        assert!(matches!(rolled.get(), Err(PendingError::RolledBack)));
        let failed = tx
            .stage_plans(Arc::new(empty_bulk(true)), true)
            .unwrap()
            .remove(0);
        tx.stage(StagedQuery::new("fail", true)).unwrap();
        assert!(tx.commit().await.is_err());
        assert!(matches!(failed.get(), Err(PendingError::Failed { .. })));
        let closed = tx
            .stage_plans(Arc::new(empty_bulk(true)), true)
            .unwrap()
            .remove(0);
        tx.close().unwrap();
        assert!(matches!(closed.get(), Err(PendingError::Closed)));
    }
    #[tokio::test]
    async fn deletion_snapshot_reuses_identical_given_rows_without_interpolation() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        state.lock().unwrap().given = true;
        state.lock().unwrap().snapshot_documents = Some(vec![]);
        let plan =
            crate::query_plan_exec::race::delete_named_doctors_returning(&["SECRET_A", "SECRET_B"]);
        let query = crate::query_plan_exec::staged_query(&plan, true).unwrap();
        assert!(!query.typeql.contains("SECRET"));
        assert!(!query.snapshot.as_ref().unwrap().0.contains("SECRET"));
        tx.stage_plan(&plan).unwrap();
        tx.commit().await.unwrap();
        let state = state.lock().unwrap();
        assert_eq!(state.given_payloads.len(), 2);
        assert_eq!(state.given_payloads[0], state.given_payloads[1]);
        assert_eq!(state.given_payloads[0].rows.len(), 2);
    }

    #[tokio::test]
    async fn deletion_snapshots_execute_before_delete_and_fail_atomically() {
        use crate::query_plan_exec::race;
        for (fail_delete, malformed) in [(false, false), (true, false), (false, true)] {
            let (mut tx, state) = fixture(TransactionOptions::default());
            let documents = vec![if malformed {
                serde_json::json!({})
            } else {
                serde_json::json!({"_iid":"0x01", "_type":"doctor", "attributes":{"name":"alice", "on-call":true}})
            }];
            state.lock().unwrap().snapshot_documents = Some(documents.clone());
            state.lock().unwrap().fail_delete = fail_delete;
            let pending = tx.stage_plan(&race::delete_doctors_returning()).unwrap();
            assert!(matches!(pending.get(), Err(PendingError::NotCommitted)));
            let result = tx.commit().await;
            let events = &state.lock().unwrap().events;
            assert!(events[0].contains("fetch"));
            if malformed {
                assert!(result.is_err());
                assert_eq!(&events[1..], ["rollback", "close"]);
            } else {
                assert!(events[1].contains("delete"));
                if fail_delete {
                    assert!(result.is_err());
                    assert_eq!(&events[2..], ["rollback", "close"]);
                } else {
                    result.unwrap();
                    assert_eq!(&*pending.get().unwrap(), &PlanAnswer::Documents(documents));
                    assert_eq!(&events[2..], ["commit", "close"]);
                }
            }
            if fail_delete || malformed {
                assert!(matches!(pending.get(), Err(PendingError::Failed { .. })));
            }
        }
    }

    #[tokio::test]
    async fn staged_plans_resolve_matched_and_rows_from_their_own_stream() {
        use crate::query_plan_exec::race;
        let (mut tx, state) = fixture(TransactionOptions::default());
        {
            let mut state = state.lock().unwrap();
            state.given = true;
            state.rows = 1;
        }
        state.lock().unwrap().row_values = Some(vec![serde_json::json!({
            "doctor": type_bridge_contract::query_remote::RemoteValue::Thing {
                iid: "0x01".into(),
                type_id: type_bridge_contract::id::TypeId::new(type_bridge_contract::id::TypeKind::Entity, "doctor").unwrap(),
            }
        })]);
        let purchase = tx.stage_plan(&race::purchase("O1", "I1", "A1")).unwrap();
        let touched = tx.stage_plan(&race::touch_rows()).unwrap();
        let count = tx.stage_plan(&race::stock_read(Operation::Count)).unwrap();
        assert!(matches!(purchase.get(), Err(PendingError::NotCommitted)));
        tx.commit().await.unwrap();
        assert_eq!(*purchase.get().unwrap(), PlanAnswer::Matched(1));
        assert!(matches!(&*touched.get().unwrap(), PlanAnswer::Rows(rows) if rows.len() == 1));
        assert_eq!(*count.get().unwrap(), PlanAnswer::Count(1));
        let state = state.lock().unwrap();
        assert_eq!(state.kinds, [TxType::Write]);
        assert_eq!(state.events[0], "given:1");
        assert_eq!(state.events[3..], ["commit", "close"]);
    }

    #[tokio::test]
    async fn read_only_templates_and_unsupported_given_refuse_plans_at_stage() {
        use crate::query_plan_exec::race;
        let (mut read, _) = fixture(TransactionOptions::default().with_kind(TransactionKind::Read));
        assert!(matches!(
            read.stage_plan(&race::touch()),
            Err(PendingError::ReadOnly)
        ));
        read.stage_plan(&race::stock_read(Operation::Exists))
            .unwrap();
        let (mut tx, state) = fixture(TransactionOptions::default());
        let plan = race::purchase("O1", "I1", "A1");
        let Err(PendingError::InvalidPlan(diagnostic)) = tx.stage_plan(&plan) else {
            panic!("given transport is required");
        };
        assert_eq!(
            diagnostic.code().as_str(),
            "query_plan_given_transport_unsupported"
        );
        state.lock().unwrap().given = true;
        assert!(matches!(
            tx.stage_plan(&race::purchase_template()),
            Err(PendingError::InvalidPlan(_))
        ));
        assert!(format!("{:?}", tx.stage_plan(&plan).unwrap()).contains("pending"));
    }

    #[tokio::test]
    async fn a_malformed_plan_answer_aborts_before_commit() {
        use crate::query_plan_exec::race;
        let (mut tx, state) = fixture(TransactionOptions::default());
        state.lock().unwrap().answer_ok = true;
        let pending = tx.stage_plan(&race::touch()).unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(error.op_index, Some(0));
        assert_eq!(
            error.diagnostic().code().to_string(),
            "query_plan_answer_shape"
        );
        assert!(matches!(pending.get(), Err(PendingError::Failed { .. })));
        assert_eq!(state.lock().unwrap().events[1..], ["rollback", "close"]);
    }

    #[tokio::test]
    async fn successful_commit_resolves_answers_even_when_close_fails() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        state.lock().unwrap().fail_close = true;
        let answer = tx.stage(StagedQuery::new("write", true)).unwrap();
        tx.commit().await.unwrap();
        assert!(answer.get().is_ok());
        assert_eq!(state.lock().unwrap().events, ["write", "commit", "close"]);
    }

    #[tokio::test]
    async fn ordered_deferred_execution_resolves_only_after_commit_and_reuses() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let a = tx.stage(StagedQuery::new("a", true)).unwrap();
        let b = tx.stage(StagedQuery::new("b", false)).unwrap();
        assert!(state.lock().unwrap().kinds.is_empty());
        assert!(matches!(a.get(), Err(PendingError::NotCommitted)));
        tx.commit().await.unwrap();
        assert!(matches!(&*a.get().unwrap(), QueryResult::Rows(rows) if rows.is_empty()));
        assert!(b.get().is_ok());
        assert_eq!(state.lock().unwrap().events, ["a", "b", "commit", "close"]);
        assert_eq!(state.lock().unwrap().kinds, [TxType::Write]);
        tx.commit().await.unwrap(); // empty commit opens nothing
        tx.stage(StagedQuery::new("read", false)).unwrap();
        tx.commit().await.unwrap();
        assert_eq!(state.lock().unwrap().kinds, [TxType::Write, TxType::Read]);
        assert_eq!(
            state.lock().unwrap().events,
            ["a", "b", "commit", "close", "read", "close"]
        );
    }
    #[tokio::test]
    async fn failure_stops_execution_and_fails_every_answer_at_the_same_index() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let a = tx.stage(StagedQuery::new("a", true)).unwrap();
        let b = tx.stage(StagedQuery::new("fail", true)).unwrap();
        let c = tx.stage(StagedQuery::new("later", true)).unwrap();
        assert_eq!(tx.commit().await.unwrap_err().op_index, Some(1));
        assert_eq!(a.get().unwrap_err(), b.get().unwrap_err());
        assert_eq!(b.get().unwrap_err(), c.get().unwrap_err());
        assert_eq!(
            state.lock().unwrap().events,
            ["a", "fail", "rollback", "close"]
        );
    }
    #[cfg(feature = "typedb")]
    #[tokio::test]
    async fn structural_failure_keeps_index_context_and_pending_answer_agreement() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        let (mut tx, _) = fixture(TransactionOptions::default());
        tx.stage(StagedQuery::new("first", true)).unwrap();
        let context =
            FailureContext::new(Some(TypeId::new(TypeKind::Entity, "item").unwrap()), None);
        let pending = tx
            .stage(StagedQuery::new("typed-fail", true).with_failure_context(context.clone()))
            .unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(error.failure.as_ref().unwrap().host_json()["op_index"], 1);
        assert_eq!(*error.context, context);
        assert_eq!(
            error.diagnostic().code().as_str(),
            "provider_operation_failed"
        );
        assert_eq!(
            pending.get().unwrap_err().failure(),
            error.failure.as_deref()
        );
        assert_eq!(
            error.error.failure().unwrap().host_json()["op_index"],
            serde_json::Value::Null
        );
    }
    #[tokio::test]
    async fn never_commit_and_explicit_kinds() {
        let (mut tx, state) = fixture(
            TransactionOptions::default()
                .with_kind(TransactionKind::Schema)
                .with_never_commit(true),
        );
        tx.stage(StagedQuery::new("schema", true)).unwrap();
        tx.commit().await.unwrap();
        assert_eq!(state.lock().unwrap().events, ["schema", "close"]);
        assert_eq!(state.lock().unwrap().kinds, [TxType::Schema]);
        let (mut read, _) = fixture(TransactionOptions::default().with_kind(TransactionKind::Read));
        assert!(matches!(
            read.stage(StagedQuery::new("write", true)),
            Err(PendingError::ReadOnly)
        ));
    }
    #[tokio::test(start_paused = true)]
    async fn answer_timeout_refreshes_on_commit_reuse_and_debug_redacts_queries() {
        // The test owns the clock: the first commit runs inside the budget,
        // and advancing passes the original deadline before the reuse.
        let limits = BoundedAnswerLimits {
            deadline: Some((tokio::time::Instant::now() + Duration::from_secs(60)).into_std()),
            ..Default::default()
        };
        let (mut transaction, _) =
            fixture(TransactionOptions::default().with_answer_limits(limits));
        let answer = transaction
            .stage(StagedQuery::new("SECRET_QUERY", false))
            .unwrap();
        assert!(!format!("{transaction:?} {answer:?}").contains("SECRET_QUERY"));
        transaction.commit().await.unwrap();
        tokio::time::advance(Duration::from_secs(61)).await;
        transaction.stage(StagedQuery::new("reuse", false)).unwrap();
        transaction.commit().await.unwrap();
        assert_eq!(
            PendingError::Failed {
                diagnostic: Box::new(SdkExecutionDiagnostic::new(
                    type_bridge_contract::error_code::ErrorCode::TEST_FAILURE,
                    type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage::new("failure")
                        .unwrap(),
                )),
                op_index: Some(1),
                message: "failure".into(),
                failure: None,
                context: Default::default(),
            }
            .to_string(),
            "Transaction execution failed at operation 1: failure"
        );
    }

    #[tokio::test]
    async fn cancelled_commit_resolves_pending_answers() {
        struct Blocking;
        impl DriverBackend for Blocking {
            fn open_transaction(
                &self,
                _: &str,
                _: TxType,
            ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
                Box::pin(std::future::pending())
            }
            fn is_open(&self) -> bool {
                true
            }
        }
        let mut tx = crate::Database::with_backend(Box::new(Blocking), "test")
            .transaction(Default::default());
        let answer = tx.stage(StagedQuery::new("pending", false)).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(5), tx.commit())
                .await
                .is_err()
        );
        assert!(matches!(answer.get(), Err(PendingError::Closed)));
        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn rollback_close_and_drop_resolve_discarded_answers() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let a = tx.stage(StagedQuery::new("discard", true)).unwrap();
        tx.rollback().unwrap();
        assert!(matches!(a.get(), Err(PendingError::RolledBack)));
        tx.stage(StagedQuery::new("keep", true)).unwrap();
        tx.commit().await.unwrap();
        let b = tx.stage(StagedQuery::new("discard", true)).unwrap();
        tx.close().unwrap();
        assert!(matches!(b.get(), Err(PendingError::Closed)));
        assert!(matches!(
            tx.stage(StagedQuery::new("closed", false)),
            Err(PendingError::Closed)
        ));
        assert!(tx.commit().await.is_err());
        assert_eq!(state.lock().unwrap().events, ["keep", "commit", "close"]);
        let (mut tx, _) = fixture(TransactionOptions::default());
        let pending = tx.stage(StagedQuery::new("drop", true)).unwrap();
        drop(tx);
        assert!(matches!(pending.get(), Err(PendingError::Closed)));
    }

    /// A program that issues one statement on the provider and returns the
    /// rows it saw, standing in for a paged read's selection and rematch.
    fn probe(statement: &'static str) -> Program<usize> {
        Box::new(move |transaction, _| {
            Box::pin(async move {
                match transaction.query(statement).await? {
                    QueryResult::Rows(rows) => Ok(rows.len()),
                    _ => Ok(0),
                }
            })
        })
    }

    #[test]
    fn transactions_stay_send_and_sync_with_programs() {
        fn shareable<T: Send + Sync>() {}
        shareable::<Transaction>();
    }

    #[tokio::test]
    async fn programs_staged_in_write_see_earlier_writes_and_resolve_after_commit() {
        let (mut tx, state) =
            fixture(TransactionOptions::default().with_kind(TransactionKind::Write));
        state.lock().unwrap().rows = 2;
        let before = tx.stage_program(probe("read-1")).unwrap();
        tx.stage(StagedQuery::new("write", true)).unwrap();
        let after = tx.stage_program(probe("read-2")).unwrap();
        assert!(matches!(after.get(), Err(PendingError::NotCommitted)));
        tx.commit().await.unwrap();
        assert_eq!(*before.get().unwrap(), 2);
        assert_eq!(*after.get().unwrap(), 2);
        let state = state.lock().unwrap();
        assert_eq!(state.kinds, [TxType::Write]);
        assert_eq!(
            state.events,
            ["read-1", "write", "read-2", "commit", "close"]
        );
    }

    #[tokio::test]
    async fn a_failed_program_aborts_the_commit_at_its_index() {
        let (mut tx, state) = fixture(TransactionOptions::default());
        let write = tx.stage(StagedQuery::new("write", true)).unwrap();
        let read = tx.stage_program(probe("fail")).unwrap();
        let later = tx.stage_program(probe("must not run")).unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(error.op_index, Some(1));
        let pending = read.get().unwrap_err();
        assert!(matches!(
            pending,
            PendingError::Failed {
                op_index: Some(1),
                ..
            }
        ));
        assert_eq!(pending.diagnostic(), Some(&error.diagnostic()));
        assert_eq!(write.get().unwrap_err(), pending);
        assert_eq!(later.get().unwrap_err(), pending);
        assert_eq!(
            state.lock().unwrap().events,
            ["write", "fail", "rollback", "close"]
        );
    }

    #[tokio::test]
    async fn programs_read_under_the_commit_caps_deadline_and_cancellation() {
        let caps = BoundedAnswerLimits {
            max_items: 7,
            max_bytes: 4096,
            ..BoundedAnswerLimits::default()
        };
        let (mut tx, _) = fixture(
            TransactionOptions::default()
                .with_answer_limits(caps.clone())
                .with_answer_timeout(Duration::from_secs(30)),
        );
        let seen = tx
            .stage_program(Box::new(|_, limits| {
                Box::pin(async move { Ok((limits.max_items, limits.max_bytes, limits.deadline)) })
            }))
            .unwrap();
        tx.commit().await.unwrap();
        let (items, bytes, deadline) = *seen.get().unwrap();
        assert_eq!((items, bytes), (7, 4096));
        assert!(deadline.is_some_and(|deadline| deadline > Instant::now()));

        // A program stalled between statements fails at the commit deadline.
        let (mut tx, state) = fixture(
            TransactionOptions::default()
                .with_kind(TransactionKind::Write)
                .with_answer_timeout(Duration::from_millis(20)),
        );
        let stalled: Program<()> =
            Box::new(|_, _| Box::pin(std::future::pending::<Result<(), OrmError>>()));
        let stalled = tx.stage_program(stalled).unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(error.op_index, Some(0));
        assert!(error.to_string().contains("deadline"));
        assert!(matches!(stalled.get(), Err(PendingError::Failed { .. })));
        assert_eq!(state.lock().unwrap().events, ["rollback", "close"]);

        // Cancellation of the transaction's answers stops a program too.
        let cancellation = super::super::backend::AnswerCancellation::default();
        let (mut tx, _) = fixture(TransactionOptions::default().with_answer_limits(
            BoundedAnswerLimits {
                cancellation: cancellation.clone(),
                ..BoundedAnswerLimits::default()
            },
        ));
        let stalled: Program<()> =
            Box::new(|_, _| Box::pin(std::future::pending::<Result<(), OrmError>>()));
        tx.stage_program(stalled).unwrap();
        let commit = tx.commit();
        cancellation.cancel();
        assert!(commit.await.unwrap_err().to_string().contains("cancelled"));
    }

    #[tokio::test]
    async fn schema_transactions_refuse_typed_reads_and_plans_with_the_released_code() {
        use crate::query_plan_exec::race;
        let (mut tx, state) =
            fixture(TransactionOptions::default().with_kind(TransactionKind::Schema));
        state.lock().unwrap().given = true;
        for refused in [
            tx.stage_program(probe("read")).map(|_| ()),
            tx.stage_plan(&race::stock_read(Operation::Count))
                .map(|_| ()),
        ] {
            let Err(PendingError::NotAllowedInKind(diagnostic)) = refused else {
                panic!("schema transactions keep eager mode");
            };
            assert_eq!(diagnostic.code().as_str(), "borrowed_target_not_read_only");
        }
        // Raw statements, such as schema definitions, still stage.
        tx.stage(StagedQuery::new("define", false)).unwrap();
        tx.commit().await.unwrap();
        assert_eq!(state.lock().unwrap().events, ["define", "commit", "close"]);
    }

    /// A statement recorded as steps: insert a person, answering its model.
    fn step_insert(registry: &Arc<DescriptorRegistry>) -> crate::step_program::StepProgram {
        use type_bridge_contract::id::{TypeId, TypeKind};
        let (step, _) = type_bridge_contract::query_steps::insert(
            TypeId::new(TypeKind::Entity, "person").unwrap(),
            vec![],
            vec![],
        );
        crate::step_program::StepProgram::new(Arc::clone(registry), step.record().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn empty_counted_step_needs_write_admission_and_commit() {
        use crate::step_program::{StepError, StepOutcome, StepProgram};
        use type_bridge_contract::id::{TypeId, TypeKind};

        let (_, registry, _) = proxy_match_fixture(Default::default(), false, None);
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let counted = type_bridge_contract::query_steps::insert_many(person, vec![]).count();
        let program = StepProgram::new(Arc::new(registry), counted.record().unwrap()).unwrap();
        let (mut read, _) = fixture(TransactionOptions::default().with_kind(TransactionKind::Read));
        assert!(matches!(
            program.stage(&mut read, Default::default()),
            Err(PendingError::ReadOnly)
        ));

        let (mut tx, state) =
            fixture(TransactionOptions::default().with_kind(TransactionKind::Write));
        let staged = program.stage(&mut tx, Default::default()).unwrap();
        assert!(matches!(
            staged.outcome(),
            Err(StepError::Pending(PendingError::NotCommitted))
        ));
        tx.commit().await.unwrap();
        assert!(matches!(staged.outcome(), Ok(StepOutcome::Count(0))));
        assert!(state.lock().unwrap().events.is_empty());
    }

    #[test]
    fn rejected_step_group_preserves_only_previously_staged_work() {
        use crate::query_plan_exec::race;
        use type_bridge_contract::query_plan::Operation;

        let (mut tx, state) =
            fixture(TransactionOptions::default().with_kind(TransactionKind::Read));
        let prior = tx.stage_plan(&race::stock_read(Operation::Count)).unwrap();
        let plans = [
            race::stock_read(Operation::Rows),
            race::delete_doctors_returning(),
        ];
        assert!(matches!(
            tx.stage_plan_rows(&plans, None, Default::default()),
            Err(PendingError::ReadOnly)
        ));
        assert_eq!(tx.stack.0.len(), 1);
        let Slot::Plan {
            state: retained, ..
        } = &tx.stack.0[0].slot
        else {
            panic!("previous plan lost")
        };
        assert!(Arc::ptr_eq(retained, &prior.state));
        assert!(state.lock().unwrap().events.is_empty());
    }

    #[tokio::test]
    async fn step_programs_explain_offline_trace_at_staging_and_answer_on_both_targets() {
        use crate::step_program::{StepError, StepOutcome};
        use type_bridge_contract::query_steps::StepResult;
        for proxy in [false, true] {
            let (remote, registry, _) = proxy_match_fixture(Default::default(), false, None);
            let registry = Arc::new(registry);
            let program = step_insert(&registry);
            assert!(matches!(program.result(), StepResult::Rows(_)));
            assert!(program.writes());
            // No transaction or connection: the plans' own program.
            let explanation = program.explain().unwrap();
            assert_eq!(
                explanation.canonical_bytes().unwrap(),
                crate::execution_program::ExecutionProgram::Bound(program.plans())
                    .explain()
                    .unwrap()
                    .canonical_bytes()
                    .unwrap()
            );
            let (mut tx, state) = if proxy {
                (remote, None)
            } else {
                let (tx, state) = fixture(TransactionOptions::default());
                state.lock().unwrap().snapshot_documents = Some(vec![
                    serde_json::json!({"_iid":"0x01", "_type":"person", "attributes":{}}),
                ]);
                (tx, Some(state))
            };
            let (events, dispatch) = crate::debug::capture_events();
            let staged = tracing::dispatcher::with_default(&dispatch, || {
                program.stage(&mut tx, Default::default())
            })
            .unwrap();
            let programs = events
                .lock()
                .unwrap()
                .iter()
                .filter(|event| event.name == "type_bridge.plan.program")
                .map(|event| event.fields["program"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            assert_eq!(
                programs,
                [String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap()],
                "proxy={proxy}"
            );
            assert!(matches!(staged.outcome(), Err(StepError::Pending(_))));
            tx.commit().await.unwrap();
            match staged.outcome().unwrap() {
                StepOutcome::Models(models) => assert_eq!(models.row_count(), 1),
                other => panic!("an insert answers its model, not {other:?}"),
            }
            if let Some(state) = state {
                assert!(state.lock().unwrap().events.iter().any(|e| e == "commit"));
            }
        }
    }

    #[tokio::test]
    async fn a_zero_step_item_or_byte_budget_is_refused_before_opening_the_provider() {
        let (_, registry, _) = proxy_match_fixture(Default::default(), false, None);
        let program = step_insert(&Arc::new(registry));
        for (items, bytes) in [(0, 1024), (1, 0)] {
            let (mut tx, state) = fixture(TransactionOptions::default());
            let staged = program
                .stage(
                    &mut tx,
                    crate::QueryExecutionResourceLimits {
                        items,
                        bytes,
                        ..Default::default()
                    },
                )
                .unwrap();
            let error = tx.commit().await.unwrap_err();
            assert_eq!(error.diagnostic().code(), ErrorCode::QUERY_REMOTE_LIMITS);
            assert!(staged.outcome().is_err());
            assert!(state.lock().unwrap().kinds.is_empty());
        }
    }

    #[test]
    fn a_step_read_matches_once_and_hydrates_its_models_by_iid() {
        use crate::execution_program::ExplainedStep;
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_steps::Thing;
        let (_, registry, _) = proxy_match_fixture(Default::default(), false, None);
        let person = Thing::exact(TypeId::new(TypeKind::Entity, "person").unwrap());
        let program = crate::step_program::StepProgram::new(
            Arc::new(registry),
            person.step().record().unwrap(),
        )
        .unwrap();
        let explanation = program.explain().unwrap();
        // The selection, then its column's models by literal IID: no
        // re-match of the selection to map or fetch them.
        let [
            ExplainedStep::Bound { plan, .. },
            ExplainedStep::DeferredProgram { template, .. },
        ] = explanation.steps.as_slice()
        else {
            panic!(
                "expected a selection and one hydration: {:#?}",
                explanation.steps
            );
        };
        assert_eq!(plan.statements.len(), 1);
        assert_eq!(template["kind"], "iid_hydration");
        assert_eq!(template["source_plan"], 0);
        assert_eq!(program.plans().len(), 2);
        // As text: each statement in dispatch order, the hydration as its
        // template.
        let typeql = template["typeql"].as_str().unwrap();
        assert!(typeql.starts_with("{hydration_iids}\n"), "{typeql}");
        assert_eq!(
            explanation.text(),
            format!("{}\n\n{typeql}", plan.statements[0])
        );
    }

    #[tokio::test]
    async fn a_write_selecting_two_models_reads_them_back_by_iid() {
        use crate::execution_program::ExplainedStep;
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_steps::{Column, insert, plan, select};
        let person = || TypeId::new(TypeKind::Entity, "person").unwrap();
        let (first, a) = insert(person(), vec![], vec![]);
        let (second, b) = insert(person(), vec![], vec![]);
        let step = plan(&[
            first,
            second,
            select(vec![Column::Model(a), Column::Model(b)]),
        ]);
        for hydration in [true, false] {
            let (mut tx, registry, _) = proxy_match_fixture_with_transport(
                Default::default(),
                false,
                None,
                None,
                None,
                hydration,
            );
            let program =
                crate::step_program::StepProgram::new(Arc::new(registry), step.record().unwrap())
                    .unwrap();
            // The write once, then each column's model by literal IID.
            let steps = program.explain().unwrap().steps;
            assert!(
                matches!(
                    steps.as_slice(),
                    [
                        ExplainedStep::Bound { .. },
                        ExplainedStep::DeferredProgram { .. },
                        ExplainedStep::DeferredProgram { .. }
                    ]
                ),
                "{steps:#?}"
            );
            let staged = program.stage(&mut tx, Default::default());
            if hydration {
                staged.unwrap();
            } else {
                // Nothing else reads the written things back.
                let Err(PendingError::InvalidPlan(error)) = staged else {
                    panic!("a proxy without hydration refuses the write");
                };
                assert_eq!(error.code(), ErrorCode::STAGED_PROXY_UNSUPPORTED);
            }
        }
    }

    #[tokio::test]
    async fn a_step_read_over_a_proxy_without_hydration_sends_its_plans() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_steps::Thing;
        struct Capture(std::sync::Mutex<Option<serde_json::Value>>);
        impl super::super::staged_proxy::StagedTransport for Capture {
            fn staged_capabilities(
                &self,
            ) -> BoxFuture<'_, Result<Vec<u8>, crate::QueryTargetError>> {
                panic!("fixture supplied capabilities")
            }
            fn exchange_staged<'a>(
                &'a self,
                bytes: &'a [u8],
            ) -> BoxFuture<'a, Result<Vec<u8>, crate::QueryTargetError>> {
                *self.0.lock().unwrap() = Some(serde_json::from_slice(bytes).unwrap());
                Box::pin(async {
                    Err(crate::QueryTargetError::Callback(Box::new(
                        std::io::Error::other("captured request"),
                    )))
                })
            }
        }
        for hydration in [true, false] {
            let capture = Arc::new(Capture(Default::default()));
            let (mut tx, registry, _) = proxy_match_fixture_with_transport(
                Default::default(),
                false,
                None,
                Some(capture.clone()),
                None,
                hydration,
            );
            let person = Thing::exact(TypeId::new(TypeKind::Entity, "person").unwrap());
            let program = crate::step_program::StepProgram::new(
                Arc::new(registry),
                person.step().record().unwrap(),
            )
            .unwrap();
            let (events, dispatch) = crate::debug::capture_events();
            tracing::dispatcher::with_default(&dispatch, || {
                program.stage(&mut tx, Default::default())
            })
            .unwrap();
            tx.commit().await.unwrap_err();
            // The TRACE is the program this proxy runs: the hydrated one, or
            // without hydration the stack's own plans, as they are sent.
            let traced: Vec<String> = events
                .lock()
                .unwrap()
                .iter()
                .filter(|event| event.name == "type_bridge.plan.program")
                .map(|event| event.fields["program"].as_str().unwrap().to_owned())
                .collect();
            let runs = if hydration {
                program.explain().unwrap()
            } else {
                crate::execution_program::ExecutionProgram::Bound(program.plans())
                    .explain()
                    .unwrap()
            };
            assert_eq!(
                traced,
                [String::from_utf8(runs.canonical_bytes().unwrap()).unwrap()],
                "hydration={hydration}"
            );
            let captured = capture.0.lock().unwrap();
            let plans = captured.as_ref().expect("staged request")["plans"]
                .as_array()
                .unwrap()
                .clone();
            // The selection, then its models: by literal IID, or, without
            // hydration, by the partition's own match.
            assert_eq!(plans.len(), 2);
            assert!(
                plans[0]
                    .get("hydration")
                    .is_none_or(serde_json::Value::is_null)
            );
            assert_eq!(
                plans[1]
                    .get("hydration")
                    .is_some_and(|value| !value.is_null()),
                hydration
            );
        }
    }

    #[test]
    fn a_plan_authority_alone_builds_statements_without_models() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_steps::{StepResult, Thing};
        let declared = crate::query_plan_exec::race::schema();
        let authority = crate::plan_authority::QueryAuthority::from_declared_bytes(
            &type_bridge_contract::schema::encode_declared_schema(&declared).unwrap(),
            "step-authority",
            "typedb-3.13.6/v1",
        )
        .unwrap();
        let item = Thing::exact(TypeId::new(TypeKind::Entity, "item").unwrap());
        let counted = crate::step_program::StepProgram::without_models(
            &authority,
            item.step().count().record().unwrap(),
        )
        .unwrap();
        assert_eq!(counted.result(), &StepResult::Count);
        assert!(!counted.writes());
        let error = crate::step_program::StepProgram::without_models(
            &authority,
            item.step().record().unwrap(),
        )
        .err()
        .unwrap();
        assert_eq!(error.code().as_str(), "plan_returning_models_shape");
    }

    /// The codes of the lint warnings `stage` emits.
    fn lint_warnings<T>(stage: impl FnOnce() -> T) -> (T, Vec<String>) {
        let (events, dispatch) = crate::debug::capture_events();
        let result = tracing::dispatcher::with_default(&dispatch, stage);
        let codes = events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.name == "type_bridge.plan.lint" && event.level == "WARN")
            .map(|event| event.fields["code"].as_str().unwrap().to_owned())
            .collect();
        (result, codes)
    }

    #[tokio::test]
    async fn a_deleted_item_s_price_sent_as_bytes_warns_once_or_is_refused_before_anything_is_sent()
    {
        use crate::query_plan_exec::race;
        use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
        use type_bridge_contract::query_plan::lint::{LintLevel, LintLevels};
        // `match $i isa item, has price $p; delete $i;` answering `$p`,
        // as a client sends it: bytes. TypeDB answers the prices its match
        // read before the delete.
        let mut builder = type_bridge_contract::query_plan::PlanBuilder::new();
        let item = builder.exact(TypeId::new(TypeKind::Entity, "item").unwrap());
        let price = builder.field(item, AttributeId::new("price").unwrap());
        builder.delete(item).returning(vec![price]);
        let bytes = builder
            .build(&race::schema(), race::touch().managed_semantics().clone())
            .unwrap()
            .canonical_bytes()
            .unwrap();
        let plan =
            type_bridge_contract::query_plan::decode_query_plan(&bytes, &race::schema()).unwrap();
        for (level, warned, runs) in [
            (LintLevel::Warn, 1, true),
            (LintLevel::Allow, 0, true),
            (LintLevel::Deny, 0, false),
        ] {
            let (mut tx, state) =
                fixture(TransactionOptions::default().with_lints(LintLevels::new(level)));
            let (staged, codes) = lint_warnings(|| tx.stage_plan(&plan));
            assert_eq!(
                codes,
                vec!["lint_deleted_value".to_owned(); warned],
                "{level:?}"
            );
            match staged {
                Ok(_) => {
                    assert!(runs, "{level:?}");
                    assert!(format!("{tx:?}").contains("staged_queries: 1"), "{tx:?}");
                }
                Err(PendingError::InvalidPlan(refused)) => {
                    assert!(!runs, "{level:?}");
                    assert_eq!(refused.code().as_str(), "lint_deleted_value");
                    // Refused before anything was queued: nothing is sent.
                    assert!(format!("{tx:?}").contains("staged_queries: 0"), "{tx:?}");
                    tx.commit().await.unwrap();
                    assert!(state.lock().unwrap().kinds.is_empty());
                }
                Err(other) => panic!("a lint refuses as an invalid plan: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn two_people_cut_from_a_list_warn_once_and_the_hydration_carries_no_lint() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_steps::Thing;
        let codes = |plan: &QueryPlan| -> Vec<&str> {
            plan.lints()
                .iter()
                .map(|lint| lint.code().as_str())
                .collect()
        };
        for proxy in [false, true] {
            let (remote, registry, _) = proxy_match_fixture(Default::default(), false, None);
            let person = Thing::exact(TypeId::new(TypeKind::Entity, "person").unwrap());
            // Which two people TypeDB keeps is its own order.
            let program = crate::step_program::StepProgram::new(
                Arc::new(registry),
                person.step().limit(2).record().unwrap(),
            )
            .unwrap();
            let [selection, hydration] = program.plans() else {
                panic!("a selection and its hydration: {:?}", program.plans());
            };
            assert_eq!(codes(selection), ["lint_window_order"]);
            // The plan the library derives to read the models carries none.
            assert_eq!(codes(hydration), [] as [&str; 0]);
            assert_eq!(program.explain().unwrap().lints.len(), 1);
            let mut tx = if proxy {
                remote
            } else {
                fixture(TransactionOptions::default()).0
            };
            let (staged, warned) = lint_warnings(|| program.stage(&mut tx, Default::default()));
            staged.unwrap();
            assert_eq!(warned, ["lint_window_order"], "proxy={proxy}");
        }
    }
}
