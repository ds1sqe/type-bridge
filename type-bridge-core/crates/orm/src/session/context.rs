//! Shared transaction context for grouping multiple operations.

use std::future::{Future, poll_fn};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use tokio::sync::{Mutex, OwnedMutexGuard};

use super::backend::{
    AnswerConsumer, AnswerLimits, BoundedAnswerLimits, BoundedAnswerStats, GivenRowsSpec,
    QueryResult, TransactionOps, TxType,
};
use super::database::DatabaseExecutionIdentity;
use super::raw::{ContextQueryError, RawQueryError, direct_query};
use crate::_registry::DescriptorRegistry;
use crate::QueryExecutionResourceLimits;
use crate::error::{ClassifiedCommitError, OrmError, Result};
use crate::match_request::selected_result_executor::SelectedResultExecutor;
use crate::match_request::{
    CapabilitySet, MatchExecutionLimits, ValidatedMatchRequest, ValidatedMatchResult,
};
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::sdk_diagnostic::{SdkExecutionDiagnostic, SdkProviderOperation};
use type_bridge_core_lib::version::Version;

pub(crate) fn ensure_transaction_can_execute(active: TxType, required: TxType) -> Result<()> {
    let allowed = match required {
        TxType::Read => matches!(active, TxType::Read | TxType::Write),
        TxType::Write => active == TxType::Write,
        TxType::Schema => active == TxType::Schema,
    };
    if allowed {
        Ok(())
    } else {
        Err(OrmError::Transaction(format!(
            "Cannot execute {required:?} operation in {active:?} transaction"
        )))
    }
}

/// Binding-neutral lifecycle state shared by every clone of a transaction context.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum TransactionContextState {
    /// Provider work and lifecycle transitions are permitted.
    Active,
    /// Only rollback or close is permitted.
    RollbackOnly,
    /// Commit completed successfully.
    Committed,
    /// The provider proved that a failed commit did not take effect.
    DefinitelyAborted,
    /// A dispatched commit has an unknown durability outcome.
    CommitOutcomeUnknown,
    /// Rollback completed successfully.
    RolledBack,
    /// The provider resource is closed or otherwise no longer reusable.
    Closed,
}

enum CommitOnceError {
    /// No provider commit was dispatched, so there is no durability outcome.
    Refused(OrmError),
    Dispatched(ClassifiedCommitError),
}

struct TransactionContextInner {
    transaction: Option<super::eager::EagerTransaction>,
    state: TransactionContextState,
    rollback_only_cause: Option<SdkExecutionDiagnostic>,
}

impl TransactionContextInner {
    fn latch_rollback_only(&mut self, cause: SdkExecutionDiagnostic) {
        if self.state == TransactionContextState::Active {
            self.state = TransactionContextState::RollbackOnly;
            self.rollback_only_cause = Some(cause);
        }
    }

    fn inactive_error(&self) -> OrmError {
        if self.state == TransactionContextState::RollbackOnly {
            return OrmError::ExecutionDiagnostic(Box::new(
                self.rollback_only_cause
                    .clone()
                    .unwrap_or_else(transaction_rollback_only_diagnostic),
            ));
        }
        consumed_error()
    }

    fn detach_borrowed(&mut self) -> Option<super::eager::EagerTransaction> {
        let mut transaction = self.transaction.take()?;
        if let Some(cause) = self.rollback_only_cause.take() {
            transaction.latch_rollback_only(cause);
        }
        self.state = TransactionContextState::Closed;
        Some(transaction)
    }
}

/// Shared transaction context for grouping multiple operations into
/// a single database transaction.
///
/// Cloneable via [`Arc`] — all clones share the same underlying
/// transaction. Call [`commit`](Self::commit) once when all operations
/// are complete.
pub struct TransactionContext {
    owns_lifecycle: bool,
    pub(super) migration_controls:
        Option<Arc<(crate::AnswerCancellation, crate::QueryExecutionDeadline)>>,
    inner: Arc<Mutex<TransactionContextInner>>,
    tx_type: TxType,
    match_capabilities: CapabilitySet,
    server_version: Option<Version>,
    given_stage: bool,
    given_transport: bool,
    execution_identity: DatabaseExecutionIdentity,
    answer_limits: Option<QueryExecutionResourceLimits>,
    query_limits: Option<Arc<type_bridge_contract::limits::QueryLimits>>,
    lints: Option<Arc<type_bridge_contract::query_plan::lint::LintLevels>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MutationLeasePhase {
    PreDispatch,
    PossibleEffect,
    Finished,
}

/// Private exclusive transaction lease for one common atomic mutation.
///
/// Every clone waits for dispatch, validation and materialization to finish
/// before it can use or commit the transaction.
pub(crate) struct TransactionContextMutationLease {
    inner: OwnedMutexGuard<TransactionContextInner>,
    phase: MutationLeasePhase,
    exact_failure: Option<SdkExecutionDiagnostic>,
    server_version: Option<Version>,
    given_stage: bool,
}

impl TransactionContextMutationLease {
    pub(crate) fn plan_inspector(&self) -> crate::execution_program::PlanInspector {
        crate::execution_program::PlanInspector::Native {
            supports_given: self.given_stage,
            version: self.server_version.clone(),
        }
    }

    pub(crate) fn prepare_plan(
        &self,
        plan: &type_bridge_contract::query_plan::QueryPlan,
    ) -> Result<super::staged::StagedQuery> {
        self.plan_inspector()
            .prepare_query(plan, true)
            .map_err(crate::query_plan_exec::plan_diagnostic_error)
    }

    pub(crate) fn check_plan_provider(
        &self,
        plan: &type_bridge_contract::query_plan::QueryPlan,
    ) -> Result<()> {
        crate::query_plan_exec::check_provider(plan, self.server_version.clone())
            .map_err(crate::query_plan_exec::plan_diagnostic_error)
    }

    fn transaction(&mut self) -> Result<&mut (dyn TransactionOps + 'static)> {
        active_transaction(&mut self.inner)
    }

    /// Arm the interruption fallback only after admission, immediately
    /// before handing the write to the provider.
    fn begin_dispatch(&mut self, writes: bool) -> Result<&mut (dyn TransactionOps + 'static)> {
        if self.phase == MutationLeasePhase::Finished {
            return Err(OrmError::Transaction(
                "Completed mutation lease cannot dispatch provider work".into(),
            ));
        }
        let provider = active_transaction(&mut self.inner)?;
        if writes {
            self.phase = MutationLeasePhase::PossibleEffect;
        }
        Ok(provider)
    }

    /// Keep the lease until the projected caller has validated and hydrated
    /// the answer. A dropped write may already have changed the transaction.
    pub(crate) async fn dispatch_plan(
        &mut self,
        query: super::staged::StagedQuery,
    ) -> Result<QueryResult> {
        let answer = query
            .execute(self.begin_dispatch(query.writes)?, &AnswerLimits::default())
            .await?;
        crate::answer_meter::meter_result(&answer, &BoundedAnswerLimits::default())?;
        Ok(answer)
    }

    /// Execute the shared capture/delete program without releasing lifecycle ownership.
    pub(crate) async fn dispatch_plan_counted(
        &mut self,
        query: super::staged::StagedQuery,
        limits: AnswerLimits,
        validation: Option<&type_bridge_contract::query_plan::QueryPlan>,
    ) -> Result<(QueryResult, BoundedAnswerStats)> {
        let bounds = limits.answer.clone();
        super::staged::bounded(&bounds, async {
            query
                .execute_counted(self.begin_dispatch(query.writes)?, limits, validation)
                .await
        })
        .await
    }

    /// Execute a read under the mutation lease before its first write.
    pub(crate) async fn execute_read_program(
        &mut self,
        program: crate::execution_program::ExecutionProgram<'_>,
        policy: &QueryExecutionResourceLimits,
        cancellation: &super::backend::AnswerCancellation,
        deadline: crate::QueryExecutionDeadline,
        prepared: Option<crate::query_plan_exec::PreparedPlanStack<'_>>,
    ) -> Result<(Vec<super::staged::PlanAnswer>, BoundedAnswerStats)> {
        if self.phase != MutationLeasePhase::PreDispatch {
            return Err(OrmError::Transaction(
                "Deletion capture must precede mutation".into(),
            ));
        }
        for plan in program.plans() {
            crate::query_plan_exec::check_provider(plan, self.server_version.clone())
                .map_err(crate::query_plan_exec::plan_diagnostic_error)?;
        }
        let options = crate::execution_program::LowerOptions {
            given: self.transaction()?.supports_given_rows(),
        };
        crate::query_plan_exec::execute_plan_stack_counted(
            self.transaction()?,
            options,
            program,
            policy,
            cancellation,
            deadline,
            crate::query_plan_exec::PlanAccess::Read(None),
            prepared,
        )
        .await
    }

    /// Stream one prepared native batch plan while retaining the mutation fence.
    pub(crate) async fn dispatch_plan_bounded(
        &mut self,
        query: super::staged::StagedQuery,
        limits: AnswerLimits,
        consumer: &mut dyn AnswerConsumer,
    ) -> Result<BoundedAnswerStats> {
        if query.snapshot.is_some() {
            return Err(OrmError::Transaction(
                "Streaming snapshots use a separate read plan".into(),
            ));
        }
        super::backend::BoundedAnswerReader::new(limits.answer.clone()).check_before_read()?;
        let tx = self.begin_dispatch(query.writes)?;
        tracing::trace!(target: "type_bridge.io", statement = query.redacted_typeql.as_deref().unwrap_or("<redacted statement>"), "type_bridge.io.provider.statement");
        match query.rows {
            Some(rows) => {
                tx.query_plan_with_rows_bounded(&query.typeql, rows, limits, consumer)
                    .await
            }
            None => tx.query_plan_bounded(&query.typeql, limits, consumer).await,
        }
    }

    /// Retain the first exact redacted failure observed after mutation became
    /// possible. It supersedes the interruption fallback used only by Drop.
    pub(crate) fn record_failure(&mut self, diagnostic: &SdkExecutionDiagnostic) {
        if self.phase == MutationLeasePhase::PossibleEffect && self.exact_failure.is_none() {
            self.exact_failure = Some(diagnostic.clone());
        }
    }

    /// Report and retain the same ORM failure before releasing the lease.
    pub(crate) fn complete_error(mut self, error: OrmError) -> OrmError {
        if self.phase == MutationLeasePhase::PossibleEffect && self.exact_failure.is_none() {
            let (error, cause) = crate::execution_diagnostic::capture_write_failure(error);
            self.exact_failure = Some(cause);
            error
        } else {
            error
        }
    }

    /// Publish a projected result only after its exact failure is safe from a queued commit.
    pub(crate) fn complete_sdk<T>(
        mut self,
        result: std::result::Result<T, SdkExecutionDiagnostic>,
    ) -> std::result::Result<T, SdkExecutionDiagnostic> {
        match &result {
            Ok(_) => self.complete_success(),
            Err(error) => self.record_failure(error),
        }
        result
    }

    /// Mark a fully hydrated, fully reserved borrowed result reusable.
    pub(crate) fn complete_success(mut self) {
        self.phase = MutationLeasePhase::Finished;
    }
}

impl Drop for TransactionContextMutationLease {
    fn drop(&mut self) {
        if self.phase == MutationLeasePhase::PossibleEffect {
            self.inner.latch_rollback_only(
                self.exact_failure
                    .take()
                    .unwrap_or_else(SdkExecutionDiagnostic::internal_failure),
            );
        }
    }
}

impl TransactionContext {
    fn require_lifecycle_owner(&self) -> Result<()> {
        if self.owns_lifecycle {
            Ok(())
        } else {
            Err(OrmError::Transaction("Migration callbacks borrow transaction execution; the engine owns commit, rollback and close".into()))
        }
    }

    pub(crate) fn is_scoped_borrow(&self) -> bool {
        !self.owns_lifecycle
    }

    /// Refuse, without waiting, as a statement dispatch on a context that
    /// no longer owns an open transaction does. A context another call
    /// holds is in use, so it counts as open.
    pub(crate) fn require_reusable_now(&self) -> Result<()> {
        match self.inner.try_lock() {
            Ok(inner) => active_transaction_ref(&inner).map(|_| ()),
            Err(_) => Ok(()),
        }
    }

