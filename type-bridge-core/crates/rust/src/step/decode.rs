//! From a committed step outcome to the plan's Rust type.
//!
//! Decoding widens and never narrows: `Vec<T>` takes any rows, `Option<T>`
//! at most one, a bare model exactly one. Any other pairing of the static
//! type and the core's result is `plan_result_shape`.

use type_bridge_contract::query_plan::QueryPlan;
use type_bridge_contract::query_steps::{ResultColumn, StepResult};
use type_bridge_contract::value::CanonicalValue;
use type_bridge_orm::match_request::{OwnedPlanFetchResult, PlanFetchCell};
use type_bridge_orm::step_program::StepOutcome;
use type_bridge_orm::{InstalledRuntimeProjection, ProjectedQuerySlotValue, ProjectedQueryValue};

use crate::__codegen::{
    CanonicalDouble, Date, DateTime, DateTimeTz, Decimal, Duration, HydratedRow,
    HydrationCapability, MaterializeModel,
};
use crate::error::{Error, ModelValidationPhase};
use crate::{ErrorCode, Result};

mod sealed {
    pub trait Decoded {}
    pub trait Celled {}
}

pub(super) fn result_shape() -> Error {
    Error::coded(
        ErrorCode::PLAN_RESULT_SHAPE,
        vec![],
        "the committed answer does not match the plan's result type",
        None,
    )
}

/// Where an authored column's cells are: a column of the proof, or the
/// proof of a collected column (collected columns are not the proof's).
#[derive(Clone, Copy)]
pub(super) enum Slot {
    Own(usize),
    Collected(usize),
}

/// The authored columns of a result, in order.
pub(super) fn layout(result: &StepResult) -> Vec<Slot> {
    let (StepResult::Rows(columns) | StepResult::Optional(columns) | StepResult::One(columns)) =
        result
    else {
        return Vec::new();
    };
    let (mut own, mut collected) = (0, 0);
    columns
        .iter()
        .map(|column| {
            let (counter, slot): (&mut usize, fn(usize) -> Slot) =
                if matches!(column, ResultColumn::Collect { .. }) {
                    (&mut collected, Slot::Collected)
                } else {
                    (&mut own, Slot::Own)
                };
            *counter += 1;
            slot(*counter - 1)
        })
        .collect()
}

/// The materialized models of a model answer: the proof's, and each
/// collected and optional column's own, in the proof's order.
pub(super) struct Companions {
    pub(super) own: ProjectedQueryValue,
    pub(super) collected: Vec<ProjectedQueryValue>,
    pub(super) optional: Vec<ProjectedQueryValue>,
}

/// What a decode reads besides the outcome: the statement's plan for value
/// rows, and for model rows the column layout and the models.
#[doc(hidden)]
pub struct Decoding<'a> {
    pub(super) plan: &'a QueryPlan,
    pub(super) installed: &'a InstalledRuntimeProjection,
    pub(super) layout: Vec<Slot>,
    pub(super) models: Option<Companions>,
}

impl Decoding<'_> {
    /// The hydrated model `slot` of proof row `row` in `models`.
    fn hydrated(
        &self,
        models: &ProjectedQueryValue,
        row: usize,
        slot: usize,
    ) -> Result<HydratedRow> {
        let ProjectedQueryValue::Rows { rows } = models else {
            return Err(result_shape());
        };
        let slot = rows
            .get(row)
            .and_then(|row| row.slots().get(slot))
            .ok_or_else(result_shape)?;
        let ProjectedQuerySlotValue::One(thing) = slot.value() else {
            return Err(result_shape());
        };
        crate::projected_codec::projected_to_hydrated_row(thing, self.installed)
    }
}

// The only part of a model cell that depends on the model type: the cell
// readers above it are one copy for every model.
fn materialize<M: MaterializeModel>(row: &HydratedRow) -> Result<M> {
    M::materialize(row, &HydrationCapability::new()).map_err(hydration)
}

/// The cells of one result row.
#[doc(hidden)]
pub enum RowCells<'a> {
    /// A row of a model fetch.
    Models {
        /// The proof.
        proof: &'a OwnedPlanFetchResult,
        /// The row.
        row: usize,
        /// The layout and the models.
        decoding: &'a Decoding<'a>,
    },
    /// A row of values; `None` is an empty column.
    Values(&'a [Option<CanonicalValue>]),
}

