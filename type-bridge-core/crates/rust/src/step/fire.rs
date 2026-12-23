//! Firing and staging plans: `read`, `write`, and typed transactions.

use std::marker::PhantomData;
use std::sync::Arc;

use type_bridge_contract::limits::QueryLimits;
use type_bridge_orm::step_program::{StagedStep, StepError, StepOutcome, StepProgram};
use type_bridge_orm::{
    AnswerCancellation, InstalledRuntimeProjection, MatchExecutionLimits, ProjectedQueryOrigin,
    QueryExecutionDeadline, QueryExecutionResourceLimits, QueryTimeout,
};

use super::decode::{Companions, Decoding, layout, result_shape};
use super::{AllowedIn, Decode, IntoPlan, OfSchema, Read, Write};
use crate::schema::PlanSchema;
use crate::staged::{TransactionKind, TransactionOptions};
use crate::{Connection, Database, Error, ProxyDatabase, Result};
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::match_request::ColumnModels;
use type_bridge_orm::{ValidatedMatchRequest, ValidatedMatchResult};

/// Build `plan` under its package.
pub(super) fn program<P: IntoPlan + ?Sized>(plan: &P) -> Result<StepProgram> {
    program_within(plan, None)
}

/// [`program`] within the query limits a connection was given.
fn program_within<P: IntoPlan + ?Sized>(
    plan: &P,
    limits: Option<QueryLimits>,
) -> Result<StepProgram> {
    let (step, fault) = plan.__statement();
    fault.check()?;
    crate::__steps::program_within::<P::Schema>(&step, limits)
}

fn checked_program<P: IntoPlan>(plan: &P, limits: Option<QueryLimits>) -> Result<StepProgram> {
    let program = program_within(plan, limits)?;
    if !P::Out::__accepts(program.result()) {
        return Err(result_shape());
    }
    Ok(program)
}

fn step_error(error: StepError) -> Error {
    match error {
        StepError::Pending(error) => Error::from_pending(error),
        StepError::Commit(error) => Error::from_commit(*error),
        StepError::Answer(diagnostic) => Error::from_contract_diagnostic(diagnostic),
    }
}

fn options(kind: TransactionKind, cancellation: AnswerCancellation) -> TransactionOptions {
    let mut options = TransactionOptions::default().with_kind(kind);
    options.answer_limits.answer.cancellation = cancellation;
    options
}

/// A transaction of kind `K` ([`Read`] or [`Write`]) over plans of package
/// `S`: [`Self::stage`] queues plans, [`Self::commit`] runs them in order as
/// one provider transaction, and each [`Staged`] result resolves after it.
/// A read transaction refuses write plans at compile time.
pub struct Transaction<S: crate::schema::Schema, K> {
    inner: crate::staged::Transaction<S>,
    /// The handle's limits, which bound each staged plan's answer.
    limits: QueryExecutionResourceLimits,
    /// The handle's cancellation, which interrupts the commit.
    cancellation: AnswerCancellation,
    marker: PhantomData<fn() -> K>,
}

impl<S: crate::schema::Schema, K> std::fmt::Debug for Transaction<S, K> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl<S: PlanSchema, K> Transaction<S, K> {
    fn new(
        inner: crate::staged::Transaction<S>,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Self {
        Self {
            inner,
            limits,
            cancellation,
            marker: PhantomData,
        }
    }

    /// Queue `plan`; nothing is sent until [`Self::commit`].
    ///
    /// # Errors
    ///
    /// Returns an invalid literal or token the plan was built from, its
    /// validation failures, `plan_result_shape` when its result does not fit
    /// its type, or the transaction's refusal (`transaction_closed`).
    pub fn stage<P: IntoPlan>(&mut self, plan: P) -> Result<Staged<P::Out>>
    where
        P::Kind: AllowedIn<K>,
        P::Schema: OfSchema<S>,
    {
        let limits = self.inner.inner_mut().given_query_limits();
        let (staged, answer) = self.stage_program(checked_program(&plan, limits)?)?;
        Ok(Staged {
            staged,
            answer,
            marker: PhantomData,
        })
    }

    // One copy per schema, independent of the plan's Rust result type.
    fn stage_program(&mut self, program: StepProgram) -> Result<(StagedStep, StepAnswer)> {
        let answer = StepAnswer::new::<S>(program, self.inner.origin().clone(), self.limits)?;
        let staged = answer
            .program
            .stage(self.inner.inner_mut(), self.limits)
            .map_err(Error::from_pending)?;
        Ok((staged, answer))
    }

    /// Run every staged plan in order as one provider transaction and
    /// resolve their results. The transaction stays open for more
    /// statements, a read one included, as TypeDB's does, until closed.
    ///
    /// # Errors
    ///
    /// Returns the failing plan's typed failure; nothing was stored unless
    /// the failure says the outcome is unknown.
    pub async fn commit(&mut self) -> Result<()> {
        let limits = MatchExecutionLimits::from_policy(self.limits, self.cancellation.clone());
        self.inner
            .inner_mut()
            .commit_with_policy(
                QueryExecutionDeadline::from_timeout(QueryTimeout::NONE),
                &limits,
            )
            .await
            .map_err(Error::from_commit)
    }

    /// Discard the staged plans and keep the transaction usable.
    ///
    /// # Errors
    ///
    /// Returns `transaction_closed` after [`Self::close`].
    pub fn rollback(&mut self) -> Result<()> {
        self.inner.rollback()
    }

    /// Discard the staged plans and end the transaction.
    ///
    /// # Errors
    ///
    /// Returns `transaction_closed` when already closed.
    pub fn close(&mut self) -> Result<()> {
        self.inner.close()
    }
}

/// A staged plan's result, available after its transaction commits.
pub struct Staged<T> {
    staged: StagedStep,
    answer: StepAnswer,
    marker: PhantomData<fn() -> T>,
}

/// The program and schema evidence used to decode its answer on either route.
struct StepAnswer {
    program: StepProgram,
    origin: ProjectedQueryOrigin,
    installed: Arc<InstalledRuntimeProjection>,
    registry: Arc<DescriptorRegistry>,
    limits: QueryExecutionResourceLimits,
}

impl<T> std::fmt::Debug for Staged<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Staged").finish_non_exhaustive()
    }
}