    pub(crate) fn borrowed(mut self) -> Self {
        self.owns_lifecycle = false;
        self
    }

    pub(crate) async fn detach_borrowed(&self) -> Result<super::eager::EagerTransaction> {
        self.inner
            .lock()
            .await
            .detach_borrowed()
            .ok_or_else(consumed_error)
    }

    pub(crate) fn detach_borrowed_now(&self) -> Option<super::eager::EagerTransaction> {
        self.inner.try_lock().ok()?.detach_borrowed()
    }

    pub(crate) fn abandon_borrowed(&self) {
        let inner = Arc::clone(&self.inner);
        // Invalidate escaped handles immediately when no operation owns the
        // mutex. Otherwise close after that operation releases its lease.
        let transaction = match inner.try_lock() {
            Ok(mut state) => {
                state.state = TransactionContextState::Closed;
                Some(state.transaction.take())
            }
            Err(_) => None,
        };
        let close = async move {
            let transaction = match transaction {
                Some(transaction) => transaction,
                None => {
                    let mut state = inner.lock().await;
                    state.state = TransactionContextState::Closed;
                    state.transaction.take()
                }
            };
            if let Some(mut transaction) = transaction {
                let _ = transaction.close().await;
            }
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(close);
        } else {
            // Drop never waits for an operation holding the context mutex or
            // for provider cleanup, even outside a Tokio runtime.
            if let Err(error) = std::thread::Builder::new()
                .name("migration-transaction-close".into())
                .spawn(move || match tokio::runtime::Builder::new_current_thread()
                    .enable_all().build() {
                    Ok(runtime) => runtime.block_on(close),
                    Err(error) => tracing::error!(%error, "could not run abandoned migration transaction cleanup"),
                })
            {
                tracing::error!(%error, "could not spawn abandoned migration transaction cleanup");
            }
        }
    }

    pub(crate) fn new(
        inner: super::eager::EagerTransaction,
        tx_type: TxType,
        match_capabilities: CapabilitySet,
        server_version: Option<Version>,
        execution_identity: DatabaseExecutionIdentity,
        answer_limits: Option<QueryExecutionResourceLimits>,
    ) -> Self {
        let given_transport = inner
            .provider_ref()
            .is_ok_and(|provider| provider.supports_given_rows());
        let given_stage = server_version.is_some() && given_transport;
        Self {
            owns_lifecycle: true,
            migration_controls: None,
            inner: Arc::new(Mutex::new(TransactionContextInner {
                transaction: Some(inner),
                state: TransactionContextState::Active,
                rollback_only_cause: None,
            })),
            tx_type,
            match_capabilities,
            server_version,
            given_stage,
            given_transport,
            execution_identity,
            answer_limits,
            query_limits: None,
            lints: None,
        }
    }

    pub(super) fn with_query_limits(
        mut self,
        limits: Option<Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Self {
        self.query_limits = limits;
        self
    }

    pub(super) fn with_lints(
        mut self,
        lints: Option<Arc<type_bridge_contract::query_plan::lint::LintLevels>>,
    ) -> Self {
        self.lints = lints;
        self
    }

    /// The lint levels statements executed here run under, inherited from
    /// the database handle.
    #[must_use]
    pub fn lints(&self) -> &type_bridge_contract::query_plan::lint::LintLevels {
        self.lints
            .as_deref()
            .unwrap_or(&type_bridge_contract::query_plan::lint::DEFAULT_LINT_LEVELS)
    }

    /// Immutable query policy inherited from the connection.
    #[must_use]
    pub fn query_limits(&self) -> type_bridge_contract::limits::QueryLimits {
        self.query_limits
            .as_deref()
            .copied()
            .unwrap_or(type_bridge_contract::limits::QueryLimits::PLAN)
    }

    /// [`super::Database::given_query_limits`] of the connection.
    #[doc(hidden)]
    #[must_use]
    pub fn given_query_limits(&self) -> Option<type_bridge_contract::limits::QueryLimits> {
        self.query_limits.as_deref().copied()
    }

    pub(crate) fn shared_query_limits(
        &self,
    ) -> Option<&Arc<type_bridge_contract::limits::QueryLimits>> {
        self.query_limits
            .as_ref()
            .filter(|limits| ***limits != type_bridge_contract::limits::QueryLimits::PLAN)
    }

    pub(crate) const fn execution_identity(&self) -> &DatabaseExecutionIdentity {
        &self.execution_identity
    }

    /// Return the immutable generated direct-connection answer ceiling.
    #[doc(hidden)]
    #[must_use]
    pub const fn answer_limits(&self) -> Option<QueryExecutionResourceLimits> {
        self.answer_limits
    }

    /// Budget for a step executing in this context. A migration keeps its
    /// owner's cancellation signal and absolute deadline across callback calls.
    #[doc(hidden)]
    pub fn step_execution_budget(
        &self,
    ) -> Result<(
        QueryExecutionResourceLimits,
        crate::AnswerCancellation,
        crate::QueryExecutionDeadline,
    )> {
        self.require_reusable_now()?;
        let limits = self.answer_limits.unwrap_or_default();
        let deadline = crate::QueryExecutionDeadline::for_limits(limits);
        let (signal, deadline) = match self.migration_controls.as_deref() {
            Some((signal, outer)) => (signal.clone(), deadline.earliest(*outer)),
            None => (crate::AnswerCancellation::default(), deadline),
        };
        Ok((limits, signal, deadline))
    }

    /// Acquire the private whole-mutation lifecycle fence.
    pub(crate) fn require_mutation_transaction(&self) -> Result<()> {
        if self.tx_type != TxType::Write {
            return Err(OrmError::Transaction(
                "Projected batch mutations require a write transaction".into(),
            ));
        }
        Ok(())
    }

    pub(crate) async fn acquire_mutation_lease(&self) -> Result<TransactionContextMutationLease> {
        self.require_mutation_transaction()?;
        let mut inner = Arc::clone(&self.inner).lock_owned().await;
        if inner.state == TransactionContextState::RolledBack {
            inner.state = TransactionContextState::Active;
        }
        if inner.state != TransactionContextState::Active || inner.transaction.is_none() {
            return Err(inner.inactive_error());
        }
        Ok(TransactionContextMutationLease {
            inner,
            phase: MutationLeasePhase::PreDispatch,
            exact_failure: None,
            server_version: self.server_version.clone(),
            given_stage: self.given_stage,
        })
    }

    /// Return the lifecycle state shared by all clones.
    #[doc(hidden)]
    pub async fn lifecycle_state(&self) -> TransactionContextState {
        self.inner.lock().await.state
    }

    /// Return the first redacted failure that made this transaction rollback-only.
    #[doc(hidden)]
    pub async fn rollback_only_cause(&self) -> Option<SdkExecutionDiagnostic> {
        self.inner.lock().await.rollback_only_cause.clone()
    }

    /// Make an active transaction rollback-only while retaining its first cause.
    ///
    /// The diagnostic is already a redacted, binding-neutral value and is cloned
    /// into shared state. Callers that invoke this after provider dispatch must
    /// already hold an executor-level exclusive lease spanning dispatch through
    /// this latch; calling it after an ordinary query returns is not race-safe
    /// against a competing clone that commits.
    #[doc(hidden)]
    pub async fn latch_rollback_only(&self, diagnostic: &SdkExecutionDiagnostic) {
        self.inner
            .lock()
            .await
            .latch_rollback_only(diagnostic.clone());
    }

    /// Execute a query on the shared transaction.
    pub async fn query(&self, typeql: &str) -> Result<QueryResult> {
        let mut guard = self.inner.lock().await;
        let tx = active_transaction(&mut guard)?;
        tx.query(typeql).await
    }

    /// Execute raw TypeQL on this exact transaction and return the ordinary
    /// raw API's encoded JSON answer. This never changes lifecycle ownership.
    pub async fn execute_query(&self, typeql: &str) -> std::result::Result<Vec<u8>, RawQueryError> {
        self.execute_query_classified(typeql)
            .await
            .map_err(|error| match error {
                ContextQueryError::Raw(error) => error,
                ContextQueryError::Refused(cause) => {
                    RawQueryError::refusal(cause.code().as_str(), cause.error_message())
                }
            })
    }

    /// Keep a stored write diagnostic separate from an unchecked provider reply.
    #[doc(hidden)]
    pub async fn execute_query_classified(
        &self,
        typeql: &str,
    ) -> std::result::Result<Vec<u8>, ContextQueryError> {
        let mut guard = self.inner.lock().await;
        let tx = active_transaction(&mut guard).map_err(|error| match error {
            OrmError::ExecutionDiagnostic(cause) => ContextQueryError::Refused(cause),
            _ => ContextQueryError::Refused(Box::new(SdkExecutionDiagnostic::from_code(
                ErrorCode::RAW_TRANSACTION_CLOSED,
            ))),
        })?;
        let query = direct_query(tx, typeql);
        let (result, aborted) = match self.migration_controls.as_deref() {
            Some((signal, _)) => tokio::select! {
                biased;
                () = signal.cancelled() => return Err(RawQueryError::refusal(
                    ErrorCode::PROVIDER_CANCELLED.as_str(),
                    "raw query execution was cancelled",
                ).into()),
                outcome = query => outcome,
            },
            None => query.await,
        };
        if aborted {
            guard.latch_rollback_only(SdkExecutionDiagnostic::from_code(
                ErrorCode::RAW_TRANSACTION_FAILED,
            ));
        }
        result.map_err(ContextQueryError::Raw)
    }

    /// Stream a prepared read while preserving the caller's transaction lifecycle.
    pub(crate) async fn dispatch_read_plan_bounded(
        &self,
        query: &super::staged::StagedQuery,
        limits: AnswerLimits,
        consumer: &mut dyn AnswerConsumer,
    ) -> Result<BoundedAnswerStats> {
        if query.writes || query.snapshot.is_some() {
            return Err(OrmError::Transaction(
                "Bounded reads cannot dispatch writes or snapshots".into(),
            ));
        }
        let mut guard = self.inner.lock().await;
        let tx = active_transaction(&mut guard)?;
        tracing::trace!(target: "type_bridge.io", statement = query.redacted_typeql.as_deref().unwrap_or("<redacted statement>"), "type_bridge.io.provider.statement");
        match query.rows.as_ref() {
            Some(rows) => {
                tx.query_plan_with_rows_bounded(&query.typeql, rows.clone(), limits, consumer)
                    .await
            }
            None => tx.query_plan_bounded(&query.typeql, limits, consumer).await,
        }
    }

    /// Lower one trusted plan for this transaction without dispatching
    /// it. A failure here means nothing reached the provider.
    ///
    /// Inputs travel as `given` rows, so the caller builds literal-only
    /// plans for connections without the `given` stage.
    pub(crate) async fn prepare_plan(
        &self,
        plan: &type_bridge_contract::query_plan::QueryPlan,
    ) -> Result<crate::session::staged::StagedQuery> {
        crate::query_plan_exec::check_provider(plan, self.server_version.clone())
            .map_err(plan_diagnostic_error)?;
        let query =
            crate::query_plan_exec::prepare_statement(plan, self.lower_options().await?, true)
                .map_err(plan_diagnostic_error)?;
        Ok(query)
    }

    /// Resolve a dispatched plan answer.
    pub(crate) fn resolve_plan(
        plan: &type_bridge_contract::query_plan::QueryPlan,
        answer: QueryResult,
    ) -> Result<crate::query_plan_exec::PlanAnswer> {
        crate::query_plan_exec::resolve_plan(plan, answer).map_err(plan_diagnostic_error)
    }

    /// Execute a `given`-stage query with input rows on the shared transaction.
    ///
    /// Requires a connection whose provider transports `given` rows; see
    /// [`Database::check_given_stage_support`](super::database::Database::check_given_stage_support).
    pub async fn query_with_rows(&self, typeql: &str, rows: GivenRowsSpec) -> Result<QueryResult> {
        let mut guard = self.inner.lock().await;
        let tx = active_transaction(&mut guard)?;
        tx.query_with_rows(typeql, rows).await
    }

    /// Return whether both the borrowed transaction transport and its
    /// authoritatively negotiated server can execute a `given` stage.
    pub(crate) async fn supports_given_stage(&self) -> Result<bool> {
        let guard = self.inner.lock().await;
        active_transaction_ref(&guard)?;
        Ok(self.given_stage)
    }

    /// How a plan lowers for this transaction's server and provider.
    pub(crate) async fn lower_options(&self) -> Result<crate::execution_program::LowerOptions> {
        Ok(crate::execution_program::LowerOptions {
            given: self.supports_given_stage().await?,
        })
    }

    pub(crate) const fn captured_given_transport(&self) -> bool {
        self.given_transport
    }

    pub(crate) const fn captured_given_stage(&self) -> bool {
        self.given_stage
    }

    /// Commit the shared transaction.
    pub async fn commit(&self) -> Result<()> {
        self.require_lifecycle_owner()?;
        let mut inner = self.inner.lock().await;
        let mut transaction = begin_commit(&mut inner)?;
        let result = transaction.commit().await;
        inner.state = if result.is_ok() {
            TransactionContextState::Committed
        } else {
            TransactionContextState::CommitOutcomeUnknown
        };
        result
    }

    /// Commit while retaining provider durability certainty when available.
    ///
    /// This consumes the shared transaction exactly once, just like
    /// [`Self::commit`]. Recovery-aware binding runtimes can distinguish a
    /// provider-proven abort from an unknown commit outcome without exposing
    /// provider text across their public boundary.
    pub async fn commit_classified(&self) -> std::result::Result<(), ClassifiedCommitError> {
        self.require_lifecycle_owner()
            .map_err(ClassifiedCommitError::from)?;
        self.commit_classified_once()
            .await
            .map_err(|error| match error {
                CommitOnceError::Refused(error) => error.into(),
                CommitOnceError::Dispatched(error) => error,
            })
    }

    /// Commit with the exact redacted binding-neutral diagnostic contract.
    #[doc(hidden)]
    pub async fn commit_sdk(&self) -> std::result::Result<(), SdkExecutionDiagnostic> {
        self.require_lifecycle_owner().map_err(|error| {
            crate::execution_diagnostic::lower_execution_error(error, SdkProviderOperation::Write)
        })?;
        self.commit_classified_once()
            .await
            .map_err(|error| match error {
                CommitOnceError::Refused(error) => {
                    crate::execution_diagnostic::lower_execution_error(
                        error,
                        SdkProviderOperation::Write,
                    )
                }
                CommitOnceError::Dispatched(error) => {
                    crate::execution_diagnostic::lower_commit_error(&error)
                }
            })
    }

    /// Roll back writes and retain this shared context for more work.
    pub async fn rollback(&self) -> Result<()> {
        self.require_lifecycle_owner()?;
        let mut inner = self.inner.lock().await;
        let mut transaction = match inner.state {
            TransactionContextState::RolledBack => return Ok(()),
            TransactionContextState::Active | TransactionContextState::RollbackOnly => {
                // A dispatched rollback owns the provider resource. If its
                // future is dropped or fails, that resource is not reusable.
                inner.state = TransactionContextState::Closed;
                inner.transaction.take().ok_or_else(consumed_error)?
            }
            TransactionContextState::Committed
            | TransactionContextState::DefinitelyAborted
            | TransactionContextState::CommitOutcomeUnknown
            | TransactionContextState::Closed => return Err(consumed_error()),
        };

        let result = transaction.rollback().await;
        match &result {
            Ok(()) => {
                inner.transaction = Some(transaction);
                inner.rollback_only_cause = None;
                inner.state = TransactionContextState::RolledBack;
            }
            Err(_) => {
                let _ = transaction.close().await;
                if inner.rollback_only_cause.is_none() {
                    inner.rollback_only_cause = Some(SdkExecutionDiagnostic::provider_failure(
                        SdkProviderOperation::Rollback,
                    ));
                }
            }
        }
        result
    }

    /// Close the shared transaction without committing.
    pub async fn close(&self) -> Result<()> {
        self.require_lifecycle_owner()?;
        let transaction = {
            let mut inner = self.inner.lock().await;
            match inner.state {
                TransactionContextState::Active
                | TransactionContextState::RollbackOnly
                | TransactionContextState::RolledBack => {
                    inner.state = TransactionContextState::Closed;
                    inner.transaction.take()
                }
                TransactionContextState::Committed
                | TransactionContextState::DefinitelyAborted
                | TransactionContextState::CommitOutcomeUnknown
                | TransactionContextState::Closed => None,
            }
        };
        let Some(mut transaction) = transaction else {
            return Ok(());
        };
        transaction.close().await
    }

    pub(crate) fn server_version(&self) -> Option<Version> {
        self.server_version.clone()
    }

    /// The transaction type.
    pub fn tx_type(&self) -> TxType {
        self.tx_type
    }

    /// Execute read plans on Read, Write or Schema contexts, and write plans on
    /// Write or Schema contexts, under one answer policy and deadline.
    /// The caller retains transaction ownership.
    pub fn execute_plans<'a>(
        &'a self,
        plans: &'a [type_bridge_contract::query_plan::QueryPlan],
        limits: &'a QueryExecutionResourceLimits,
        cancellation: &'a super::backend::AnswerCancellation,
        deadline: crate::QueryExecutionDeadline,
    ) -> impl std::future::Future<Output = Result<Vec<crate::session::staged::PlanAnswer>>> + 'a
    {
        self.execute_plan_stack(
            crate::execution_program::ExecutionProgram::Bound(plans),
            limits,
            cancellation,
            deadline,
        )
    }