impl RowCells<'_> {
    /// The binding of authored column `at`, which is the proof's own.
    fn own(&self, at: usize) -> Result<type_bridge_contract::migration_assertion::BindingId> {
        let Self::Models {
            proof, decoding, ..
        } = self
        else {
            return Err(result_shape());
        };
        let Some(Slot::Own(own)) = decoding.layout.get(at) else {
            return Err(result_shape());
        };
        proof.columns().get(*own).copied().ok_or_else(result_shape)
    }

    fn scalar(&self, at: usize) -> Result<Option<&CanonicalValue>> {
        match self {
            Self::Values(values) => values.get(at).map(Option::as_ref).ok_or_else(result_shape),
            Self::Models { proof, row, .. } => match proof.cell(*row, self.own(at)?) {
                Some(PlanFetchCell::Scalar(value)) => Ok(Some(value)),
                None => Ok(None),
                Some(PlanFetchCell::Model { .. }) => Err(result_shape()),
            },
        }
    }

    /// The model at column `at`, or `None` where its optional pattern did
    /// not match.
    fn model<M: MaterializeModel>(&self, at: usize) -> Result<Option<M>> {
        self.model_row(at)?.as_ref().map(materialize).transpose()
    }

    fn model_row(&self, at: usize) -> Result<Option<HydratedRow>> {
        let Self::Models {
            proof,
            row,
            decoding,
        } = self
        else {
            return Err(result_shape());
        };
        let binding = self.own(at)?;
        let models = decoding.models.as_ref().ok_or_else(result_shape)?;
        if let Some(column) = proof
            .optionals()
            .iter()
            .position(|column| column.binding() == binding)
        {
            return match proof.optionals()[column].members(*row) {
                [] => Ok(None),
                [model] => decoding
                    .hydrated(&models.optional[column], *model, 0)
                    .map(Some),
                _ => Err(result_shape()),
            };
        }
        match proof.cell(*row, binding) {
            Some(PlanFetchCell::Model { row, slot }) => {
                decoding.hydrated(&models.own, row, slot).map(Some)
            }
            None => Ok(None),
            Some(PlanFetchCell::Scalar(_)) => Err(result_shape()),
        }
    }

    /// The members of collected column `at`, in IID order.
    fn collected<M: MaterializeModel>(&self, at: usize) -> Result<Vec<M>> {
        self.collected_rows(at)?.iter().map(materialize).collect()
    }

    fn collected_rows(&self, at: usize) -> Result<Vec<HydratedRow>> {
        let Self::Models {
            proof,
            row,
            decoding,
        } = self
        else {
            return Err(result_shape());
        };
        let Some(Slot::Collected(column)) = decoding.layout.get(at) else {
            return Err(result_shape());
        };
        let models = decoding.models.as_ref().ok_or_else(result_shape)?;
        let (members, models) = proof
            .collections()
            .get(*column)
            .zip(models.collected.get(*column))
            .ok_or_else(result_shape)?;
        members
            .members(*row)
            .iter()
            .map(|member| decoding.hydrated(models, *member, 0))
            .collect()
    }
}

/// One cell of a row, or a tuple of cells spanning several columns.
#[doc(hidden)]
pub trait Cell: sealed::Celled + Sized {
    /// The columns the cell spans.
    const WIDTH: usize = 1;
    /// Decode the cell from `row`, starting at column `at`.
    fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self>;
}

impl<M: MaterializeModel> sealed::Celled for M {}
impl<M: MaterializeModel> Cell for M {
    fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
        row.model(at)?.ok_or_else(result_shape)
    }
}

impl<M: MaterializeModel> sealed::Celled for Option<M> {}
impl<M: MaterializeModel> Cell for Option<M> {
    fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
        row.model(at)
    }
}

impl<M: MaterializeModel> sealed::Celled for Vec<M> {}
impl<M: MaterializeModel> Cell for Vec<M> {
    fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
        row.collected(at)
    }
}

fn hydration(error: crate::__codegen::ValidationError) -> Error {
    crate::entity_codec::map_validation_error(error, ModelValidationPhase::Hydration)
}

/// A scalar from its canonical value.
fn scalar<T>(
    value: &CanonicalValue,
    convert: impl FnOnce(&CanonicalValue) -> Option<Result<T>>,
) -> Result<T> {
    convert(value).unwrap_or_else(|| Err(result_shape()))
}

