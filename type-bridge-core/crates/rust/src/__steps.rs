//! The native layer of statements written as steps: the core step values,
//! built under a generated package, explained, staged and run on a
//! database or over a proxy. Not a public surface; the typed step API is
//! built on it.

pub use type_bridge_contract::query_steps::{
    Column, Condition, DEFAULT_ROWS, ResultColumn, Row, Step, StepResult, Thing, Value, cross,
    insert, insert_many, plan, put, put_exact, put_exact_many, put_many, select,
};
pub use type_bridge_orm::step_program::{StagedStep, StepError, StepOutcome, StepProgram};

pub use crate::staged::TransactionOptions;

use type_bridge_contract::limits::QueryLimits;

use crate::error::{Error, Result};
use crate::schema::{PlanSchema, Schema};
use crate::staged::{PendingError, Transaction};

/// The thing with this key, including subtypes of the named type.
#[must_use]
pub fn get(
    model: type_bridge_contract::id::TypeId,
    key: type_bridge_contract::id::AttributeId,
    value: Value,
) -> Thing {
    Thing::get(model, key, value)
}

/// The thing with this key and exactly the named type.
#[must_use]
pub fn get_exact(
    model: type_bridge_contract::id::TypeId,
    key: type_bridge_contract::id::AttributeId,
    value: Value,
) -> Thing {
    Thing::get_exact(model, key, value)
}

/// Build `step` under `S`'s generated package: its plans, and the
/// statements that fetch its models.
///
/// # Errors
///
/// Returns package verification failures, a statement the step list
/// cannot record, or plan validation failures.
pub fn program<S: PlanSchema>(step: &Step) -> Result<StepProgram> {
    program_within::<S>(step, None)
}

/// [`program`] within the query limits a connection was given.
pub(crate) fn program_within<S: PlanSchema>(
    step: &Step,
    limits: Option<QueryLimits>,
) -> Result<StepProgram> {
    let recorded = step
        .record_with_limits(limits.unwrap_or_default())
        .map_err(Error::from_contract_diagnostic)?;
    let installed = S::package().verify_and_install()?;
    // A literal of another value type than its field (a vector of another
    // length) is refused at the field, as a host value is.
    installed
        .validate_written_literals(step)
        .map_err(Error::from_sdk)?;
    let registry = crate::session::build_match_registry(&installed)?;
    StepProgram::new(registry, recorded).map_err(Error::from_contract_diagnostic)
}

/// Queue `program` in `transaction`, on a database or over a proxy; its
/// outcome resolves after commit.
///
/// # Errors
///
/// Returns the transaction's staging refusal.
pub fn stage<S: Schema>(
    program: &StepProgram,
    transaction: &mut Transaction<S>,
) -> std::result::Result<StagedStep, PendingError> {
    program.stage(transaction.inner_mut(), Default::default())
}

/// Run a statement that writes in its own transaction.
///
/// # Errors
///
/// Returns staging, commit and answer failures.
pub async fn write<S: Schema>(
    database: &crate::Database<S>,
    program: &StepProgram,
) -> std::result::Result<StepOutcome, StepError> {
    database
        .inner_orm()
        .write_step(program, Default::default())
        .await
}

/// Run a read statement in its own read transaction.
///
/// # Errors
///
/// Refuses a statement that writes; returns staging, commit and answer
/// failures.
pub async fn read<S: Schema>(
    database: &crate::Database<S>,
    program: &StepProgram,
) -> std::result::Result<StepOutcome, StepError> {
    database
        .inner_orm()
        .read_step(program, Default::default())
        .await
}