    /// Execute a validated result-reference stack in this context's transaction.
    /// Invocation IIDs bind to preceding answers without opening a nested
    /// transaction. Any failure after write dispatch leaves the context rollback-only.
    pub async fn execute_staged_plans(
        &self,
        entries: &[type_bridge_contract::query_remote::StagedPlan],
        schema: &type_bridge_contract::schema::DeclaredSchema,
        limits: &QueryExecutionResourceLimits,
        cancellation: &super::backend::AnswerCancellation,
        deadline: crate::QueryExecutionDeadline,
    ) -> Result<Vec<crate::session::staged::PlanAnswer>> {
        self.require_reusable_now()?;
        let stack = crate::execution_program::ExecutionProgram::Staged { entries, schema };
        stack
            .validate_dependencies()
            .map_err(plan_diagnostic_error)?;
        self.execute_plan_stack(stack, limits, cancellation, deadline)
            .await
    }

    pub(crate) fn execute_plan_stack(
        &self,
        stack: crate::execution_program::ExecutionProgram<'_>,
        limits: &QueryExecutionResourceLimits,
        cancellation: &super::backend::AnswerCancellation,
        deadline: crate::QueryExecutionDeadline,
    ) -> impl std::future::Future<Output = Result<Vec<crate::session::staged::PlanAnswer>>> {
        self.execute_plan_stack_checked(stack, limits, cancellation, deadline, Ok)
    }

    /// [`Self::execute_plan_stack`], with `check` judging the answers while
    /// a writing stack still holds its mutation lease: a refused answer
    /// leaves the context rollback-only before any other use of it can
    /// commit.
    pub(crate) fn execute_plan_stack_checked<T>(
        &self,
        stack: crate::execution_program::ExecutionProgram<'_>,
        limits: &QueryExecutionResourceLimits,
        cancellation: &super::backend::AnswerCancellation,
        deadline: crate::QueryExecutionDeadline,
        check: impl FnOnce(Vec<crate::session::staged::PlanAnswer>) -> Result<T> + Send,
    ) -> impl std::future::Future<Output = Result<T>> {
        use tracing::Instrument;
        let collect = limits.collect_phase_timestamps
            || self
                .answer_limits
                .is_some_and(|policy| policy.collect_phase_timestamps);
        let span = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.execute", transport = "borrowed");
        crate::execution_phases::observe_orm(
            deadline.started(),
            collect,
            self.execute_plan_stack_inner(stack, limits, cancellation, deadline, check),
        )
        .instrument(span)
    }

    #[allow(
        clippy::manual_async_fn,
        reason = "avoid duplicate async argument captures in manager futures"
    )]
    fn execute_plan_stack_inner<T>(
        &self,
        stack: crate::execution_program::ExecutionProgram<'_>,
        limits: &QueryExecutionResourceLimits,
        cancellation: &super::backend::AnswerCancellation,
        deadline: crate::QueryExecutionDeadline,
        check: impl FnOnce(Vec<crate::session::staged::PlanAnswer>) -> Result<T> + Send,
    ) -> impl std::future::Future<Output = Result<T>> {
        async move {
            self.require_reusable_now()?;
            let writes = stack
                .plans()
                .any(type_bridge_contract::query_plan::QueryPlan::writes);
            if self.tx_type == TxType::Read && writes {
                return Err(crate::match_request::MatchError::new(
                    ErrorCode::QUERY_PLAN_READ_ONLY,
                    "one-shot plan execution requires read-only plans",
                )
                .into());
            }
            let lints: Vec<_> = stack
                .plans()
                .flat_map(|plan| plan.lints().iter().copied())
                .collect();
            crate::execution_program::apply_lints(&lints, self.lints())
                .map_err(plan_diagnostic_error)?;
            for plan in stack.plans() {
                crate::query_plan_exec::check_provider(plan, self.server_version.clone())
                    .map_err(plan_diagnostic_error)?;
            }
            limits
                .validate()
                .map_err(|_| crate::query_plan_exec::invalid_answer_limits())?;
            let policy = self
                .answer_limits
                .map_or(*limits, |ceiling| limits.constrained_by(ceiling));
            let deadline = deadline.earliest(crate::QueryExecutionDeadline::for_limits(policy));
            let limits =
                crate::query_plan_exec::plan_answer_limits(policy, cancellation, deadline)?;
            if writes {
                return Box::pin(async move {
                    let mut inner = super::staged::bounded(&limits.answer, async {
                        Ok(Arc::clone(&self.inner).lock_owned().await)
                    })
                    .await?;
                    active_transaction(&mut inner)?;
                    crate::execution_phases::record(
                        type_bridge_contract::execution_timeline::ExecutionPhase::Accepted,
                    );
                    let mut lease = TransactionContextMutationLease {
                        inner,
                        phase: MutationLeasePhase::PreDispatch,
                        exact_failure: None,
                        server_version: self.server_version.clone(),
                        given_stage: self.given_stage,
                    };
                    let options = crate::execution_program::LowerOptions {
                        given: lease.transaction()?.supports_given_rows(),
                    };
                    let prepared = stack.prepare(options, || {
                        super::backend::BoundedAnswerReader::new(limits.answer.clone())
                            .check_before_read()
                    })?;
                    crate::execution_phases::record(
                        type_bridge_contract::execution_timeline::ExecutionPhase::ExecutionStarted,
                    );
                    let result = crate::query_plan_exec::execute_plan_stack_counted(
                        active_transaction(&mut lease.inner)?,
                        options,
                        stack,
                        &policy,
                        cancellation,
                        deadline,
                        crate::query_plan_exec::PlanAccess::Write(&mut || {
                            lease.phase = MutationLeasePhase::PossibleEffect;
                        }),
                        Some(prepared),
                    )
                    .await;
                    match result.and_then(|(answers, _)| check(answers)) {
                        Ok(checked) => {
                            crate::execution_phases::record(
                                type_bridge_contract::execution_timeline::ExecutionPhase::BeforeCommit,
                            );
                            lease.complete_success();
                            Ok(checked)
                        }
                        Err(error) => Err(lease.complete_error(error)),
                    }
                })
                .await;
            }
            let mut guard =
                super::staged::bounded(&limits.answer, async { Ok(self.inner.lock().await) })
                    .await?;
            let tx = active_transaction(&mut guard)?;
            crate::execution_phases::record(
                type_bridge_contract::execution_timeline::ExecutionPhase::Accepted,
            );
            crate::execution_phases::record(
                type_bridge_contract::execution_timeline::ExecutionPhase::ExecutionStarted,
            );
            let options = crate::execution_program::LowerOptions {
                given: tx.supports_given_rows(),
            };
            let result = crate::query_plan_exec::execute_plan_stack_counted(
                tx,
                options,
                stack,
                &policy,
                cancellation,
                deadline,
                crate::query_plan_exec::PlanAccess::Read(None),
                None,
            )
            .await
            .and_then(|(answers, _)| check(answers));
            if result.is_ok() {
                crate::execution_phases::record(
                    type_bridge_contract::execution_timeline::ExecutionPhase::BeforeCommit,
                );
            }
            result
        }
    }

    /// Execute one validated selected-row request without consuming this read context.
    pub async fn execute_match(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
    ) -> Result<ValidatedMatchResult> {
        self.execute_match_with_limits(registry, validated, MatchExecutionLimits::default())
            .await
    }

    /// Execute one validated selected-row request with caller-tightened limits.
    pub async fn execute_match_with_limits(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
        limits: MatchExecutionLimits,
    ) -> Result<ValidatedMatchResult> {
        SelectedResultExecutor::new(registry, self.match_capabilities.clone(), limits)
            .execute_compatible_borrowed(self, validated, false)
            .await
    }

    /// Generated manager reads share the selected-row executor while allowing
    /// read-after-write in a caller-owned write transaction.
    pub(crate) async fn execute_manager_match_with_limits(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
        limits: MatchExecutionLimits,
    ) -> Result<ValidatedMatchResult> {
        SelectedResultExecutor::new(registry, self.match_capabilities.clone(), limits)
            .execute_compatible_borrowed(self, validated, true)
            .await
    }

    async fn commit_classified_once(&self) -> std::result::Result<(), CommitOnceError> {
        let mut inner = self.inner.lock().await;
        let mut transaction = begin_commit(&mut inner).map_err(CommitOnceError::Refused)?;

        // Only commit dispatch is guarded: a provider panic after dispatch
        // cannot establish whether the write committed. Enclosing construction
        // in the future also catches providers that panic before returning it.
        let commit = async { transaction.commit_classified().await };
        let mut commit = std::pin::pin!(commit);
        let result = poll_fn(|cx| {
            catch_unwind(AssertUnwindSafe(|| commit.as_mut().poll(cx))).unwrap_or_else(|_| {
                std::task::Poll::Ready(Err(ClassifiedCommitError::Driver {
                    certainty: crate::error::CommitFailureCertainty::Unknown,
                    message: "Provider panicked during commit".into(),
                }))
            })
        })
        .await;
        inner.state = match &result {
            Ok(()) => TransactionContextState::Committed,
            Err(ClassifiedCommitError::Driver {
                certainty: crate::error::CommitFailureCertainty::DefinitelyAborted,
                ..
            }) => TransactionContextState::DefinitelyAborted,
            Err(ClassifiedCommitError::Driver {
                certainty: crate::error::CommitFailureCertainty::Unknown,
                ..
            })
            | Err(ClassifiedCommitError::Orm(_)) => TransactionContextState::CommitOutcomeUnknown,
        };
        result.map_err(CommitOnceError::Dispatched)
    }
}