macro_rules! scalar_cells {
    ($($ty:ty => |$value:ident| $convert:expr),* $(,)?) => {$(
        impl sealed::Celled for $ty {}
        impl Cell for $ty {
            fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
                let value = row.scalar(at)?.ok_or_else(result_shape)?;
                scalar(value, |$value| $convert)
            }
        }
        impl sealed::Celled for Option<$ty> {}
        impl Cell for Option<$ty> {
            fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
                row.scalar(at)?
                    .map(|value| scalar(value, |$value| $convert))
                    .transpose()
            }
        }
    )*};
}

macro_rules! text {
    ($ty:ty, $variant:ident) => {
        |value| match value {
            CanonicalValue::$variant(value) => {
                Some(<$ty>::try_new(value.to_string()).map_err(hydration))
            }
            _ => None,
        }
    };
}

scalar_cells!(
    i64 => |value| match value { CanonicalValue::Long(value) => Some(Ok(*value)), _ => None },
    u64 => |value| match value {
        CanonicalValue::Long(value) => Some(u64::try_from(*value).map_err(|_| result_shape())),
        _ => None,
    },
    bool => |value| match value { CanonicalValue::Boolean(value) => Some(Ok(*value)), _ => None },
    f64 => |value| match value { CanonicalValue::Double(value) => Some(Ok(value.get())), _ => None },
    CanonicalDouble => |value| match value {
        CanonicalValue::Double(value) => Some(CanonicalDouble::try_new(value.get()).map_err(hydration)),
        _ => None,
    },
    String => |value| match value {
        CanonicalValue::String(value) => Some(Ok(value.as_str().to_owned())),
        _ => None,
    },
);

macro_rules! text_cells {
    ($($ty:ty => $variant:ident),*) => {$(
        impl sealed::Celled for $ty {}
        impl Cell for $ty {
            fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
                let value = row.scalar(at)?.ok_or_else(result_shape)?;
                scalar(value, text!($ty, $variant))
            }
        }
        impl sealed::Celled for Option<$ty> {}
        impl Cell for Option<$ty> {
            fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
                row.scalar(at)?.map(|value| scalar(value, text!($ty, $variant))).transpose()
            }
        }
    )*};
}
text_cells!(Decimal => Decimal, Date => Date, DateTime => DateTime, DateTimeTz => DateTimeTz,
    Duration => Duration);

macro_rules! tuple_cells {
    ($($c:ident),+) => {
        impl<$($c: Cell),+> sealed::Celled for ($($c,)+) {}
        impl<$($c: Cell),+> Cell for ($($c,)+) {
            const WIDTH: usize = 0 $(+ $c::WIDTH)+;
            #[allow(unused_assignments)]
            fn __cell(row: &RowCells<'_>, at: usize) -> Result<Self> {
                let mut at = at;
                Ok(($({
                    let cell = $c::__cell(row, at)?;
                    at += $c::WIDTH;
                    cell
                },)+))
            }
        }
    };
}
tuple_cells!(A);
tuple_cells!(A, B);
tuple_cells!(A, B, C);
tuple_cells!(A, B, C, D);
tuple_cells!(A, B, C, D, E);
tuple_cells!(A, B, C, D, E, F);
tuple_cells!(A, B, C, D, E, F, G);
tuple_cells!(A, B, C, D, E, F, G, H);
tuple_cells!(A, B, C, D, E, F, G, H, I);
tuple_cells!(A, B, C, D, E, F, G, H, I, J);
tuple_cells!(A, B, C, D, E, F, G, H, I, J, K);
tuple_cells!(A, B, C, D, E, F, G, H, I, J, K, L);
tuple_cells!(A, B, C, D, E, F, G, H, I, J, K, L, N);
tuple_cells!(A, B, C, D, E, F, G, H, I, J, K, L, N, O);
tuple_cells!(A, B, C, D, E, F, G, H, I, J, K, L, N, O, P);
tuple_cells!(A, B, C, D, E, F, G, H, I, J, K, L, N, O, P, Q);

/// Every row of the outcome, each decoded as `R`.
fn rows<R: Cell>(outcome: &StepOutcome, decoding: &Decoding<'_>) -> Result<Vec<R>> {
    match outcome {
        StepOutcome::Models(proof) => (0..proof.row_count())
            .map(|row| {
                R::__cell(
                    &RowCells::Models {
                        proof,
                        row,
                        decoding,
                    },
                    0,
                )
            })
            .collect(),
        StepOutcome::Values(answer) => answer
            .optional_scalar_rows(decoding.plan)
            .map_err(Error::from_contract_diagnostic)?
            .iter()
            .map(|row| R::__cell(&RowCells::Values(row), 0))
            .collect(),
        StepOutcome::Count(_) | StepOutcome::Exists(_) => Err(result_shape()),
    }
}