impl<T: Decode> Staged<T> {
    /// The committed result.
    ///
    /// # Errors
    ///
    /// Returns the transaction's failure, an error before it committed,
    /// `query_model_exactly_one` when a one-row result has none or several,
    /// or a model that fails hydration.
    pub fn result(&self) -> Result<T> {
        let outcome = self.staged.outcome().map_err(step_error)?;
        self.answer.decode(&outcome, None)
    }
}

impl StepAnswer {
    fn new<S: PlanSchema>(
        program: StepProgram,
        origin: ProjectedQueryOrigin,
        limits: QueryExecutionResourceLimits,
    ) -> Result<Self> {
        let installed = S::package().verify_and_install()?;
        let registry = crate::session::build_match_registry(&installed)?;
        Ok(Self {
            program,
            origin,
            installed,
            registry,
            limits,
        })
    }

    fn decode<T: Decode>(
        &self,
        outcome: &StepOutcome,
        budget: Option<(AnswerCancellation, QueryExecutionDeadline)>,
    ) -> Result<T> {
        T::__decode(outcome, &self.decoding(outcome, budget)?)
    }

    fn decoding(
        &self,
        outcome: &StepOutcome,
        budget: Option<(AnswerCancellation, QueryExecutionDeadline)>,
    ) -> Result<Decoding<'_>> {
        let materialize = |request: &ValidatedMatchRequest, result: &ValidatedMatchResult| {
            let (signal, deadline) = budget.clone().unzip();
            self.origin
                .clone()
                .materialize_borrowed_with_budget(
                    &self.installed,
                    &self.registry,
                    request,
                    result,
                    self.limits.projected(),
                    &signal.unwrap_or_default(),
                    deadline,
                )
                .map(|(value, _)| value)
                .map_err(Error::from_sdk)
        };
        // Collected and optional columns are proved apart from the row.
        let columns = |columns: &[ColumnModels]| {
            columns
                .iter()
                .map(|column| materialize(column.request(), column.result()))
                .collect::<Result<Vec<_>>>()
        };
        let models = match outcome {
            StepOutcome::Models(proof) => Some(Companions {
                own: materialize(proof.request(), proof.result())?,
                collected: columns(proof.collections())?,
                optional: columns(proof.optionals())?,
            }),
            _ => None,
        };
        Ok(Decoding {
            value_plan: self.program.plans().first(),
            installed: &self.installed,
            layout: layout(self.program.result()),
            models,
        })
    }
}

#[cfg(feature = "typedb")]
pub(crate) async fn execute_borrowed<P: IntoPlan>(
    tx: &type_bridge_orm::TransactionContext,
    plan: P,
) -> Result<P::Out> {
    // Count plan construction against the deadline and preserve its diagnostics.
    let budget = tx.step_execution_budget();
    let origin = ProjectedQueryOrigin::for_transaction(tx).map_err(Error::from_sdk)?;
    let program = checked_program(&plan, tx.given_query_limits())?;
    let (limits, signal, deadline) = budget.map_err(Error::from_orm)?;
    let answer = StepAnswer::new::<P::Schema>(program, origin, limits)?;
    let outcome = answer
        .program
        .execute(tx, limits, &signal, deadline)
        .await
        .map_err(|error| {
            use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
            let operation = if answer.program.writes() {
                SdkProviderOperation::Write
            } else {
                SdkProviderOperation::Read
            };
            Error::from_orm_at(error, operation)
        })?;
    answer.decode(&outcome, Some((signal, deadline)))
}

impl<S: PlanSchema> Database<S> {
    /// Fire a read plan in its own read transaction.
    ///
    /// # Errors
    ///
    /// As [`Transaction::stage`], [`Transaction::commit`] and
    /// [`Staged::result`].
    pub async fn read<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Kind: AllowedIn<Read>,
        P::Schema: OfSchema<S>,
    {
        let mut transaction = self.read_transaction().await?;
        let staged = transaction.stage(plan)?;
        transaction.commit().await?;
        staged.result()
    }