fn begin_commit(inner: &mut TransactionContextInner) -> Result<super::eager::EagerTransaction> {
    match inner.state {
        TransactionContextState::Active | TransactionContextState::RolledBack => {
            let transaction = inner.transaction.take().ok_or_else(consumed_error)?;
            // Commit dispatch is irreversible. If this future is dropped,
            // the provider outcome cannot safely be inferred.
            inner.state = TransactionContextState::CommitOutcomeUnknown;
            Ok(transaction)
        }
        TransactionContextState::RollbackOnly
        | TransactionContextState::Committed
        | TransactionContextState::DefinitelyAborted
        | TransactionContextState::CommitOutcomeUnknown
        | TransactionContextState::Closed => Err(inner.inactive_error()),
    }
}

fn active_transaction(
    inner: &mut TransactionContextInner,
) -> Result<&mut (dyn TransactionOps + 'static)> {
    if inner.state == TransactionContextState::RolledBack {
        inner.state = TransactionContextState::Active;
    }
    if inner.state != TransactionContextState::Active {
        return Err(inner.inactive_error());
    }
    inner
        .transaction
        .as_mut()
        .ok_or_else(consumed_error)?
        .provider_mut()
}

fn active_transaction_ref(inner: &TransactionContextInner) -> Result<&dyn TransactionOps> {
    if !matches!(
        inner.state,
        TransactionContextState::Active | TransactionContextState::RolledBack
    ) {
        return Err(inner.inactive_error());
    }
    inner
        .transaction
        .as_ref()
        .ok_or_else(consumed_error)?
        .provider_ref()
}

fn consumed_error() -> OrmError {
    OrmError::Transaction("Transaction already consumed".into())
}

pub(super) fn transaction_rollback_only_diagnostic() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::from_code(ErrorCode::TRANSACTION_ROLLBACK_ONLY)
}

impl Clone for TransactionContext {
    fn clone(&self) -> Self {
        Self {
            owns_lifecycle: self.owns_lifecycle,
            migration_controls: self.migration_controls.clone(),
            inner: Arc::clone(&self.inner),
            tx_type: self.tx_type,
            match_capabilities: self.match_capabilities.clone(),
            server_version: self.server_version.clone(),
            given_stage: self.given_stage,
            given_transport: self.given_transport,
            execution_identity: self.execution_identity.clone(),
            answer_limits: self.answer_limits,
            query_limits: self.query_limits.clone(),
            lints: self.lints.clone(),
        }
    }
}