/// A plan result type: what a fired plan gives.
#[doc(hidden)]
pub trait Decode: sealed::Decoded + Sized {
    /// Whether the core's result shape fits this type (widening only).
    fn __accepts(result: &StepResult) -> bool;
    /// Decode the committed outcome.
    fn __decode(outcome: &StepOutcome, decoding: &Decoding<'_>) -> Result<Self>;
}

impl sealed::Decoded for u64 {}
impl Decode for u64 {
    fn __accepts(result: &StepResult) -> bool {
        matches!(result, StepResult::Count)
    }
    fn __decode(outcome: &StepOutcome, _: &Decoding<'_>) -> Result<Self> {
        match outcome {
            StepOutcome::Count(count) => Ok(*count),
            _ => Err(result_shape()),
        }
    }
}

impl sealed::Decoded for bool {}
impl Decode for bool {
    fn __accepts(result: &StepResult) -> bool {
        matches!(result, StepResult::Exists)
    }
    fn __decode(outcome: &StepOutcome, _: &Decoding<'_>) -> Result<Self> {
        match outcome {
            StepOutcome::Exists(exists) => Ok(*exists),
            _ => Err(result_shape()),
        }
    }
}

impl<R: Cell> sealed::Decoded for Vec<R> {}
impl<R: Cell> Decode for Vec<R> {
    fn __accepts(result: &StepResult) -> bool {
        match result {
            StepResult::Rows(columns)
            | StepResult::Optional(columns)
            | StepResult::One(columns) => columns.len() == R::WIDTH,
            StepResult::Values { groups, reducers } => {
                *groups > 0 && groups + reducers.len() == R::WIDTH
            }
            StepResult::Count | StepResult::Exists => false,
        }
    }
    fn __decode(outcome: &StepOutcome, decoding: &Decoding<'_>) -> Result<Self> {
        rows(outcome, decoding)
    }
}

impl<R: Cell> sealed::Decoded for Option<R> {}
impl<R: Cell> Decode for Option<R> {
    fn __accepts(result: &StepResult) -> bool {
        match result {
            StepResult::Optional(columns) | StepResult::One(columns) => columns.len() == R::WIDTH,
            _ => false,
        }
    }
    fn __decode(outcome: &StepOutcome, decoding: &Decoding<'_>) -> Result<Self> {
        let mut rows = rows::<R>(outcome, decoding)?;
        if rows.len() > 1 {
            return Err(result_shape());
        }
        Ok(rows.pop())
    }
}

impl<M: MaterializeModel> sealed::Decoded for M {}
impl<M: MaterializeModel> Decode for M {
    fn __accepts(result: &StepResult) -> bool {
        matches!(result, StepResult::One(columns) if columns.len() == 1)
    }
    fn __decode(outcome: &StepOutcome, decoding: &Decoding<'_>) -> Result<Self> {
        let mut rows = rows::<M>(outcome, decoding)?;
        match (rows.pop(), rows.is_empty()) {
            (Some(model), true) => Ok(model),
            _ => Err(result_shape()),
        }
    }
}

macro_rules! reduced {
    ($($c:ident),+) => {
        impl<$($c: Cell),+> sealed::Decoded for ($($c,)+) {}
        /// A reduction without groups: exactly one row of values.
        impl<$($c: Cell),+> Decode for ($($c,)+) {
            fn __accepts(result: &StepResult) -> bool {
                matches!(result, StepResult::Values { groups: 0, reducers } if reducers.len() == <Self as Cell>::WIDTH)
            }
            fn __decode(outcome: &StepOutcome, decoding: &Decoding<'_>) -> Result<Self> {
                let mut rows = rows::<Self>(outcome, decoding)?;
                match (rows.pop(), rows.is_empty()) {
                    (Some(row), true) => Ok(row),
                    _ => Err(result_shape()),
                }
            }
        }
    };
}
reduced!(A);
reduced!(A, B);
reduced!(A, B, C);
reduced!(A, B, C, D);
reduced!(A, B, C, D, E);
reduced!(A, B, C, D, E, F);
reduced!(A, B, C, D, E, F, G);
reduced!(A, B, C, D, E, F, G, H);