    /// Fire a plan in its own write transaction and commit it.
    ///
    /// # Errors
    ///
    /// As [`Transaction::stage`], [`Transaction::commit`] and
    /// [`Staged::result`].
    pub async fn write<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Schema: OfSchema<S>,
    {
        let mut transaction = self.write_transaction().await?;
        let staged = transaction.stage(plan)?;
        transaction.commit().await?;
        staged.result()
    }

    /// Begin a read transaction; nothing opens until it commits.
    ///
    /// # Errors
    ///
    /// None on a direct database; the signature matches the proxy's.
    pub async fn read_transaction(&self) -> Result<Transaction<S, Read>> {
        let cancellation = self.cancellation();
        Ok(Transaction::new(
            self.transaction(options(TransactionKind::Read, cancellation.clone())),
            self.operation_limits(QueryExecutionResourceLimits::default()),
            cancellation,
        ))
    }

    /// Begin a write transaction; nothing opens until it commits.
    ///
    /// # Errors
    ///
    /// None on a direct database; the signature matches the proxy's.
    pub async fn write_transaction(&self) -> Result<Transaction<S, Write>> {
        let cancellation = self.cancellation();
        Ok(Transaction::new(
            self.transaction(options(TransactionKind::Write, cancellation.clone())),
            self.operation_limits(QueryExecutionResourceLimits::default()),
            cancellation,
        ))
    }
}

impl<S: PlanSchema> ProxyDatabase<S> {
    /// Fire a read plan in its own read transaction over the proxy.
    ///
    /// # Errors
    ///
    /// As [`Database::read`], and the proxy's transport failures.
    pub async fn read<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Kind: AllowedIn<Read>,
        P::Schema: OfSchema<S>,
    {
        let mut transaction = self.read_transaction().await?;
        let staged = transaction.stage(plan)?;
        transaction.commit().await?;
        staged.result()
    }

    /// Fire a plan in its own write transaction over the proxy.
    ///
    /// # Errors
    ///
    /// As [`Database::write`], and the proxy's transport failures.
    pub async fn write<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Schema: OfSchema<S>,
    {
        let mut transaction = self.write_transaction().await?;
        let staged = transaction.stage(plan)?;
        transaction.commit().await?;
        staged.result()
    }

    /// Begin a read transaction over the proxy.
    ///
    /// # Errors
    ///
    /// Returns an error before `with_schema`, or when the staged
    /// advertisement cannot be fetched or decoded.
    pub async fn read_transaction(&self) -> Result<Transaction<S, Read>> {
        let (limits, cancellation) = (self.answer_limits(), self.cancellation());
        self.transaction(options(TransactionKind::Read, cancellation.clone()))
            .await
            .map(|inner| Transaction::new(inner, limits, cancellation))
    }

    /// Begin a write transaction over the proxy.
    ///
    /// # Errors
    ///
    /// As [`Self::read_transaction`].
    pub async fn write_transaction(&self) -> Result<Transaction<S, Write>> {
        let (limits, cancellation) = (self.answer_limits(), self.cancellation());
        self.transaction(options(TransactionKind::Write, cancellation.clone()))
            .await
            .map(|inner| Transaction::new(inner, limits, cancellation))
    }
}

impl<S: PlanSchema> Connection<S> {
    /// Fire a read plan on the configured route.
    ///
    /// # Errors
    ///
    /// As [`Database::read`] or [`ProxyDatabase::read`].
    pub async fn read<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Kind: AllowedIn<Read>,
        P::Schema: OfSchema<S>,
    {
        match self {
            Self::Direct(database) => database.read(plan).await,
            Self::Proxy(proxy) => proxy.read(plan).await,
        }
    }

    /// Fire a plan on the configured route and commit it.
    ///
    /// # Errors
    ///
    /// As [`Database::write`] or [`ProxyDatabase::write`].
    pub async fn write<P: IntoPlan>(&self, plan: P) -> Result<P::Out>
    where
        P::Schema: OfSchema<S>,
    {
        match self {
            Self::Direct(database) => database.write(plan).await,
            Self::Proxy(proxy) => proxy.write(plan).await,
        }
    }

    /// Begin a read transaction on the configured route.
    ///
    /// # Errors
    ///
    /// As [`ProxyDatabase::read_transaction`].
    pub async fn read_transaction(&self) -> Result<Transaction<S, Read>> {
        match self {
            Self::Direct(database) => database.read_transaction().await,
            Self::Proxy(proxy) => proxy.read_transaction().await,
        }
    }

    /// Begin a write transaction on the configured route.
    ///
    /// # Errors
    ///
    /// As [`ProxyDatabase::write_transaction`].
    pub async fn write_transaction(&self) -> Result<Transaction<S, Write>> {
        match self {
            Self::Direct(database) => database.write_transaction().await,
            Self::Proxy(proxy) => proxy.write_transaction().await,
        }
    }
}