/// A plan that cannot lower or answer is a contract failure, never provider
/// prose; it keeps its diagnostic code.
fn plan_diagnostic_error(diagnostic: type_bridge_contract::diagnostic::Diagnostic) -> OrmError {
    crate::execution_diagnostic::plan_answer_error(diagnostic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CommitFailureCertainty;
    use crate::session::backend::{BoxFuture, QueryResult};
    use std::future::pending;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;
    use type_bridge_contract::error_code::ErrorCategory;
    use type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome;

    #[derive(Clone, Copy)]
    enum CommitResult {
        Success,
        DefinitelyAborted,
        Unknown,
        LegacyFailure,
        UnclassifiedDiagnostic,
        Panic,
        PanicBeforeFuture,
    }

    #[derive(Default)]
    struct Calls {
        closed: Notify,
        close_thread: std::sync::Mutex<Option<std::thread::ThreadId>>,
        queries: AtomicUsize,
        commits: AtomicUsize,
        classified_commits: AtomicUsize,
        rollbacks: AtomicUsize,
        closes: AtomicUsize,
    }

    #[derive(Default)]
    struct Gate {
        entered: Notify,
    }

    struct LifecycleTransaction {
        calls: Arc<Calls>,
        commit_result: CommitResult,
        rollback_fails: bool,
        close_fails: bool,
        commit_gate: Option<Arc<Gate>>,
        rollback_gate: Option<Arc<Gate>>,
        close_gate: Option<Arc<Gate>>,
        deletion_gate: Option<Arc<Gate>>,
    }

    impl TransactionOps for LifecycleTransaction {
        fn query_with_rows(
            &mut self,
            typeql: &str,
            _: GivenRowsSpec,
        ) -> BoxFuture<'_, Result<QueryResult>> {
            self.query(typeql)
        }

        fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult>> {
            self.calls.queries.fetch_add(1, Ordering::SeqCst);
            let gate = self.deletion_gate.clone();
            let deleting = typeql.contains("delete");
            Box::pin(async move {
                if let Some(gate) = gate {
                    if deleting {
                        gate.entered.notify_one();
                        return pending().await;
                    }
                    return Ok(QueryResult::Documents(vec![serde_json::json!({
                        "_iid":"0x01", "_type":"doctor", "attributes":{"name":"alice", "on-call":true}
                    })]));
                }
                Ok(QueryResult::Ok)
            })
        }

        fn commit(&mut self) -> BoxFuture<'_, Result<()>> {
            self.calls.commits.fetch_add(1, Ordering::SeqCst);
            let result = self.commit_result;
            let gate = self.commit_gate.clone();
            Box::pin(async move {
                if let Some(gate) = gate {
                    gate.entered.notify_one();
                    pending().await
                }
                match result {
                    CommitResult::Panic | CommitResult::PanicBeforeFuture => {
                        panic!("private commit panic")
                    }
                    CommitResult::Success => Ok(()),
                    CommitResult::LegacyFailure
                    | CommitResult::UnclassifiedDiagnostic
                    | CommitResult::DefinitelyAborted
                    | CommitResult::Unknown => {
                        Err(OrmError::Transaction("private provider commit text".into()))
                    }
                }
            })
        }

        fn commit_classified(
            &mut self,
        ) -> BoxFuture<'_, std::result::Result<(), ClassifiedCommitError>> {
            self.calls.classified_commits.fetch_add(1, Ordering::SeqCst);
            if matches!(self.commit_result, CommitResult::PanicBeforeFuture) {
                panic!("private commit construction panic");
            }
            let result = self.commit_result;
            let gate = self.commit_gate.clone();
            Box::pin(async move {
                if let Some(gate) = gate {
                    gate.entered.notify_one();
                    pending().await
                }
                match result {
                    CommitResult::Panic | CommitResult::PanicBeforeFuture => {
                        panic!("private commit panic")
                    }
                    CommitResult::Success => Ok(()),
                    CommitResult::DefinitelyAborted => Err(ClassifiedCommitError::Driver {
                        certainty: CommitFailureCertainty::DefinitelyAborted,
                        message: "private definitely-aborted text".into(),
                    }),
                    CommitResult::Unknown => Err(ClassifiedCommitError::Driver {
                        certainty: CommitFailureCertainty::Unknown,
                        message: "private unknown-outcome text".into(),
                    }),
                    CommitResult::UnclassifiedDiagnostic => {
                        Err(ClassifiedCommitError::from(OrmError::ExecutionDiagnostic(
                            Box::new(SdkExecutionDiagnostic::data_operation_cancelled()),
                        )))
                    }
                    CommitResult::LegacyFailure => Err(ClassifiedCommitError::from(
                        OrmError::Transaction("private provider commit text".into()),
                    )),
                }
            })
        }

        fn rollback(&mut self) -> BoxFuture<'_, Result<()>> {
            self.calls.rollbacks.fetch_add(1, Ordering::SeqCst);
            let fails = self.rollback_fails;
            let gate = self.rollback_gate.clone();
            Box::pin(async move {
                if let Some(gate) = gate {
                    gate.entered.notify_one();
                    pending().await
                }
                if fails {
                    Err(OrmError::Transaction("private rollback path secret".into()))
                } else {
                    Ok(())
                }
            })
        }

        fn close(&mut self) -> BoxFuture<'_, Result<()>> {
            self.calls.closes.fetch_add(1, Ordering::SeqCst);
            *self.calls.close_thread.lock().unwrap() = Some(std::thread::current().id());
            self.calls.closed.notify_one();
            let fails = self.close_fails;
            let gate = self.close_gate.clone();
            Box::pin(async move {
                if let Some(gate) = gate {
                    gate.entered.notify_one();
                    pending().await
                }
                if fails {
                    Err(OrmError::Transaction("private close path secret".into()))
                } else {
                    Ok(())
                }
            })
        }
    }

    fn new_context(
        commit_result: CommitResult,
        rollback_fails: bool,
        close_fails: bool,
        commit_gate: Option<Arc<Gate>>,
        rollback_gate: Option<Arc<Gate>>,
        close_gate: Option<Arc<Gate>>,
    ) -> (TransactionContext, Arc<Calls>) {
        let calls = Arc::new(Calls::default());
        let context = TransactionContext::new(
            super::super::eager::EagerTransaction::new(
                Box::new(LifecycleTransaction {
                    calls: Arc::clone(&calls),
                    commit_result,
                    rollback_fails,
                    close_fails,
                    commit_gate,
                    rollback_gate,
                    close_gate,
                    deletion_gate: None,
                }),
                TxType::Write,
                None,
            ),
            TxType::Write,
            CapabilitySet::new(),
            None,
            DatabaseExecutionIdentity::isolated("transaction-lifecycle-test"),
            None,
        );
        (context, calls)
    }

    fn active_context() -> (TransactionContext, Arc<Calls>) {
        new_context(CommitResult::Success, false, false, None, None, None)
    }

    #[tokio::test]
    async fn callback_context_rejects_lifecycle_and_invalidates_every_clone() {
        let (context, calls) = active_context();
        let context = context.borrowed();
        let escaped = context.clone();
        assert!(context.commit().await.is_err());
        assert!(context.commit_classified().await.is_err());
        assert!(context.commit_sdk().await.is_err());
        assert!(context.rollback().await.is_err());
        assert!(context.close().await.is_err());
        context.query("insert $p isa person;").await.unwrap();
        let mut restored = context.detach_borrowed().await.unwrap();
        assert!(escaped.query("insert $p isa person;").await.is_err());
        restored.query("insert $p isa person;").await.unwrap();
        restored.commit().await.unwrap();
        assert_eq!(calls.queries.load(Ordering::SeqCst), 2);
        assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn abandoned_callback_closes_without_committing_and_refuses_escaped_handles() {
        let (context, calls) = active_context();
        let context = context.borrowed();
        context.abandon_borrowed();
        assert!(context.query("insert $p isa person;").await.is_err());
        tokio::task::yield_now().await;
        assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
        assert_eq!(calls.closes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn contended_abandoned_callback_returns_before_the_lock_is_released() {
        assert_contended_abandonment(false);
    }

    #[test]
    fn contended_abandoned_callback_uses_the_current_runtime_without_blocking() {
        assert_contended_abandonment(true);
    }

    fn assert_contended_abandonment(enter_runtime: bool) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let handle = runtime.handle().clone();
        let (context, calls) = active_context();
        let context = context.borrowed();
        let lock = context.inner.try_lock().unwrap();
        let escaped = context.clone();
        let (returned, received) = std::sync::mpsc::channel();
        let dropping = std::thread::spawn(move || {
            let _entered = enter_runtime.then(|| handle.enter());
            escaped.abandon_borrowed();
            returned.send(()).unwrap();
        });
        let result = received.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(calls.closes.load(Ordering::SeqCst), 0);
        drop(lock);
        dropping.join().unwrap();
        result.expect("Drop must return while the mutex is still held");
        runtime.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(5), calls.closed.notified())
                .await
                .unwrap();
            assert!(context.query("insert $p isa person;").await.is_err());
        });
        assert_eq!(calls.closes.load(Ordering::SeqCst), 1);
        assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
        if enter_runtime {
            assert_eq!(
                *calls.close_thread.lock().unwrap(),
                Some(std::thread::current().id()),
                "provider cleanup must run on the original current-thread runtime"
            );
        }
    }

    #[test]
    fn abandoned_callback_closes_outside_a_tokio_runtime() {
        let (context, calls) = active_context();
        let context = context.borrowed();
        context.abandon_borrowed();
        assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(5), calls.closed.notified())
                .await
                .unwrap();
        });
        assert_eq!(calls.closes.load(Ordering::SeqCst), 1);
        assert!(
            runtime
                .block_on(context.query("insert $p isa person;"))
                .is_err()
        );
    }

    struct PlanTransaction {
        calls: Arc<Calls>,
        malformed: bool,
    }

    impl TransactionOps for PlanTransaction {
        fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult>> {
            self.calls.queries.fetch_add(1, Ordering::SeqCst);
            let malformed = self.malformed;
            // A counted plan answers its one reduced row, here zero.
            let counted = typeql.contains("$PlanCount = count");
            Box::pin(async move {
                Ok(if malformed {
                    QueryResult::Ok
                } else if counted {
                    QueryResult::Rows(vec![serde_json::json!({"PlanCount": {
                        "category": "Value", "value_type": "integer", "value": 0
                    }})])
                } else {
                    QueryResult::Rows(vec![])
                })
            })
        }
        fn commit(&mut self) -> BoxFuture<'_, Result<()>> {
            self.calls.commits.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn rollback(&mut self) -> BoxFuture<'_, Result<()>> {
            self.calls.rollbacks.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn close(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn plan_context(kind: TxType, malformed: bool) -> (TransactionContext, Arc<Calls>) {
        let calls = Arc::new(Calls::default());
        let context = TransactionContext::new(
            super::super::eager::EagerTransaction::new(
                Box::new(PlanTransaction {
                    calls: Arc::clone(&calls),
                    malformed,
                }),
                kind,
                None,
            ),
            kind,
            CapabilitySet::new(),
            None,
            DatabaseExecutionIdentity::isolated("public-plan-context"),
            None,
        );
        (context, calls)
    }

    #[tokio::test(start_paused = true)]
    async fn interrupted_write_keeps_one_timestamp_through_the_call_boundary() {
        let (context, calls) = plan_context(TxType::Write, false);
        let policy = QueryExecutionResourceLimits::default();
        let deadline = crate::QueryExecutionDeadline::for_limits(policy);
        let refused = crate::execution_phases::observe_orm(deadline.started(), true, async {
            let plans = [crate::query_plan_exec::race::touch()];
            let result = context
                .execute_plan_stack_checked(
                    crate::execution_program::ExecutionProgram::Bound(&plans),
                    &policy,
                    &crate::AnswerCancellation::default(),
                    deadline,
                    |_| {
                        Err::<(), _>(OrmError::ExecutionDiagnostic(Box::new(
                            SdkExecutionDiagnostic::data_operation_cancelled(),
                        )))
                    },
                )
                .await;
            // Simulate the caller unwinding after the lease recorded the failure.
            tokio::time::advance(std::time::Duration::from_millis(17)).await;
            result
        })
        .await
        .unwrap_err();
        let cause = crate::lower_execution_error(refused, SdkProviderOperation::Write);
        assert_eq!(cause.code(), ErrorCode::PROVIDER_CANCELLED);
        assert_eq!(context.commit_sdk().await.unwrap_err(), cause);
        assert_eq!(context.rollback_only_cause().await, Some(cause));
        assert_eq!(calls.queries.load(Ordering::SeqCst), 1);
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 0);
        context.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn borrowed_write_phases_keep_the_outer_call_clock() {
        let (context, _) = plan_context(TxType::Write, false);
        let policy = QueryExecutionResourceLimits::default();
        let cancellation = crate::AnswerCancellation::default();
        let deadline = crate::QueryExecutionDeadline::for_limits(policy);
        let (diagnostic, phases) =
            crate::execution_phases::observe(deadline.started(), true, async {
                context
                    .execute_plans(
                        &[crate::query_plan_exec::race::touch()],
                        &policy,
                        &cancellation,
                        deadline,
                    )
                    .await
                    .unwrap();
                // Cancellation after execution still belongs to the caller's clock.
                cancellation.cancel();
                deadline.check(&cancellation).unwrap_err()
            })
            .await;
        let diagnostic = phases.unwrap().diagnostic(diagnostic);
        let host = serde_json::to_value(diagnostic.host_json()).unwrap();
        let stamps = host["details"]["execution_timeline"]["value"]["stamps"]
            .as_array()
            .unwrap();
        let names: Vec<_> = stamps
            .iter()
            .map(|stamp| stamp["phase"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "fired",
                "accepted",
                "execution_started",
                "db_write",
                "before_commit",
                "failed"
            ]
        );
        assert_eq!(stamps[3]["statement_index"], 0);
        assert_eq!(stamps.last().unwrap()["failing_phase"], "before_commit");
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
    }

    #[tokio::test]
    async fn a_refusal_before_the_first_write_leaves_the_transaction_reusable() {
        use crate::query_plan_exec::race::{stock_reduce_count, touch};
        let policy = QueryExecutionResourceLimits::default();
        let signal = crate::AnswerCancellation::default();
        let deadline = crate::QueryExecutionDeadline::for_limits(policy);
        for (plans, limit, expected, queries) in [
            (vec![touch()], 0, ErrorCode::STATEMENT_COUNT_LIMIT, 0),
            (
                vec![stock_reduce_count(), touch()],
                2,
                ErrorCode::QUERY_PLAN_ANSWER_SHAPE,
                1,
            ),
        ] {
            let limits = QueryExecutionResourceLimits {
                statements: Some(limit),
                ..policy
            };
            let (context, calls) = active_context();
            let refusal = context
                .execute_plans(&plans, &limits, &signal, deadline)
                .await
                .unwrap_err();
            assert_eq!(
                crate::lower_execution_error(refusal, SdkProviderOperation::Write).code(),
                expected
            );
            assert_eq!(calls.queries.load(Ordering::SeqCst), queries);
            assert_eq!(
                context.lifecycle_state().await,
                TransactionContextState::Active
            );
            assert!(context.rollback_only_cause().await.is_none());
            context.query("insert $x isa person;").await.unwrap();
            context.commit().await.unwrap();
            assert_eq!(calls.commits.load(Ordering::SeqCst), 1);

            let (context, calls) = active_context();
            let mut owner = context.borrowed().detach_borrowed().await.unwrap();
            let refusal = owner
                .execute_plans(&plans, &limits, &signal, deadline)
                .await
                .unwrap_err();
            assert_eq!(
                crate::lower_execution_error(refusal, SdkProviderOperation::Write).code(),
                expected
            );
            assert_eq!(calls.queries.load(Ordering::SeqCst), queries);
            owner.query("insert $x isa person;").await.unwrap();
            owner.commit().await.unwrap();
            assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn public_plan_execution_preserves_transaction_kind_ownership_and_poison() {
        for kind in [TxType::Read, TxType::Write, TxType::Schema] {
            for malformed in [false, true] {
                let (context, calls) = plan_context(kind, malformed);
                if kind == TxType::Schema {
                    context.query("define entity next-to-plan;").await.unwrap();
                }
                let policy = QueryExecutionResourceLimits::default();
                let result = context
                    .execute_plans(
                        &[crate::query_plan_exec::race::touch()],
                        &policy,
                        &crate::AnswerCancellation::default(),
                        crate::QueryExecutionDeadline::for_limits(policy),
                    )
                    .await;
                assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
                if kind == TxType::Read {
                    let error = result.unwrap_err();
                    let OrmError::Match(error) = error else {
                        panic!("typed refusal")
                    };
                    assert_eq!(error.code().as_str(), "query_plan_read_only");
                    assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
                } else if malformed {
                    let cause = crate::lower_execution_error(
                        result.unwrap_err(),
                        SdkProviderOperation::Write,
                    );
                    assert_eq!(cause.code(), ErrorCode::QUERY_PLAN_ANSWER_SHAPE);
                    let dispatched = calls.queries.load(Ordering::SeqCst);
                    assert_eq!(
                        context.lifecycle_state().await,
                        TransactionContextState::RollbackOnly
                    );
                    assert_eq!(context.commit_sdk().await.unwrap_err(), cause);
                    assert_cause(
                        context.query("match $x isa entity;").await.unwrap_err(),
                        &cause,
                    );
                    assert_cause(context.commit().await.unwrap_err(), &cause);
                    assert_cause(
                        context
                            .commit_classified()
                            .await
                            .unwrap_err()
                            .into_orm_error(),
                        &cause,
                    );
                    assert_eq!(calls.queries.load(Ordering::SeqCst), dispatched);
                    context.rollback().await.unwrap();
                    context.query("match $x isa entity;").await.unwrap();
                    assert_eq!(calls.queries.load(Ordering::SeqCst), dispatched + 1);
                    assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
                    assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);
                } else {
                    assert!(matches!(
                        result.unwrap().as_slice(),
                        [super::super::staged::PlanAnswer::Matched(0)]
                    ));
                    assert_eq!(
                        context.lifecycle_state().await,
                        TransactionContextState::Active
                    );
                    context.commit().await.unwrap();
                    assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
                }
            }
        }
    }

    #[tokio::test]
    async fn owned_plan_execution_preserves_transaction_kind_ownership_and_poison() {
        for kind in [TxType::Read, TxType::Write, TxType::Schema] {
            for malformed in [false, true] {
                let calls = Arc::new(Calls::default());
                let mut transaction = super::super::transaction::OwnedTransaction::from_eager(
                    super::super::eager::EagerTransaction::new(
                        Box::new(PlanTransaction {
                            calls: calls.clone(),
                            malformed,
                        }),
                        kind,
                        None,
                    ),
                );
                if kind == TxType::Schema {
                    transaction
                        .query("define entity next-to-plan;")
                        .await
                        .unwrap();
                }
                let policy = QueryExecutionResourceLimits::default();
                let result = transaction
                    .execute_plans(
                        &[crate::query_plan_exec::race::touch()],
                        &policy,
                        &crate::AnswerCancellation::default(),
                        crate::QueryExecutionDeadline::for_limits(policy),
                    )
                    .await;
                assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
                if kind == TxType::Read {
                    let OrmError::Match(error) = result.unwrap_err() else {
                        panic!("typed refusal")
                    };
                    assert_eq!(error.code().as_str(), "query_plan_read_only");
                    assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
                } else if malformed {
                    let cause = crate::lower_execution_error(
                        result.unwrap_err(),
                        SdkProviderOperation::Write,
                    );
                    assert_eq!(cause.code(), ErrorCode::QUERY_PLAN_ANSWER_SHAPE);
                    let dispatched = calls.queries.load(Ordering::SeqCst);
                    assert_cause(
                        transaction.query("match $x isa entity;").await.unwrap_err(),
                        &cause,
                    );
                    assert_cause(transaction.commit().await.unwrap_err(), &cause);
                    assert_cause(
                        transaction
                            .commit_classified()
                            .await
                            .unwrap_err()
                            .into_orm_error(),
                        &cause,
                    );
                    assert_eq!(calls.queries.load(Ordering::SeqCst), dispatched);
                    transaction.rollback().await.unwrap();
                    transaction.query("match $x isa entity;").await.unwrap();
                    assert_eq!(calls.queries.load(Ordering::SeqCst), dispatched + 1);
                    assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
                    assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);
                } else {
                    assert!(matches!(
                        result.unwrap().as_slice(),
                        [super::super::staged::PlanAnswer::Matched(0)]
                    ));
                    transaction.commit().await.unwrap();
                    assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
                }
            }
        }
    }

    #[tokio::test]
    async fn eager_plan_execution_preserves_transaction_kind_ownership_and_poison() {
        for kind in [TxType::Read, TxType::Write, TxType::Schema] {
            for malformed in [false, true] {
                let calls = Arc::new(Calls::default());
                let mut transaction = super::super::eager::EagerTransaction::new(
                    Box::new(PlanTransaction {
                        calls: calls.clone(),
                        malformed,
                    }),
                    kind,
                    None,
                );
                if kind == TxType::Schema {
                    transaction
                        .query("define entity next-to-plan;")
                        .await
                        .unwrap();
                }
                let policy = QueryExecutionResourceLimits::default();
                let result = transaction
                    .execute_plans(
                        &[crate::query_plan_exec::race::touch()],
                        &policy,
                        &crate::AnswerCancellation::default(),
                        crate::QueryExecutionDeadline::for_limits(policy),
                    )
                    .await;
                assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
                if kind == TxType::Read {
                    let OrmError::Match(error) = result.unwrap_err() else {
                        panic!("typed refusal")
                    };
                    assert_eq!(error.code().as_str(), "query_plan_read_only");
                    assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
                } else if malformed {
                    let cause = crate::lower_execution_error(
                        result.unwrap_err(),
                        SdkProviderOperation::Write,
                    );
                    assert_eq!(cause.code(), ErrorCode::QUERY_PLAN_ANSWER_SHAPE);
                    let dispatched = calls.queries.load(Ordering::SeqCst);
                    assert_cause(
                        transaction.query("match $x isa entity;").await.unwrap_err(),
                        &cause,
                    );
                    assert_cause(transaction.commit().await.unwrap_err(), &cause);
                    assert_cause(
                        transaction
                            .commit_classified()
                            .await
                            .unwrap_err()
                            .into_orm_error(),
                        &cause,
                    );
                    assert_eq!(calls.queries.load(Ordering::SeqCst), dispatched);
                    transaction.rollback().await.unwrap();
                    transaction.query("match $x isa entity;").await.unwrap();
                    assert_eq!(calls.queries.load(Ordering::SeqCst), dispatched + 1);
                    assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
                    assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);
                } else {
                    assert!(matches!(
                        result.unwrap().as_slice(),
                        [super::super::staged::PlanAnswer::Matched(0)]
                    ));
                    transaction.commit().await.unwrap();
                    assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
                }
            }
        }
    }

    #[tokio::test]
    async fn clones_share_state_and_first_redacted_rollback_only_cause() {
        let (context, calls) = active_context();
        let clone = context.clone();
        let first = SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write);
        let second = SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Read);

        clone.latch_rollback_only(&first).await;
        context.latch_rollback_only(&second).await;

        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::RollbackOnly
        );
        assert_eq!(clone.rollback_only_cause().await.as_ref(), Some(&first));
        assert_cause(
            context.query("match $x isa thing;").await.unwrap_err(),
            &first,
        );
        assert_cause(clone.step_execution_budget().err().unwrap(), &first);
        let policy = QueryExecutionResourceLimits::default();
        for plan in [
            crate::query_plan_exec::race::stock_reduce_count(),
            crate::query_plan_exec::race::touch(),
        ] {
            let error = clone
                .execute_plans(
                    &[plan],
                    &policy,
                    &crate::AnswerCancellation::default(),
                    crate::QueryExecutionDeadline::for_limits(policy),
                )
                .await
                .unwrap_err();
            assert_cause(error, &first);
        }
        let refusal = clone
            .execute_query_classified("insert $x isa thing;")
            .await
            .unwrap_err();
        assert!(matches!(refusal, ContextQueryError::Refused(cause) if *cause == first));
        let raw = clone
            .execute_query("insert $x isa thing;")
            .await
            .unwrap_err();
        assert_eq!(raw.error_code(), first.code());
        assert_eq!(raw.message, first.error_message());
        assert!(raw.provider_code().is_none());
        assert!(raw.commit_failure().is_none());
        assert_eq!(context.commit_sdk().await.unwrap_err(), first);
        assert_cause(clone.commit().await.unwrap_err(), &first);
        let error = context.commit_classified().await.unwrap_err();
        assert_eq!(error.commit_failure_certainty(), None);
        assert_eq!(crate::lower_classified_commit_error(error), first);
        assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
        assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 0);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::RollbackOnly
        );
        clone.rollback().await.unwrap();
        assert!(context.rollback_only_cause().await.is_none());
        context.query("match $x isa thing;").await.unwrap();
        clone.commit_sdk().await.unwrap();
        assert_eq!(calls.queries.load(Ordering::SeqCst), 1);
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 1);
        assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);
    }

    fn assert_cause(error: OrmError, first: &SdkExecutionDiagnostic) {
        let OrmError::ExecutionDiagnostic(cause) = error else {
            panic!("expected stored execution diagnostic, got {error:?}");
        };
        assert_eq!(cause.as_ref(), first);
    }

    #[tokio::test]
    async fn borrowed_write_failure_returns_to_the_owner_but_not_to_escaped_handles() {
        struct Backend(Arc<Calls>);
        impl crate::session::backend::DriverBackend for Backend {
            fn open_transaction(
                &self,
                _: &str,
                kind: TxType,
            ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>>> {
                assert_eq!(kind, TxType::Write);
                Box::pin(async {
                    Ok(Box::new(PlanTransaction {
                        calls: Arc::clone(&self.0),
                        malformed: false,
                    }) as Box<dyn TransactionOps>)
                })
            }
            fn is_open(&self) -> bool {
                true
            }
        }

        for finish in [true, false] {
            let calls = Arc::new(Calls::default());
            let db =
                crate::Database::with_backend(Box::new(Backend(Arc::clone(&calls))), "callback");
            let mut owner = db.write_transaction().await.unwrap();
            let borrowed = owner.borrow_context(&db).unwrap();
            let escaped = borrowed.context().clone();
            let first = SdkExecutionDiagnostic::from_code(ErrorCode::QUERY_MODEL_EXACTLY_ONE);
            borrowed.context().latch_rollback_only(&first).await;
            if finish {
                assert_cause(borrowed.finish().await.unwrap_err(), &first);
            } else {
                drop(borrowed);
            }
            assert_cause(
                owner
                    .borrow_context(&db)
                    .err()
                    .expect("cannot lend a failed transaction"),
                &first,
            );
            assert!(matches!(
                escaped.query("read").await,
                Err(OrmError::Transaction(_))
            ));
            assert_eq!(
                escaped.execute_query("raw").await.unwrap_err().error_code(),
                ErrorCode::RAW_TRANSACTION_CLOSED
            );
            assert_cause(owner.query("read").await.unwrap_err(), &first);
            assert_cause(owner.commit().await.unwrap_err(), &first);
            assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
            assert_eq!(calls.commits.load(Ordering::SeqCst), 0);
            owner.rollback().await.unwrap();
            owner.query("read").await.unwrap();
            owner.commit().await.unwrap();
            assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);
            assert_eq!(calls.queries.load(Ordering::SeqCst), 1);
            assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn second_sdk_commit_is_a_pre_dispatch_lifecycle_error() {
        let (context, calls) = active_context();
        context.commit_sdk().await.unwrap();

        // The second commit never reaches the provider, so it must not
        // claim an unknown durability outcome.
        let diagnostic = context.commit_sdk().await.unwrap_err();
        assert_eq!(diagnostic.category(), ErrorCategory::Transaction);
        assert_eq!(diagnostic.code().as_str(), "transaction_state_invalid");
        assert!(diagnostic.failure().is_none());
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 1);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Committed
        );
        let OrmError::Transaction(message) = context.commit().await.unwrap_err() else {
            panic!("legacy double commit keeps the released transaction error");
        };
        assert_eq!(message, "Transaction already consumed");
    }

    #[tokio::test]
    async fn legacy_commit_uses_legacy_provider_seam_once() {
        let (context, calls) =
            new_context(CommitResult::LegacyFailure, false, false, None, None, None);

        assert!(matches!(
            context.commit().await,
            Err(OrmError::Transaction(_))
        ));
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::CommitOutcomeUnknown
        );
        assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 0);
        assert!(context.commit().await.is_err());
        assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn dispatch_without_commit_evidence_cannot_redispatch_or_roll_back() {
        for result in [
            CommitResult::Panic,
            CommitResult::PanicBeforeFuture,
            CommitResult::UnclassifiedDiagnostic,
        ] {
            let (context, calls) = new_context(result, false, false, None, None, None);
            let error = context.commit_sdk().await.unwrap_err();
            assert_eq!(
                error,
                SdkExecutionDiagnostic::commit_failure(SdkCommitFailureOutcome::Unknown)
            );
            assert_eq!(
                context.lifecycle_state().await,
                TransactionContextState::CommitOutcomeUnknown
            );
            assert!(context.commit_sdk().await.is_err());
            assert!(context.rollback().await.is_err());
            context.close().await.unwrap();
            assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 1);
            assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 0);
            assert_eq!(calls.closes.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn classified_commit_records_every_terminal_outcome_once() {
        for (result, expected, expected_outcome) in [
            (
                CommitResult::Success,
                TransactionContextState::Committed,
                None,
            ),
            (
                CommitResult::DefinitelyAborted,
                TransactionContextState::DefinitelyAborted,
                Some(SdkCommitFailureOutcome::DefinitelyAborted),
            ),
            (
                CommitResult::Unknown,
                TransactionContextState::CommitOutcomeUnknown,
                Some(SdkCommitFailureOutcome::Unknown),
            ),
            (
                CommitResult::Panic,
                TransactionContextState::CommitOutcomeUnknown,
                Some(SdkCommitFailureOutcome::Unknown),
            ),
        ] {
            let (context, calls) = new_context(result, false, false, None, None, None);
            let commit = context.commit_classified().await;
            assert_eq!(context.lifecycle_state().await, expected);
            assert_eq!(
                commit
                    .as_ref()
                    .err()
                    .and_then(ClassifiedCommitError::commit_failure_certainty)
                    .map(|certainty| match certainty {
                        CommitFailureCertainty::DefinitelyAborted => {
                            SdkCommitFailureOutcome::DefinitelyAborted
                        }
                        CommitFailureCertainty::Unknown => SdkCommitFailureOutcome::Unknown,
                    }),
                expected_outcome
            );
            assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 1);
            assert!(context.commit_classified().await.is_err());
            assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 1);
            context.close().await.unwrap();
            assert_eq!(context.lifecycle_state().await, expected);
            assert_eq!(calls.closes.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn rollback_succeeds_from_active_or_rollback_only_and_is_idempotent() {
        for latch in [false, true] {
            let (context, calls) = active_context();
            if latch {
                context
                    .latch_rollback_only(&SdkExecutionDiagnostic::internal_failure())
                    .await;
            }
            context.rollback().await.unwrap();
            context.clone().rollback().await.unwrap();
            assert_eq!(
                context.lifecycle_state().await,
                TransactionContextState::RolledBack
            );
            assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn rollback_then_query_then_commit_reuses_the_same_provider() {
        let (context, calls) = active_context();
        context
            .latch_rollback_only(&SdkExecutionDiagnostic::internal_failure())
            .await;
        context.rollback().await.unwrap();
        assert!(context.rollback_only_cause().await.is_none());
        context.query("match $x isa marker;").await.unwrap();
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
        context.commit().await.unwrap();
        assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);
        assert_eq!(calls.queries.load(Ordering::SeqCst), 1);
        assert_eq!(calls.commits.load(Ordering::SeqCst), 1);
        assert_eq!(calls.closes.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn failed_rollback_closes_provider_and_retains_the_first_redacted_cause() {
        let (context, calls) = new_context(CommitResult::Success, true, false, None, None, None);
        let first = SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write);
        context.latch_rollback_only(&first).await;

        let error = context.rollback().await.unwrap_err();
        assert!(error.to_string().contains("private rollback path secret"));
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Closed
        );
        assert_eq!(context.rollback_only_cause().await, Some(first));
        assert!(context.rollback().await.is_err());
        assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);

        let (context, _) = new_context(CommitResult::Success, true, false, None, None, None);
        context.rollback().await.unwrap_err();
        let cause = context.rollback_only_cause().await.unwrap();
        assert_eq!(cause.code().as_str(), "provider_operation_failed");
        assert!(!format!("{cause:?}").contains("private rollback path secret"));
    }

    #[tokio::test]
    async fn close_dispatches_once_and_is_terminal_even_on_error() {
        for (latch, fails) in [(false, false), (true, false), (false, true)] {
            let (context, calls) =
                new_context(CommitResult::Success, false, fails, None, None, None);
            if latch {
                context
                    .latch_rollback_only(&SdkExecutionDiagnostic::internal_failure())
                    .await;
            }
            assert_eq!(context.close().await.is_err(), fails);
            context.close().await.unwrap();
            assert_eq!(
                context.lifecycle_state().await,
                TransactionContextState::Closed
            );
            assert_eq!(calls.closes.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn cancelled_lifecycle_awaits_leave_conservative_shared_states() {
        let commit_gate = Arc::new(Gate::default());
        let (context, calls) = new_context(
            CommitResult::Success,
            false,
            false,
            Some(Arc::clone(&commit_gate)),
            None,
            None,
        );
        let task = tokio::spawn({
            let context = context.clone();
            async move { context.commit_classified().await }
        });
        commit_gate.entered.notified().await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::CommitOutcomeUnknown
        );
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 1);

        let rollback_gate = Arc::new(Gate::default());
        let (context, calls) = new_context(
            CommitResult::Success,
            false,
            false,
            None,
            Some(Arc::clone(&rollback_gate)),
            None,
        );
        let task = tokio::spawn({
            let context = context.clone();
            async move { context.rollback().await }
        });
        rollback_gate.entered.notified().await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Closed
        );
        assert_eq!(calls.rollbacks.load(Ordering::SeqCst), 1);

        let close_gate = Arc::new(Gate::default());
        let (context, calls) = new_context(
            CommitResult::Success,
            false,
            false,
            None,
            None,
            Some(Arc::clone(&close_gate)),
        );
        let task = tokio::spawn({
            let context = context.clone();
            async move { context.close().await }
        });
        close_gate.entered.notified().await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Closed
        );
        assert_eq!(calls.closes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn cancelled_deletion_snapshot_cannot_commit_its_borrowed_transaction() {
        let calls = Arc::new(Calls::default());
        let gate = Arc::new(Gate::default());
        let context = TransactionContext::new(
            super::super::eager::EagerTransaction::new(
                Box::new(LifecycleTransaction {
                    calls: Arc::clone(&calls),
                    commit_result: CommitResult::Success,
                    rollback_fails: false,
                    close_fails: false,
                    commit_gate: None,
                    rollback_gate: None,
                    close_gate: None,
                    deletion_gate: Some(Arc::clone(&gate)),
                }),
                TxType::Write,
                None,
            ),
            TxType::Write,
            CapabilitySet::new(),
            None,
            DatabaseExecutionIdentity::isolated("snapshot-cancellation-test"),
            None,
        );
        let task = tokio::spawn({
            let context = context.clone();
            async move {
                let plan = crate::query_plan_exec::race::delete_doctors_returning();
                let query = crate::query_plan_exec::staged_query(&plan, false).unwrap();
                let mut lease = context.acquire_mutation_lease().await.unwrap();
                lease.dispatch_plan(query).await
            }
        });
        gate.entered.notified().await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(calls.queries.load(Ordering::SeqCst), 2);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::RollbackOnly
        );
        assert!(context.commit().await.is_err());
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 0);
        context.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn malformed_deletion_snapshot_poison_latches_the_borrowed_transaction() {
        let (context, calls) = active_context();
        let plan = crate::query_plan_exec::race::delete_doctors_returning();
        let query = crate::query_plan_exec::staged_query(&plan, false).unwrap();
        let mut lease = context.acquire_mutation_lease().await.unwrap();
        let error = lease.dispatch_plan(query).await.unwrap_err();
        let _ = lease.complete_error(error);
        assert_eq!(calls.queries.load(Ordering::SeqCst), 1);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::RollbackOnly
        );
        assert_eq!(
            context.rollback_only_cause().await.unwrap().code().as_str(),
            "query_remote_answer_kind"
        );
        assert!(context.commit().await.is_err());
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 0);
        context.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn staged_reference_graph_is_refused_before_borrowed_provider_io() {
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_plan::PlanBuilder;
        use type_bridge_contract::query_plan::{InputColumnId, InputRow};
        use type_bridge_contract::query_remote::StagedResultRef;
        use type_bridge_contract::value::ValueTypeTag;
        let (context, calls) = active_context();
        let schema = crate::query_plan_exec::race::schema();
        let doctor = TypeId::new(TypeKind::Entity, "doctor").unwrap();
        let mut builder = PlanBuilder::new();
        let iid = builder.input("target_iid", ValueTypeTag::String, false);
        let root = builder.exact(doctor.clone());
        builder.by_iid_input(root, iid).returning(vec![root]);
        let entry = builder
            .build_staged(
                &schema,
                crate::query_plan_exec::race::touch()
                    .managed_semantics()
                    .clone(),
                vec![InputRow::new(vec![None])],
                vec![StagedResultRef {
                    input: InputColumnId::new(0),
                    source_plan: 0,
                    source_column: 0,
                    expected_types: vec![doctor],
                }],
            )
            .unwrap();
        let policy = QueryExecutionResourceLimits::default();
        let error = context
            .execute_staged_plans(
                std::slice::from_ref(&entry),
                &schema,
                &policy,
                &crate::AnswerCancellation::default(),
                crate::QueryExecutionDeadline::for_limits(policy),
            )
            .await
            .unwrap_err();
        let OrmError::Match(error) = error else {
            panic!("typed graph refusal")
        };
        assert_eq!(error.code().as_str(), "query_stage_result_ref_order");
        assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
        assert!(context.rollback_only_cause().await.is_none());

        let first = SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write);
        context.latch_rollback_only(&first).await;
        let refused = context
            .execute_staged_plans(
                &[entry],
                &schema,
                &policy,
                &crate::AnswerCancellation::default(),
                crate::QueryExecutionDeadline::for_limits(policy),
            )
            .await
            .unwrap_err();
        assert_cause(refused, &first);
        assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn mutation_lease_refuses_unsafe_provider_plans_before_io() {
        let (mut context, calls) = active_context();
        // Below the provider capability floor, which predates admission.
        context.server_version = Some(Version::new(3, 12, 3));
        let plan = crate::query_plan_exec::race::scoped_given_iid("0x10", true, false);
        let mut lease = context.acquire_mutation_lease().await.unwrap();
        let error = lease.prepare_plan(&plan).unwrap_err();
        let OrmError::Match(error) = error else {
            panic!("typed provider refusal");
        };
        assert_eq!(
            error.code().as_str(),
            "query_plan_negated_given_iid_unsupported"
        );
        // Already lowered queries must not bypass the same check at execution.
        let query = crate::query_plan_exec::staged_query(&plan, true).unwrap();
        let policy = QueryExecutionResourceLimits::default();
        let plans = [plan];
        let error = lease
            .execute_read_program(
                crate::execution_program::ExecutionProgram::Bound(&plans),
                &policy,
                &crate::AnswerCancellation::default(),
                crate::QueryExecutionDeadline::for_limits(policy),
                Some(crate::query_plan_exec::PreparedPlanStack::Bound {
                    plans: plans.iter(),
                    queries: vec![query].into_iter(),
                }),
            )
            .await
            .unwrap_err();
        let OrmError::Match(error) = error else {
            panic!("typed provider refusal");
        };
        assert_eq!(
            error.code().as_str(),
            "query_plan_negated_given_iid_unsupported"
        );
        assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
        lease.complete_success();
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
    }

    #[tokio::test]
    async fn cancellation_before_dispatch_only_poisons_a_lease_with_a_prior_write() {
        for already_wrote in [false, true] {
            for streaming in [false, true] {
                let (context, calls) = active_context();
                let mut lease = context.acquire_mutation_lease().await.unwrap();
                let write = || super::super::staged::StagedQuery::new("insert $x isa thing;", true);
                if already_wrote {
                    lease.dispatch_plan(write()).await.unwrap();
                }
                let limits = AnswerLimits::default();
                limits.answer.cancellation.cancel();
                let error = if streaming {
                    let mut consumer = |_item| Ok(super::super::backend::AnswerControl::Continue);
                    lease
                        .dispatch_plan_bounded(write(), limits, &mut consumer)
                        .await
                        .unwrap_err()
                } else {
                    lease
                        .dispatch_plan_counted(write(), limits, None)
                        .await
                        .unwrap_err()
                };
                let cause = crate::lower_execution_error(
                    lease.complete_error(error),
                    SdkProviderOperation::Write,
                );
                assert_eq!(cause.code(), ErrorCode::PROVIDER_CANCELLED);
                assert_eq!(
                    calls.queries.load(Ordering::SeqCst),
                    usize::from(already_wrote)
                );
                if already_wrote {
                    assert_eq!(context.commit_sdk().await.unwrap_err(), cause);
                    context.rollback().await.unwrap();
                } else {
                    assert!(
                        context.rollback_only_cause().await.is_none(),
                        "streaming={streaming}"
                    );
                    context.commit_sdk().await.unwrap();
                }
            }
        }
    }

    #[tokio::test]
    async fn mutation_lease_predispatch_drop_and_completed_success_leave_active() {
        let (context, _) = active_context();
        drop(context.acquire_mutation_lease().await.unwrap());
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );

        context
            .acquire_mutation_lease()
            .await
            .unwrap()
            .complete_success();
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
        assert!(context.rollback_only_cause().await.is_none());
    }

    #[tokio::test]
    async fn mutation_lease_possible_effect_drop_latches_first_exact_redacted_cause() {
        let (context, _) = active_context();
        let exact = SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Write);
        {
            let mut lease = context.acquire_mutation_lease().await.unwrap();
            lease.phase = MutationLeasePhase::PossibleEffect;
            lease.record_failure(&exact);
            lease.record_failure(&SdkExecutionDiagnostic::internal_failure());
        }
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::RollbackOnly
        );
        assert_eq!(context.rollback_only_cause().await, Some(exact));
    }

    #[tokio::test]
    async fn cancelled_or_panicking_armed_lease_synchronously_poison_clones() {
        let (context, _) = active_context();
        let entered = Arc::new(Notify::new());
        let task = tokio::spawn({
            let context = context.clone();
            let entered = Arc::clone(&entered);
            async move {
                let mut lease = context.acquire_mutation_lease().await.unwrap();
                lease.phase = MutationLeasePhase::PossibleEffect;
                entered.notify_one();
                pending::<()>().await;
            }
        });
        entered.notified().await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::RollbackOnly
        );
        assert_eq!(
            context.rollback_only_cause().await.unwrap().code().as_str(),
            "internal_failure"
        );

        let (context, _) = active_context();
        let task = tokio::spawn({
            let context = context.clone();
            async move {
                let mut lease = context.acquire_mutation_lease().await.unwrap();
                lease.phase = MutationLeasePhase::PossibleEffect;
                panic!("test panic while mutation effect is possible");
            }
        });
        assert!(task.await.unwrap_err().is_panic());
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::RollbackOnly
        );
    }

    #[tokio::test]
    async fn clone_commit_waits_for_the_same_mutation_mutex() {
        let (context, calls) = active_context();
        let lease = context.acquire_mutation_lease().await.unwrap();
        let commit = tokio::spawn({
            let context = context.clone();
            async move { context.commit_sdk().await }
        });
        tokio::task::yield_now().await;
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 0);
        drop(lease);
        commit.await.unwrap().unwrap();
        assert_eq!(calls.classified_commits.load(Ordering::SeqCst), 1);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Committed
        );
    }

    #[tokio::test]
    async fn finished_mutation_leases_never_trace_refused_statements() {
        use tracing::instrument::WithSubscriber;
        for given in [false, true] {
            for writes in [false, true] {
                let (context, calls) = active_context();
                let mut lease = context.acquire_mutation_lease().await.unwrap();
                lease.phase = MutationLeasePhase::Finished;
                let mut query =
                    super::super::staged::StagedQuery::new("match $x isa thing;", writes);
                query.rows = given.then(|| GivenRowsSpec {
                    variables: vec![],
                    rows: vec![],
                });
                let (events, dispatch) = crate::debug::capture_statements();
                let mut consumer = |_item| Ok(super::super::backend::AnswerControl::Continue);
                let error = lease
                    .dispatch_plan_bounded(query, AnswerLimits::default(), &mut consumer)
                    .with_subscriber(dispatch)
                    .await
                    .unwrap_err();
                assert!(error.to_string().contains("Completed mutation lease"));
                assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
                assert!(events.lock().unwrap().is_empty());
            }
        }
    }

    #[tokio::test]
    async fn unknown_and_shifted_manager_origins_hide_literals_at_dispatch() {
        use tracing::instrument::WithSubscriber;
        use type_bridge_contract::id::{TypeId, TypeKind};
        use type_bridge_contract::query_plan::{Pattern, PlanBuilder, PlanSpec, QueryPlan, Stage};
        let schema = crate::query_plan_exec::race::schema();
        let mut builder = PlanBuilder::new();
        let root = builder.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
        builder.by_iid(root, "0xaabb").fetch(root, vec![]);
        let authored = builder
            .build(
                &schema,
                crate::query_plan_exec::race::purchase_template()
                    .managed_semantics()
                    .clone(),
            )
            .unwrap();
        let spec = || PlanSpec {
            bindings: authored.bindings().to_vec(),
            inputs: vec![],
            given_rows: None,
            operation: authored.operation(),
            pipeline: authored.pipeline().to_vec(),
            output: authored.output().clone(),
            managed_semantics: authored.managed_semantics().clone(),
            functions: vec![],
        };
        let bare = QueryPlan::new_with_limits(spec(), &schema, authored.limits()).unwrap();
        let mut marked = bare.clone();
        marked.mark_root_iid_parameter(0, 1).unwrap();
        marked.seal_manager_parameters();
        assert!(marked.known_inspection());
        let mut shifted = spec();
        let Stage::Match { patterns } = &mut shifted.pipeline[0] else {
            panic!("match")
        };
        // A same-domain literal at the old position must also invalidate the mark.
        patterns.insert(
            1,
            Pattern::Iid {
                binding: root,
                iid: "0xccdd".into(),
            },
        );
        let derived = marked
            .derive_with_parameters(shifted, &schema, None)
            .unwrap();
        for plan in [bare, derived] {
            assert!(!plan.known_inspection());
            let query = crate::query_plan_exec::staged_query(&plan, true).unwrap();
            assert!(query.typeql.contains("0xaabb"));
            let explanation = crate::plan_explain::explain(&plan).unwrap();
            let json = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();
            let (context, _) = active_context();
            let (events, dispatch) = crate::debug::capture_statements();
            let mut consumer = |_item| Ok(super::super::backend::AnswerControl::Continue);
            context
                .dispatch_read_plan_bounded(&query, AnswerLimits::default(), &mut consumer)
                .with_subscriber(dispatch)
                .await
                .unwrap();
            let events = events.lock().unwrap();
            assert_eq!(*events, explanation.statements);
            assert_eq!(events.len(), 1);
            assert!(events[0].contains("{iid_0}"));
            for marker in ["0xaabb", "0xccdd"] {
                assert!(!events[0].contains(marker) && !json.contains(marker));
            }
        }
    }

    #[tokio::test]
    async fn streaming_plan_trace_uses_redacted_regex_once_per_dispatch() {
        use tracing::instrument::WithSubscriber;
        use type_bridge_contract::migration_assertion::ValueComparator;
        for mutation in [false, true] {
            for given in [false, true] {
                let plan = crate::query_plan_exec::race::string_read(
                    ValueComparator::Like,
                    &["REGEX_SECRET"],
                );
                let mut query = crate::query_plan_exec::staged_query(&plan, true).unwrap();
                if !given {
                    // Exercise the no-given dispatch with an already-inlined input.
                    query.typeql = "match $d isa doctor, has name $n; $n like \"REGEX_SECRET\"; fetch { \"name\": $n };".into();
                    query.redacted_typeql =
                        Some(query.typeql.replace("REGEX_SECRET", "<input:needle>"));
                    query.rows = None;
                }
                let expected = query.redacted_typeql.clone().unwrap();
                query.writes = mutation;
                let (context, calls) = active_context();
                let (events, dispatch) = crate::debug::capture_statements();
                async {
                    let mut consumer = |_item| Ok(super::super::backend::AnswerControl::Continue);
                    if mutation {
                        let mut lease = context.acquire_mutation_lease().await.unwrap();
                        lease
                            .dispatch_plan_bounded(query, AnswerLimits::default(), &mut consumer)
                            .await
                            .unwrap();
                    } else {
                        context
                            .dispatch_read_plan_bounded(
                                &query,
                                AnswerLimits::default(),
                                &mut consumer,
                            )
                            .await
                            .unwrap();
                    }
                }
                .with_subscriber(dispatch)
                .await;
                let events = events.lock().unwrap();
                assert_eq!(*events, [expected]);
                assert_eq!(events.len(), calls.queries.load(Ordering::SeqCst));
                assert!(!events[0].contains("REGEX_SECRET"));
            }
        }
    }

    #[tokio::test]
    async fn bounded_native_reads_refuse_writes_without_poisoning_the_context() {
        let (context, calls) = active_context();
        let mut consumer = |_item: super::super::backend::AnswerItem| {
            Ok(super::super::backend::AnswerControl::Continue)
        };
        let error = context
            .dispatch_read_plan_bounded(
                &super::super::staged::StagedQuery::new("insert $x isa thing;", true),
                AnswerLimits::default(),
                &mut consumer,
            )
            .await
            .unwrap_err();
        assert!(matches!(error, OrmError::Transaction(_)));
        assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
        let stats = context
            .dispatch_read_plan_bounded(
                &super::super::staged::StagedQuery::new(
                    "match $x isa thing; fetch { iid: iid($x) };",
                    false,
                )
                .canonical(),
                AnswerLimits::default(),
                &mut consumer,
            )
            .await
            .unwrap();
        assert_eq!(stats, BoundedAnswerStats::default());
        assert_eq!(calls.queries.load(Ordering::SeqCst), 1);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
    }

    #[tokio::test]
    async fn bounded_plan_read_preserves_active_state_and_checks_control_before_query() {
        let (context, calls) = active_context();
        let mut consumer = |_item: super::super::backend::AnswerItem| {
            Ok(super::super::backend::AnswerControl::Continue)
        };
        let cancellation = super::super::backend::AnswerCancellation::default();
        cancellation.cancel();
        let error = context
            .dispatch_read_plan_bounded(
                &super::super::staged::StagedQuery::new(
                    "match $x isa thing; fetch { iid: iid($x) };",
                    false,
                )
                .canonical(),
                AnswerLimits {
                    answer: BoundedAnswerLimits {
                        cancellation,
                        ..BoundedAnswerLimits::default()
                    },
                    max_collection_members: 1,
                    ..Default::default()
                },
                &mut consumer,
            )
            .await
            .unwrap_err();

        assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
        assert!(matches!(error, OrmError::Match(_)));

        let stats = context
            .dispatch_read_plan_bounded(
                &super::super::staged::StagedQuery::new(
                    "match $x isa thing; fetch { iid: iid($x) };",
                    false,
                )
                .canonical(),
                AnswerLimits::default(),
                &mut consumer,
            )
            .await
            .unwrap();
        assert_eq!(stats, BoundedAnswerStats::default());
        assert_eq!(calls.queries.load(Ordering::SeqCst), 1);
        assert_eq!(
            context.lifecycle_state().await,
            TransactionContextState::Active
        );
    }

    #[tokio::test]
    async fn a_buyer_set_from_every_scoring_account_warns_once_or_is_refused_before_it_runs() {
        use crate::query_plan_exec::race;
        use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
        use type_bridge_contract::migration_assertion::ValueComparator;
        use type_bridge_contract::query_plan::QueryOperand;
        use type_bridge_contract::query_plan::lint::{LintLevel, LintLevels};
        // Every account whose balance is the item's price becomes the
        // purchase's buyer in turn, as bytes a client sends: TypeDB keeps
        // the last row's account.
        let mut builder = type_bridge_contract::query_plan::PlanBuilder::new();
        let purchase = builder.exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
        let item = builder.exact(TypeId::new(TypeKind::Entity, "item").unwrap());
        builder.links(purchase, RoleId::new("purchase", "item").unwrap(), item);
        let account = builder.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
        let price = builder.field(item, AttributeId::new("price").unwrap());
        let balance = builder.field(account, AttributeId::new("balance").unwrap());
        builder.compare(
            QueryOperand::Binding { binding: balance },
            ValueComparator::Equal,
            QueryOperand::Binding { binding: price },
        );
        builder.update_player(purchase, RoleId::new("purchase", "buyer").unwrap(), account);
        let bytes = builder
            .build(&race::schema(), race::touch().managed_semantics().clone())
            .unwrap()
            .canonical_bytes()
            .unwrap();
        let plan =
            type_bridge_contract::query_plan::decode_query_plan(&bytes, &race::schema()).unwrap();
        for (level, warned) in [(LintLevel::Warn, 1), (LintLevel::Deny, 0)] {
            let (context, calls) = active_context();
            let context = context.with_lints(Some(Arc::new(LintLevels::new(level))));
            let policy = QueryExecutionResourceLimits::default();
            let (events, dispatch) = crate::debug::capture_events();
            let ran = {
                let _events = tracing::dispatcher::set_default(&dispatch);
                context
                    .execute_plans(
                        std::slice::from_ref(&plan),
                        &policy,
                        &crate::AnswerCancellation::default(),
                        crate::QueryExecutionDeadline::for_limits(policy),
                    )
                    .await
            };
            let codes: Vec<String> = events
                .lock()
                .unwrap()
                .iter()
                .filter(|event| event.name == "type_bridge.plan.lint" && event.level == "WARN")
                .map(|event| event.fields["code"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(
                codes,
                vec!["lint_set_values".to_owned(); warned],
                "{level:?}"
            );
            if level == LintLevel::Deny {
                let refused = ran.unwrap_err();
                assert!(refused.to_string().contains("lint_set_values"), "{refused}");
                assert_eq!(calls.queries.load(Ordering::SeqCst), 0);
            }
        }
    }
}
