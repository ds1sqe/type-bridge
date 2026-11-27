#![deny(missing_docs)]
//! Typed `query-plan/v3` programs built from generated model tokens.
//!
//! A [`PlanBuilder`] declares things, field values, inputs and `let`
//! values, then the writes over them. [`PlanBuilder::build`] validates the
//! program against the generated schema package and returns a [`Plan`],
//! which a staged [`Transaction`](crate::staged::Transaction) runs at
//! commit. The program is one pipeline: a write plan that matches nothing
//! writes nothing.
//!
//! The rules are the same in every SDK, so the same program gives the same
//! canonical bytes in Rust, Python, TypeScript and C:
//!
//! - Handles are numbered in creation order.
//! - `exact`, `subtypes`, `field`, `links`, `where_` and `let_` add to the
//!   plan's single leading match, in call order.
//! - Writes run in call order after the match. Consecutive writes of one
//!   kind (`update`, `insert`, `put`, `delete`) share one stage.
//! - Things and fields are named from their labels (`item`, `item_stock`),
//!   with `_2`, `_3`, ... on collision. `input` and `let_` names must be
//!   fresh.
//!
//! Handles belong to the builder that created them.
//!
//! This example is ignored because `Item` and `models::SCHEMA`
//! come from an application's generated schema package, which this crate
//! does not ship.
//!
//! ```ignore
//! let mut plan = Plan::builder();
//! let item = plan.exact::<Item>();
//! let stock = plan.field(item, Item::STOCK);
//! plan.where_(stock.gt(0_i64));
//! let next = plan.let_("next_stock", stock - 1_i64);
//! plan.update(item, Item::STOCK, next);
//! let plan = plan.build(&models::SCHEMA)?;
//! ```

use crate::ErrorCode;
use std::marker::PhantomData;
use std::sync::Arc;

pub mod recording;
mod results;
pub use results::PlanCellResult;

use type_bridge_contract::codec::from_canonical_json;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId};
use type_bridge_contract::limits::QueryLimits;
use type_bridge_contract::migration_assertion::{BindingId, ValueComparator};
use type_bridge_contract::query_plan::{
    ArithOp, BuiltPlans, Builtin, DocumentRole, Expr as CoreExpr, PlanBuilder as CoreBuilder,
    QueryPlan, Site,
};
use type_bridge_contract::query_plan::{InputColumnId, InputRow, QueryOperand};
use type_bridge_contract::query_remote::StagedPlan as WireStagedPlan;
pub use type_bridge_contract::query_remote::StagedResultRef;
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};

use crate::__codegen::{
    CanonicalDouble, Date, DateTime, DateTimeTz, Decimal, Duration, FieldToken, Model,
    NominalUpcast, QueryValued, RelationModel, RolePlayerBinding, RoleToken, RoleTokenCompatible,
    ThingModel, ValidationError, ValidationPath,
};
use crate::Result;
use crate::error::{Error, ModelValidationPhase};
use crate::query::{Exact, SelectionMode, Subtypes};
use crate::schema::{Schema, SchemaPackage, Unbound};
use crate::staged::{PendingError, PlanAnswer};
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::match_request::{OwnedPlanFetchResult, PlanFetchStack};
use type_bridge_orm::{
    InstalledRuntimeProjection, ProjectedQueryOrigin, ProjectedQuerySlotValue, ProjectedQueryValue,
};

fn identity_error(code: ErrorCode) -> Error {
    Error::model_validation(
        ModelValidationPhase::Input,
        code,
        vec![],
        "generated token identity is not canonical",
        None,
    )
}

fn literal_error(error: ValidationError) -> Error {
    Error::model_validation(
        ModelValidationPhase::Input,
        ErrorCode::PLAN_LITERAL_INVALID,
        vec![],
        "a plan literal is not a canonical value",
        Some(Box::new(error)),
    )
}

fn type_id<M: Model>() -> Result<TypeId> {
    from_canonical_json(M::TYPE_ID_JSON.as_bytes())
        .map_err(|_| identity_error(ErrorCode::INVALID_MODEL_IDENTITY))
}

fn owns_id(owns_id_json: &str) -> Result<OwnsFactId> {
    let invalid = || identity_error(ErrorCode::INVALID_FIELD_IDENTITY);
    let value: serde_json::Value = serde_json::from_str(owns_id_json).map_err(|_| invalid())?;
    let owner: TypeId = value
        .get("owner")
        .cloned()
        .and_then(|owner| serde_json::from_value(owner).ok())
        .ok_or_else(invalid)?;
    let attribute = value
        .get("attribute")
        .and_then(serde_json::Value::as_str)
        .and_then(|attribute| AttributeId::new(attribute).ok())
        .ok_or_else(invalid)?;
    OwnsFactId::new(owner, attribute).map_err(|_| invalid())
}

fn role_id(role_id_json: &str) -> Result<RoleId> {
    from_canonical_json(role_id_json.as_bytes())
        .map_err(|_| identity_error(ErrorCode::INVALID_ROLE_IDENTITY))
}

fn canonical<T: QueryValued>(value: &T) -> std::result::Result<CanonicalValue, ValidationError> {
    value
        .into_encoded_scalar()
        .to_canonical_value(&ValidationPath::root())
}

mod sealed {
    pub trait Sealed {
        const VALUE_TYPE: super::ValueTypeTag;
    }
}

/// A scalar domain an input column can carry: the `Domain` of a generated
/// value wrapper or of a plain Rust scalar.
pub trait PlanScalar: sealed::Sealed {}

macro_rules! plan_scalar {
    ($($domain:ty => $tag:ident),* $(,)?) => {$(
        impl sealed::Sealed for $domain {
            const VALUE_TYPE: ValueTypeTag = ValueTypeTag::$tag;
        }
        impl PlanScalar for $domain {}
    )*};
}
plan_scalar!(
    String => String,
    i64 => Long,
    CanonicalDouble => Double,
    bool => Boolean,
    Decimal => Decimal,
    Date => Date,
    DateTime => DateTime,
    DateTimeTz => DateTimeTz,
    Duration => Duration,
);

/// A matched or created thing of model `M`.
pub struct Thing<M: ThingModel, Mode: SelectionMode = Exact> {
    binding: BindingId,
    marker: PhantomData<fn() -> (M, Mode)>,
}
impl<M: ThingModel, Mode: SelectionMode> Clone for Thing<M, Mode> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<M: ThingModel, Mode: SelectionMode> Copy for Thing<M, Mode> {}
impl<M: ThingModel, Mode: SelectionMode> std::fmt::Debug for Thing<M, Mode> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("Thing")
            .field(&self.binding.get())
            .finish()
    }
}

/// One generated role to include in a fetched thing document.
pub struct FetchRole<M: ThingModel> {
    role: Result<RoleId>,
    required: bool,
    marker: PhantomData<fn() -> M>,
}

impl<M: ThingModel> FetchRole<M> {
    /// Fetch the role's player; a missing required player drops the document.
    pub fn new<Owner, Players>(role: RoleToken<Owner, Players>, required: bool) -> Self
    where
        M: RoleTokenCompatible<Owner, Players>,
        Owner: RelationModel<Schema = M::Schema>,
    {
        Self {
            role: role_id(role.role_id_json()),
            required,
            marker: PhantomData,
        }
    }
}

/// A scalar value bound by [`PlanBuilder::field`] or [`PlanBuilder::let_`].
#[derive(Clone, Copy, Debug)]
pub struct PlanValue {
    binding: BindingId,
}

/// A typed input column; rows supply its values through [`Input::value`].
pub struct Input<V> {
    column: InputColumnId,
    marker: PhantomData<fn() -> V>,
}
impl<V> Clone for Input<V> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<V> Copy for Input<V> {}
impl<V> std::fmt::Debug for Input<V> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("Input")
            .field(&self.column.get())
            .finish()
    }
}

impl<V: QueryValued> Input<V> {
    /// This column's value in one input row.
    #[must_use]
    pub fn value(self, value: V) -> InputValue {
        InputValue {
            column: self.column,
            value: canonical(&value).map(Some),
        }
    }
}
impl<V> Input<V> {
    /// An absent value for an optional column.
    #[must_use]
    pub fn absent(self) -> InputValue {
        InputValue {
            column: self.column,
            value: Ok(None),
        }
    }
}

impl Input<crate::Iid> {
    /// Read one selected IID column of an earlier entry in this staged stack.
    /// # Errors
    /// Returns an invalid generated model identity.
    pub fn result_ref<M: ThingModel>(
        self,
        source_plan: u32,
        source_column: u16,
    ) -> Result<StagedResultRef> {
        Ok(StagedResultRef {
            input: self.column,
            source_plan,
            source_column,
            expected_types: vec![type_id::<M>()?],
        })
    }
}

/// One column's value in an input row; see [`PlanBuilder::row`].
#[derive(Clone, Debug)]
pub struct InputValue {
    column: InputColumnId,
    value: std::result::Result<Option<CanonicalValue>, ValidationError>,
}

/// A scalar operand: a [`PlanValue`], an [`Input`], or a literal.
#[derive(Clone, Debug)]
pub struct Operand(std::result::Result<QueryOperand, ValidationError>);

impl From<PlanValue> for Operand {
    fn from(value: PlanValue) -> Self {
        Self(Ok(QueryOperand::Binding {
            binding: value.binding,
        }))
    }
}
impl<V> From<Input<V>> for Operand {
    fn from(input: Input<V>) -> Self {
        Self(Ok(QueryOperand::Input {
            column: input.column,
        }))
    }
}
impl<T: QueryValued> From<T> for Operand {
    fn from(value: T) -> Self {
        Self(canonical(&value).map(|value| QueryOperand::Literal { value }))
    }
}

/// A comparison between two operands, added with [`PlanBuilder::where_`].
#[derive(Clone, Debug)]
pub struct PlanCondition {
    left: Operand,
    comparator: ValueComparator,
    right: Operand,
}

macro_rules! comparisons {
    ($($name:ident => $comparator:ident, $doc:literal;)*) => {$(
        #[doc = $doc]
        #[must_use]
        pub fn $name(self, other: impl Into<Operand>) -> PlanCondition {
            PlanCondition {
                left: self.into(),
                comparator: ValueComparator::$comparator,
                right: other.into(),
            }
        }
    )*};
}
impl PlanValue {
    comparisons! {
        eq => Equal, "Require this value to equal `other`.";
        ne => NotEqual, "Require this value to differ from `other`.";
        lt => Less, "Require this value to be less than `other`.";
        le => LessOrEqual, "Require this value to be at most `other`.";
        gt => Greater, "Require this value to be greater than `other`.";
        ge => GreaterOrEqual, "Require this value to be at least `other`.";
    }
}

/// A value expression for [`PlanBuilder::let_`]. Build it with `+`, `-`,
/// `*`, `/` and `%` over values, inputs and literals, or with the builtins.
#[derive(Clone, Debug)]
pub struct PlanExpr(std::result::Result<CoreExpr, ValidationError>);

impl<T: Into<Operand>> From<T> for PlanExpr {
    fn from(operand: T) -> Self {
        Self(operand.into().0.map(CoreExpr::Operand))
    }
}

impl PlanExpr {
    fn arith(op: ArithOp, lhs: Self, rhs: Self) -> Self {
        Self(lhs.0.and_then(|lhs| {
            rhs.0.map(|rhs| CoreExpr::Arith {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })
        }))
    }
    fn call(func: Builtin, args: Vec<Self>) -> Self {
        Self(
            args.into_iter()
                .map(|arg| arg.0)
                .collect::<std::result::Result<Vec<_>, _>>()
                .map(|args| CoreExpr::Call { func, args }),
        )
    }
    /// `base` to the power `exponent`.
    #[must_use]
    pub fn pow(base: impl Into<Self>, exponent: impl Into<Self>) -> Self {
        Self::arith(ArithOp::Pow, base.into(), exponent.into())
    }
    /// Absolute value.
    #[must_use]
    pub fn abs(value: impl Into<Self>) -> Self {
        Self::call(Builtin::Abs, vec![value.into()])
    }
    /// Smallest integer not below a decimal or double.
    #[must_use]
    pub fn ceil(value: impl Into<Self>) -> Self {
        Self::call(Builtin::Ceil, vec![value.into()])
    }
    /// Largest integer not above a decimal or double.
    #[must_use]
    pub fn floor(value: impl Into<Self>) -> Self {
        Self::call(Builtin::Floor, vec![value.into()])
    }
    /// Nearest integer to a decimal or double.
    #[must_use]
    pub fn round(value: impl Into<Self>) -> Self {
        Self::call(Builtin::Round, vec![value.into()])
    }
    /// The smaller of two values of one numeric domain.
    #[must_use]
    pub fn min(left: impl Into<Self>, right: impl Into<Self>) -> Self {
        Self::call(Builtin::Min, vec![left.into(), right.into()])
    }
    /// The larger of two values of one numeric domain.
    #[must_use]
    pub fn max(left: impl Into<Self>, right: impl Into<Self>) -> Self {
        Self::call(Builtin::Max, vec![left.into(), right.into()])
    }
    /// The length of a string.
    #[must_use]
    pub fn length(value: impl Into<Self>) -> Self {
        Self::call(Builtin::Length, vec![value.into()])
    }
}

macro_rules! arithmetic {
    ($($trait:ident :: $method:ident => $op:ident;)*) => {$(
        impl<R: Into<PlanExpr>> std::ops::$trait<R> for PlanExpr {
            type Output = PlanExpr;
            fn $method(self, rhs: R) -> PlanExpr {
                PlanExpr::arith(ArithOp::$op, self, rhs.into())
            }
        }
        impl<R: Into<PlanExpr>> std::ops::$trait<R> for PlanValue {
            type Output = PlanExpr;
            fn $method(self, rhs: R) -> PlanExpr {
                PlanExpr::arith(ArithOp::$op, self.into(), rhs.into())
            }
        }
        impl<V, R: Into<PlanExpr>> std::ops::$trait<R> for Input<V> {
            type Output = PlanExpr;
            fn $method(self, rhs: R) -> PlanExpr {
                PlanExpr::arith(ArithOp::$op, self.into(), rhs.into())
            }
        }
    )*};
}
arithmetic! {
    Add::add => Add;
    Sub::sub => Sub;
    Mul::mul => Mul;
    Div::div => Div;
    Rem::rem => Mod;
}

/// A projected handle for [`PlanBuilder::returning`].
#[derive(Clone, Copy, Debug)]
pub struct Column(BindingId);
impl<M: ThingModel, Mode: SelectionMode> From<Thing<M, Mode>> for Column {
    fn from(thing: Thing<M, Mode>) -> Self {
        Self(thing.binding)
    }
}
impl From<PlanValue> for Column {
    fn from(value: PlanValue) -> Self {
        Self(value.binding)
    }
}

/// A validated `query-plan/v3` program for schema `S`.
///
/// Stage it on a [`Transaction`](crate::staged::Transaction) from
/// [`Database::transaction`](crate::Database::transaction) or
/// [`ProxyDatabase::transaction`](crate::ProxyDatabase::transaction).
struct PlanInner {
    program: PlanProgram,
}

enum PlanProgram {
    Single(QueryPlan),
    Bulk(BuiltPlans),
    Models {
        stack: Box<PlanFetchStack>,
        registry: Arc<DescriptorRegistry>,
        installed: Arc<InstalledRuntimeProjection>,
    },
}
impl PlanInner {
    fn projection(&self) -> &QueryPlan {
        match &self.program {
            PlanProgram::Single(plan) => plan,
            PlanProgram::Bulk(plans) => plans.projection_plan(),
            PlanProgram::Models { stack, .. } => stack.selection_plan(),
        }
    }
    fn writes(&self) -> bool {
        match &self.program {
            PlanProgram::Single(plan) => plan.writes(),
            PlanProgram::Bulk(plans) => plans.writes(),
            PlanProgram::Models { stack, .. } => stack.writes(),
        }
    }
}
impl AsRef<[QueryPlan]> for PlanInner {
    fn as_ref(&self) -> &[QueryPlan] {
        match &self.program {
            PlanProgram::Single(plan) => std::slice::from_ref(plan),
            PlanProgram::Bulk(plans) => plans.plans(),
            PlanProgram::Models { stack, .. } => stack.plans(),
        }
    }
}

impl AsRef<PlanFetchStack> for PlanInner {
    fn as_ref(&self) -> &PlanFetchStack {
        let PlanProgram::Models { stack, .. } = &self.program else {
            unreachable!("only model groups expose a fetch stack")
        };
        stack
    }
}

/// A generated schema with the package evidence used for explicit plan validation.
pub trait PlanSchema: Schema + Sized {
    /// The generated package's immutable schema evidence.
    fn package() -> SchemaPackage<Self>;
}

/// Compile-time admission for a plan's schema into a transaction schema.
#[doc(hidden)]
pub trait StageSchema<Destination: Schema>: Schema {}

impl<S: Schema> StageSchema<S> for Unbound {}

mod result_sealed {
    pub trait Sealed {}
}

/// A result admitted by the generated plan authoring API.
pub trait PlanResult: result_sealed::Sealed + Sized {
    /// Decode an already validated committed answer.
    #[doc(hidden)]
    fn decode(plan: &QueryPlan, answer: &PlanAnswer) -> Result<Self>;
    /// Decode only the core's published model proof and projected companion.
    #[doc(hidden)]
    fn decode_models(
        _proof: &OwnedPlanFetchResult,
        _projected: &ProjectedQueryValue,
        _installed: &InstalledRuntimeProjection,
    ) -> Result<Self> {
        Err(result_shape())
    }
}

/// Number of rows affected by a write whose model projection was not held.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Matched {
    /// The matched row count.
    pub count: u64,
}

fn result_shape() -> Error {
    Error::coded(
        ErrorCode::PLAN_RESULT_SHAPE,
        vec![],
        "the committed answer does not match the selected result",
        None,
    )
}

impl result_sealed::Sealed for PlanAnswer {}
impl PlanResult for PlanAnswer {
    fn decode(_plan: &QueryPlan, answer: &PlanAnswer) -> Result<Self> {
        Ok(answer.clone())
    }
}
impl result_sealed::Sealed for Matched {}
impl PlanResult for Matched {
    fn decode(_plan: &QueryPlan, answer: &PlanAnswer) -> Result<Self> {
        match answer {
            PlanAnswer::Matched(count) | PlanAnswer::Count(count) => Ok(Self { count: *count }),
            _ => Err(result_shape()),
        }
    }
}
impl result_sealed::Sealed for i64 {}
impl PlanResult for i64 {
    fn decode(_plan: &QueryPlan, answer: &PlanAnswer) -> Result<Self> {
        match answer {
            PlanAnswer::Count(count) => i64::try_from(*count).map_err(|_| result_shape()),
            _ => Err(result_shape()),
        }
    }
}
impl result_sealed::Sealed for bool {}
impl PlanResult for bool {
    fn decode(_plan: &QueryPlan, answer: &PlanAnswer) -> Result<Self> {
        match answer {
            PlanAnswer::Exists(value) => Ok(*value),
            _ => Err(result_shape()),
        }
    }
}

impl<M: crate::__codegen::MaterializeModel> result_sealed::Sealed for Vec<M> {}
impl<M: crate::__codegen::MaterializeModel> PlanResult for Vec<M> {
    fn decode(_plan: &QueryPlan, _answer: &PlanAnswer) -> Result<Self> {
        Err(result_shape())
    }
    fn decode_models(
        proof: &OwnedPlanFetchResult,
        projected: &ProjectedQueryValue,
        installed: &InstalledRuntimeProjection,
    ) -> Result<Self> {
        let ProjectedQueryValue::Rows { rows } = projected else {
            return Err(result_shape());
        };
        proof
            .model_rows()
            .iter()
            .map(|ordinal| {
                let slot = rows
                    .get(*ordinal)
                    .and_then(|row| row.slots().first())
                    .ok_or_else(result_shape)?;
                let ProjectedQuerySlotValue::One(thing) = slot.value() else {
                    return Err(result_shape());
                };
                let row = crate::projected_codec::projected_to_hydrated_row(thing, installed)?;
                M::materialize(&row, &crate::__codegen::HydrationCapability::new()).map_err(
                    |error| {
                        crate::entity_codec::map_validation_error(
                            error,
                            ModelValidationPhase::Hydration,
                        )
                    },
                )
            })
            .collect()
    }
}

/// A typed answer visible after the transaction commits successfully.
pub struct Pending<R> {
    answer: PendingAnswers,
    documents: std::sync::OnceLock<Arc<PlanAnswer>>,
    plan: Arc<PlanInner>,
    marker: PhantomData<fn() -> R>,
}

#[derive(Clone, Debug)]
enum PendingAnswers {
    Single(type_bridge_orm::session::staged::Pending<PlanAnswer>),
    Bulk(Vec<type_bridge_orm::session::staged::Pending<PlanAnswer>>),
    Models {
        answer: type_bridge_orm::session::staged::Pending<OwnedPlanFetchResult>,
        origin: ProjectedQueryOrigin,
        projected: Arc<
            std::sync::OnceLock<
                std::result::Result<
                    ProjectedQueryValue,
                    type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic,
                >,
            >,
        >,
    },
}
impl PendingAnswers {
    fn get(&self, plan: &PlanInner) -> std::result::Result<Arc<PlanAnswer>, PendingError> {
        match self {
            Self::Single(answer) => answer.get(),
            Self::Models { answer, .. } => answer.get().map(|proof| proof.shared_selection()),
            Self::Bulk(answers) => {
                let correlations = answers
                    .iter()
                    .map(|pending| pending.correlation())
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let answers = answers
                    .iter()
                    .map(type_bridge_orm::session::staged::Pending::get)
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let PlanProgram::Bulk(plans) = &plan.program else {
                    unreachable!("bulk pending retains bulk plans")
                };
                type_bridge_orm::session::staged::merge_plan_answers(plans, &answers, &correlations)
                    .map_err(|error| PendingError::InvalidPlan(Box::new(error)))
            }
        }
    }
}

impl<R> std::fmt::Debug for Pending<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Pending")
            .field("answer", &self.answer)
            .finish_non_exhaustive()
    }
}
impl<R> Clone for Pending<R> {
    fn clone(&self) -> Self {
        Self {
            answer: self.answer.clone(),
            documents: self.documents.clone(),
            plan: Arc::clone(&self.plan),
            marker: PhantomData,
        }
    }
}
impl<R: PlanResult> Pending<R> {
    /// Borrow the raw documents of this execution after successful commit.
    ///
    /// Does not execute another query or hydrate models. The returned slice
    /// remains valid while this pending result is borrowed.
    ///
    /// # Errors
    /// Returns the transaction's lifecycle or execution failure, or
    /// `plan_result_shape` when the selected answer is not documents.
    pub fn documents(&self) -> Result<&[serde_json::Value]> {
        if self.documents.get().is_none() {
            let answer = self.answer.get(&self.plan)?;
            if !matches!(answer.as_ref(), PlanAnswer::Documents(_)) {
                return Err(result_shape());
            }
            let _ = self.documents.set(answer);
        }
        match self
            .documents
            .get()
            .expect("successful answer retained")
            .as_ref()
        {
            PlanAnswer::Documents(documents) => Ok(documents),
            _ => unreachable!("only document answers are retained"),
        }
    }

    /// Read the selected result after successful commit.
    ///
    /// # Errors
    /// Returns the typed transaction failure or result validation error.
    pub fn result(&self) -> Result<R> {
        if let PendingAnswers::Models {
            answer,
            origin,
            projected,
        } = &self.answer
        {
            let proof = answer.get()?;
            let PlanProgram::Models {
                installed,
                registry,
                ..
            } = &self.plan.program
            else {
                unreachable!("model pending retains its finished source")
            };
            let companion = projected.get_or_init(|| {
                origin
                    .clone()
                    .materialize_borrowed_with_budget(
                        installed,
                        registry,
                        proof.request(),
                        proof.result(),
                        Default::default(),
                        &type_bridge_orm::AnswerCancellation::default(),
                        None,
                    )
                    .map(|(value, _)| value)
            });
            let companion = companion
                .as_ref()
                .map_err(|error| Error::from_sdk(error.clone()))?;
            return R::decode_models(&proof, companion, installed);
        }
        R::decode(
            self.plan.projection(),
            self.answer.get(&self.plan)?.as_ref(),
        )
    }
}
impl Pending<PlanAnswer> {
    /// Borrow the raw answer without copying rows or documents.
    ///
    /// # Errors
    /// Returns the pending transaction's unresolved or failed state.
    pub fn get(&self) -> crate::Result<Arc<PlanAnswer>> {
        self.answer
            .get(&self.plan)
            .map_err(crate::Error::from_pending)
    }
}

/// `R` identifies the result and `S` optionally brands the schema.
/// Generated packages export `Plan<R>` with their own schema fixed.
pub struct Plan<R = PlanAnswer, S: Schema = Unbound> {
    inner: PlanState,
    marker: PhantomData<fn() -> (R, S)>,
}

#[derive(Clone)]
enum PlanState {
    Built(Arc<PlanInner>),
    Held(recording::Selection),
}

impl<R, S: Schema> Clone for Plan<R, S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            marker: PhantomData,
        }
    }
}
impl<R, S: Schema> std::fmt::Debug for Plan<R, S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Plan")
            .field("writes", &self.writes())
            .finish_non_exhaustive()
    }
}

/// Ordered program explanation returned by every explain view and
/// [`Plan::explain_program`].
pub use type_bridge_orm::execution_program::{
    ExecutionProgramExplanation, ExplainedStep, ProviderStatementKind, ProvisionalProgram,
    StatementCountRange, TemplateGiven,
};
/// Common explanation shape returned by all SDKs.
pub use type_bridge_orm::plan_explain::PlanExplanation;

impl<R, S: Schema> Plan<R, S> {
    /// Inspect the exact provider program, excluding transported input values.
    /// Embedded plan constants remain visible.
    ///
    /// ```
    /// # fn inspect<R, S: type_bridge::Schema>(plan: &type_bridge::plan::Plan<R, S>) -> type_bridge::Result<()> {
    /// let explanation = plan.explain()?;
    /// assert_eq!(explanation.statements.len(), explanation.read_statements + explanation.write_statements);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns the same lowering and resource-limit diagnostics as execution.
    pub fn explain(&self) -> Result<PlanExplanation> {
        type_bridge_orm::plan_explain::explain(self.single_wire_plan()?)
            .map_err(Error::from_contract_diagnostic)
    }

    /// Inspect every plan this plan stages, in order, including model-row
    /// stacks and split bulks that [`Self::explain`] refuses with
    /// `plan_batch_split`. Performs no provider I/O.
    ///
    /// # Errors
    /// Returns the same lowering diagnostics as execution.
    pub fn explain_program(&self) -> Result<ExecutionProgramExplanation> {
        let plans = <PlanInner as AsRef<[QueryPlan]>>::as_ref(self.shared_inner()?.as_ref());
        type_bridge_orm::execution_program::ExecutionProgram::Bound(plans)
            .explain()
            .map_err(Error::from_contract_diagnostic)
    }
}

impl Plan<PlanAnswer> {
    /// Decode canonical `query-plan/v3` bytes under a schema authority
    /// verified without a generated package.
    ///
    /// The unbranded plan stages on any transaction; the executor admits it
    /// only when it serves the same authority. [`Plan::brand`] checks it
    /// against a generated package.
    ///
    /// # Errors
    ///
    /// Returns the plan decode or validation error, or
    /// `query_plan_managed_semantic_mismatch` (the code C's
    /// `type_bridge_schema_authority_decode_plan` uses)
    /// when the plan was authored under another authority.
    pub fn decode(bytes: &[u8], authority: &crate::SchemaAuthority) -> Result<Self> {
        let verified = authority.verified();
        let plan =
            type_bridge_contract::query_plan::decode_query_plan(bytes, verified.declared_schema())
                .map_err(Error::from_contract_diagnostic)?;
        if plan.managed_semantics() != verified.managed_state().managed_semantic_schema() {
            return Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::QUERY_PLAN_MANAGED_SEMANTIC_MISMATCH,
                vec![],
                "the plan belongs to another semantic schema",
                None,
            ));
        }
        Ok(Self::from_core(plan))
    }
}

impl<S: Schema> Plan<PlanAnswer, S> {
    /// Start an empty program.
    #[must_use]
    pub fn builder() -> PlanBuilder<S> {
        PlanBuilder::new()
    }
}

impl<R, S: Schema> Plan<R, S> {
    /// Record a generated program and select the result returned by `body`.
    ///
    /// # Errors
    /// Returns the first invalid token, value, ownership or core validation error.
    pub fn build<B: PlanSchema, Output>(
        body: impl FnOnce(&mut recording::Recording<B>) -> Output,
    ) -> Result<Self>
    where
        S: StageSchema<B>,
        Output: recording::IntoSelection<R, B>,
    {
        Self::with_limits(QueryLimits::CANONICAL).build(body)
    }

    /// Capture query limits once for a generated recording.
    #[must_use]
    pub fn with_limits(limits: QueryLimits) -> recording::PlanAuthoring<R, S> {
        recording::PlanAuthoring::new(limits)
    }

    fn from_core(plan: QueryPlan) -> Self {
        Self {
            inner: PlanState::Built(Arc::new(PlanInner {
                program: PlanProgram::Single(plan),
            })),
            marker: PhantomData,
        }
    }

    fn from_bulk(plans: BuiltPlans) -> Self {
        Self {
            inner: PlanState::Built(Arc::new(PlanInner {
                program: PlanProgram::Bulk(plans),
            })),
            marker: PhantomData,
        }
    }

    fn from_tuple_plan<B: PlanSchema>(
        plan: QueryPlan,
        models: &[(BindingId, &'static str)],
    ) -> Result<Self> {
        let installed = B::package().verify_and_install()?;
        let registry = crate::session::build_match_registry(&installed)?;
        let slots = models
            .iter()
            .map(|(binding, descriptor)| {
                let descriptor: TypeId = from_canonical_json(descriptor.as_bytes())
                    .map_err(Error::from_contract_diagnostic)?;
                let kind = match descriptor.kind() {
                    type_bridge_contract::id::TypeKind::Entity => "entity",
                    type_bridge_contract::id::TypeKind::Relation => "relation",
                    _ => return Err(result_shape()),
                };
                Ok((
                    *binding,
                    type_bridge_orm::match_request::DescriptorId::new(format!(
                        "{kind}:{}",
                        descriptor.label().as_str()
                    )),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let stack =
            type_bridge_orm::match_request::build_plan_fetch_stack(&registry, &plan, &slots)
                .map_err(Error::from_contract_diagnostic)?;
        Ok(Self {
            inner: PlanState::Built(Arc::new(PlanInner {
                program: PlanProgram::Models {
                    stack: Box::new(stack),
                    registry,
                    installed,
                },
            })),
            marker: PhantomData,
        })
    }

    fn from_model_plans<B: PlanSchema>(
        plans: BuiltPlans,
        binding: BindingId,
        descriptor_json: &str,
    ) -> Result<Self> {
        let installed = B::package().verify_and_install()?;
        let registry = crate::session::build_match_registry(&installed)?;
        let descriptor: TypeId = from_canonical_json(descriptor_json.as_bytes())
            .map_err(Error::from_contract_diagnostic)?;
        let descriptor = type_bridge_orm::match_request::DescriptorId::new(format!(
            "{}:{}",
            match descriptor.kind() {
                type_bridge_contract::id::TypeKind::Entity => "entity",
                type_bridge_contract::id::TypeKind::Relation => "relation",
                _ => return Err(result_shape()),
            },
            descriptor.label().as_str()
        ));
        let stack = type_bridge_orm::match_request::build_bulk_plan_fetch_stack(
            &registry,
            plans,
            (binding, descriptor),
        )
        .map_err(Error::from_contract_diagnostic)?;
        Ok(Self {
            inner: PlanState::Built(Arc::new(PlanInner {
                program: PlanProgram::Models {
                    stack: Box::new(stack),
                    registry,
                    installed,
                },
            })),
            marker: PhantomData,
        })
    }

    fn held(selection: recording::Selection) -> Self {
        Self {
            inner: PlanState::Held(selection),
            marker: PhantomData,
        }
    }

    fn shared_inner(&self) -> Result<&Arc<PlanInner>> {
        match &self.inner {
            PlanState::Built(inner) => Ok(inner),
            PlanState::Held(_) => Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::PLAN_CONTEXT_MISSING,
                vec![],
                "finish the recording before using its held result",
                None,
            )),
        }
    }
    /// Drop the compile-time schema brand without changing or validating the plan.
    #[must_use]
    pub fn erase(self) -> Plan<R> {
        Plan {
            inner: self.inner,
            marker: PhantomData,
        }
    }

    /// Explicitly check the generated schema and return a plan branded by it.
    ///
    /// # Errors
    /// Returns a typed refusal when the plan's semantic scope differs.
    pub fn validate<T: PlanSchema>(self) -> Result<Plan<R, T>> {
        self.brand::<T>()
    }

    /// Check the generated package's semantic scope before adding its brand.
    ///
    /// # Errors
    /// Returns a typed refusal when the package or scope is invalid.
    pub fn brand<T: PlanSchema>(self) -> Result<Plan<R, T>> {
        let source = self.inner()?;
        let authority = T::package().plan_authority()?;
        if source.managed_semantics() != authority.managed_state().managed_semantic_schema() {
            return Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::PLAN_SCHEMA_MISMATCH,
                vec![],
                "the plan belongs to another semantic schema",
                None,
            ));
        }
        Ok(Plan {
            inner: self.inner,
            marker: PhantomData,
        })
    }

    /// The plan's canonical `query-plan/v3` bytes, identical in every SDK.
    ///
    /// # Errors
    ///
    /// Returns an error when the plan exceeds the canonical codec limits.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>> {
        self.single_wire_plan()?
            .canonical_bytes()
            .map_err(Error::from_contract_diagnostic)
    }

    /// Whether the plan writes, which makes an inferred transaction kind
    /// `Write`.
    #[must_use]
    pub fn writes(&self) -> bool {
        match &self.inner {
            PlanState::Built(inner) => inner.writes(),
            PlanState::Held(selection) => selection.writes,
        }
    }

    fn single_wire_plan(&self) -> Result<&QueryPlan> {
        match <PlanInner as AsRef<[QueryPlan]>>::as_ref(self.shared_inner()?.as_ref()) {
            [plan] => Ok(plan),
            _ => Err(Error::model_validation(
                ModelValidationPhase::Input,
                ErrorCode::PLAN_BATCH_SPLIT,
                vec![],
                "a split or empty bulk has no single wire plan",
                None,
            )),
        }
    }

    pub(crate) fn inner(&self) -> Result<&QueryPlan> {
        Ok(self.shared_inner()?.projection())
    }

    pub(crate) fn stage(
        &self,
        tx: &mut type_bridge_orm::session::staged::Transaction,
        origin: ProjectedQueryOrigin,
    ) -> std::result::Result<Pending<R>, PendingError> {
        let source = self.shared_inner().expect("stage admitted a built plan");
        match &source.program {
            PlanProgram::Single(_) => tx
                .stage_shared_plan(Arc::clone(source), 0)
                .map(|answer| self.pending(answer)),
            PlanProgram::Models { registry, .. } => tx
                .stage_plan_fetch(Arc::clone(source), Arc::clone(registry), Default::default())
                .map(|answer| Pending {
                    documents: std::sync::OnceLock::new(),
                    answer: PendingAnswers::Models {
                        answer,
                        origin,
                        projected: Arc::new(std::sync::OnceLock::new()),
                    },
                    plan: Arc::clone(source),
                    marker: PhantomData,
                }),
            PlanProgram::Bulk(plans) => tx
                .stage_plans(Arc::clone(source), plans.returns_documents())
                .map(|answers| Pending {
                    documents: std::sync::OnceLock::new(),
                    answer: PendingAnswers::Bulk(answers),
                    plan: Arc::clone(source),
                    marker: PhantomData,
                }),
        }
    }

    pub(crate) fn pending(
        &self,
        answer: type_bridge_orm::session::staged::Pending<PlanAnswer>,
    ) -> Pending<R> {
        Pending {
            documents: std::sync::OnceLock::new(),
            answer: PendingAnswers::Single(answer),
            plan: Arc::clone(self.shared_inner().expect("stage admitted a built plan")),
            marker: PhantomData,
        }
    }
}

/// One authored staged invocation, including its future IID references.
/// Queue the complete block with [`crate::staged::Transaction::stage_stack`].
pub struct StagedPlan<S: Schema> {
    entry: WireStagedPlan,
    authority: Arc<type_bridge_schema::VerifiedSchemaAuthority>,
    plan: Plan<PlanAnswer, S>,
}

impl<S: Schema> StagedPlan<S> {
    /// Inspect authored dependency metadata; future IID values stay absent.
    #[must_use]
    pub fn result_refs(&self) -> &[StagedResultRef] {
        self.entry.result_refs()
    }

    pub(crate) fn stage_stack(
        plans: &[Self],
        transaction: &mut type_bridge_orm::session::staged::Transaction,
    ) -> std::result::Result<Vec<Pending<PlanAnswer>>, PendingError> {
        let Some(first) = plans.first() else {
            return Ok(vec![]);
        };
        let answers = transaction.stage_plan_stack(
            plans.iter().map(|plan| plan.entry.clone()).collect(),
            first.authority.shared_declared_schema(),
        )?;
        Ok(plans
            .iter()
            .zip(answers)
            .map(|(plan, answer)| plan.plan.pending(answer))
            .collect())
    }
}

/// Builds one [`Plan`]. See the [module documentation](self) for the rules.
///
/// Methods never fail; the first invalid call is returned by
/// [`Self::build`].
pub struct PlanBuilder<S: Schema> {
    core: CoreBuilder,
    error: Option<Error>,
    marker: PhantomData<fn() -> S>,
}

impl<S: Schema> Default for PlanBuilder<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Schema> std::fmt::Debug for PlanBuilder<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlanBuilder")
            .finish_non_exhaustive()
    }
}

impl<S: Schema> PlanBuilder<S> {
    /// An empty program.
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(QueryLimits::CANONICAL)
    }

    /// An empty program using `limits` for validation and canonical values.
    #[must_use]
    pub fn with_limits(limits: QueryLimits) -> Self {
        type_bridge_orm::debug::init();
        Self {
            core: CoreBuilder::with_limits(limits),
            error: None,
            marker: PhantomData,
        }
    }

    fn check<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.error.get_or_insert(error);
                None
            }
        }
    }

    fn operand(&mut self, operand: impl Into<Operand>) -> QueryOperand {
        let operand = operand.into().0.map_err(literal_error);
        self.check(operand).unwrap_or(QueryOperand::Literal {
            value: CanonicalValue::Boolean(false),
        })
    }

    fn thing<M: ThingModel<Schema = S>, Mode: SelectionMode>(
        &mut self,
        binding: impl FnOnce(&mut CoreBuilder, TypeId) -> BindingId,
    ) -> Thing<M, Mode> {
        let binding = match self.check(type_id::<M>()) {
            Some(type_id) => binding(&mut self.core, type_id),
            None => BindingId::new(0).expect("zero is a valid binding"),
        };
        Thing {
            binding,
            marker: PhantomData,
        }
    }

    /// Match things of exactly model `M`.
    pub fn exact<M: ThingModel<Schema = S>>(&mut self) -> Thing<M, Exact> {
        self.thing(CoreBuilder::exact)
    }

    /// Match things of model `M` or any of its subtypes.
    pub fn subtypes<M: ThingModel<Schema = S>>(&mut self) -> Thing<M, Subtypes> {
        self.thing(CoreBuilder::subtypes)
    }

    /// Match a model by IID, admitting its concrete subtypes.
    pub fn by_iid<M: ThingModel<Schema = S>>(&mut self, iid: &crate::Iid) -> Thing<M, Subtypes> {
        let thing = self.subtypes::<M>();
        self.core.by_iid(thing.binding, iid.as_str());
        thing
    }

    /// Match a model by an invocation IID, including a staged result reference.
    pub fn by_iid_input<M: ThingModel<Schema = S>>(
        &mut self,
        input: Input<crate::Iid>,
    ) -> Thing<M, Subtypes> {
        let thing = self.subtypes::<M>();
        self.core.by_iid_input(thing.binding, input.column);
        thing
    }

    /// Bind a caller value as an implicit input at a generated model field.
    pub fn bind_value<M, Mode, Owner, V>(
        &mut self,
        thing: Thing<M, Mode>,
        token: FieldToken<Owner, V>,
        value: impl QueryValued,
    ) -> Operand
    where
        M: ThingModel<Schema = S> + NominalUpcast<Owner>,
        Mode: SelectionMode,
        Owner: Model<Schema = S>,
    {
        let value = self.check(canonical(&value).map_err(literal_error));
        let field = self.check(owns_id(token.owns_id_json()));
        let operand = match (field, value) {
            (Some(field), Some(value)) => Some(self.core.bind_value(
                Site::new(thing.binding, field.attribute().label().as_str()),
                value,
            )),
            _ => None,
        };
        Operand(Ok(operand.unwrap_or(QueryOperand::Literal {
            value: CanonicalValue::Boolean(false),
        })))
    }

    /// Return the cached scalar binding used by generated handle accessors.
    pub fn field_value<M, Mode, Owner, V>(
        &mut self,
        thing: Thing<M, Mode>,
        token: FieldToken<Owner, V>,
    ) -> PlanValue
    where
        M: ThingModel<Schema = S> + NominalUpcast<Owner>,
        Mode: SelectionMode,
        Owner: Model<Schema = S>,
    {
        let binding = match self.check(owns_id(token.owns_id_json())) {
            Some(field) => self
                .core
                .field_value(thing.binding, field.attribute().clone()),
            None => BindingId::new(0).expect("zero is a valid binding"),
        };
        PlanValue { binding }
    }

    /// Bind the value of `thing`'s field. Things without the field do not
    /// match.
    pub fn field<M, Mode, Owner, V>(
        &mut self,
        thing: Thing<M, Mode>,
        token: FieldToken<Owner, V>,
    ) -> PlanValue
    where
        M: ThingModel<Schema = S> + NominalUpcast<Owner>,
        Mode: SelectionMode,
        Owner: Model<Schema = S>,
    {
        let binding = match self.check(owns_id(token.owns_id_json())) {
            Some(field) => self.core.field(thing.binding, field.attribute().clone()),
            None => BindingId::new(0).expect("zero is a valid binding"),
        };
        PlanValue { binding }
    }

    /// Declare an input column named `name`; each [`Self::row`] supplies a
    /// value. Many rows run the one plan over all of them.
    pub fn input<V>(&mut self, name: &str) -> Input<V>
    where
        V: QueryValued,
        V::Domain: PlanScalar,
    {
        let column = self
            .core
            .input(name, <V::Domain as sealed::Sealed>::VALUE_TYPE, false);
        Input {
            column,
            marker: PhantomData,
        }
    }

    /// Declare an optional input column; rows may give it
    /// [`Input::absent`].
    pub fn optional_input<V>(&mut self, name: &str) -> Input<V>
    where
        V: QueryValued,
        V::Domain: PlanScalar,
    {
        let column = self
            .core
            .input(name, <V::Domain as sealed::Sealed>::VALUE_TYPE, true);
        Input {
            column,
            marker: PhantomData,
        }
    }

    /// Require `condition` of every matched row.
    pub fn where_(&mut self, condition: PlanCondition) -> &mut Self {
        let left = self.operand(condition.left);
        let right = self.operand(condition.right);
        self.core.compare(left, condition.comparator, right);
        self
    }

    /// Require `relation` to link `player` in `role`.
    pub fn links<R, RMode, Owner, Players, P, PMode>(
        &mut self,
        relation: Thing<R, RMode>,
        role: RoleToken<Owner, Players>,
        player: Thing<P, PMode>,
    ) -> &mut Self
    where
        R: ThingModel<Schema = S> + RoleTokenCompatible<Owner, Players>,
        RMode: SelectionMode,
        Owner: RelationModel<Schema = S>,
        Players: RolePlayerBinding<P, PMode>,
        P: ThingModel<Schema = S>,
        PMode: SelectionMode,
    {
        if let Some(role) = self.check(role_id(role.role_id_json())) {
            self.core.links(relation.binding, role, player.binding);
        }
        self
    }

    /// Bind `name` to `expr`, evaluated for each matched row.
    pub fn let_(&mut self, name: &str, expr: impl Into<PlanExpr>) -> PlanValue {
        let expr = expr.into().0.map_err(literal_error);
        let expr = self
            .check(expr)
            .unwrap_or(CoreExpr::Operand(QueryOperand::Literal {
                value: CanonicalValue::Boolean(false),
            }));
        PlanValue {
            binding: self.core.let_(name, expr),
        }
    }

    /// Replace `thing`'s field value with `value`.
    pub fn update<M, Mode, Owner, V>(
        &mut self,
        thing: Thing<M, Mode>,
        token: FieldToken<Owner, V>,
        value: impl Into<Operand>,
    ) -> &mut Self
    where
        M: ThingModel<Schema = S> + NominalUpcast<Owner>,
        Mode: SelectionMode,
        Owner: Model<Schema = S>,
    {
        let operand = self.operand(value);
        if let Some(field) = self.check(owns_id(token.owns_id_json())) {
            self.core.update(thing.binding, field, operand);
        }
        self
    }

    /// Make `player` the `role` player of `relation`.
    pub fn update_player<R, RMode, Owner, Players, P, PMode>(
        &mut self,
        relation: Thing<R, RMode>,
        role: RoleToken<Owner, Players>,
        player: Thing<P, PMode>,
    ) -> &mut Self
    where
        R: ThingModel<Schema = S> + RoleTokenCompatible<Owner, Players>,
        RMode: SelectionMode,
        Owner: RelationModel<Schema = S>,
        Players: RolePlayerBinding<P, PMode>,
        P: ThingModel<Schema = S>,
        PMode: SelectionMode,
    {
        if let Some(role) = self.check(role_id(role.role_id_json())) {
            self.core
                .update_player(relation.binding, role, player.binding);
        }
        self
    }

    /// Create a thing of model `M`; give it fields and players on the
    /// returned [`NewThing`].
    pub fn insert<M: ThingModel<Schema = S>>(&mut self) -> NewThing<'_, S, M> {
        let thing = self.thing(CoreBuilder::insert);
        NewThing {
            builder: self,
            thing,
        }
    }

    /// Match a thing of model `M` with the fields and players given on the
    /// returned [`NewThing`], or create it.
    pub fn put<M: ThingModel<Schema = S>>(&mut self) -> NewThing<'_, S, M> {
        let thing = self.thing(CoreBuilder::put);
        NewThing {
            builder: self,
            thing,
        }
    }

    /// Delete `thing`.
    pub fn delete<M: ThingModel<Schema = S>, Mode: SelectionMode>(
        &mut self,
        thing: Thing<M, Mode>,
    ) -> &mut Self {
        self.core.delete(thing.binding);
        self
    }

    /// Delete `thing`'s field, keeping the thing.
    pub fn delete_field<M, Mode, Owner, V>(
        &mut self,
        thing: Thing<M, Mode>,
        token: FieldToken<Owner, V>,
    ) -> &mut Self
    where
        M: ThingModel<Schema = S> + NominalUpcast<Owner>,
        Mode: SelectionMode,
        Owner: Model<Schema = S>,
    {
        if let Some(field) = self.check(owns_id(token.owns_id_json())) {
            self.core.delete_field(thing.binding, field);
        }
        self
    }

    /// Remove `player` from `relation`'s `role`.
    pub fn delete_player<R, RMode, Owner, Players, P, PMode>(
        &mut self,
        relation: Thing<R, RMode>,
        role: RoleToken<Owner, Players>,
        player: Thing<P, PMode>,
    ) -> &mut Self
    where
        R: ThingModel<Schema = S> + RoleTokenCompatible<Owner, Players>,
        RMode: SelectionMode,
        Owner: RelationModel<Schema = S>,
        Players: RolePlayerBinding<P, PMode>,
        P: ThingModel<Schema = S>,
        PMode: SelectionMode,
    {
        if let Some(role) = self.check(role_id(role.role_id_json())) {
            self.core
                .delete_player(relation.binding, role, player.binding);
        }
        self
    }

    /// Add one input row. Every column appears at most once; a missing
    /// optional column is absent.
    pub fn row(&mut self, values: impl IntoIterator<Item = InputValue>) -> &mut Self {
        let mut row: Vec<Option<CanonicalValue>> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for value in values {
            let index = usize::from(value.column.get());
            if !seen.insert(index) {
                self.check::<()>(Err(Error::model_validation(
                    ModelValidationPhase::Input,
                    ErrorCode::PLAN_INPUT_DUPLICATE,
                    vec![],
                    "an input row gives one column twice",
                    None,
                )));
                return self;
            }
            let Some(value) = self.check(value.value.map_err(literal_error)) else {
                return self;
            };
            if row.len() <= index {
                row.resize(index + 1, None);
            }
            row[index] = value;
        }
        self.core.row(row);
        self
    }

    /// Project `columns`, in order. A write plan then answers these rows
    /// from the same pipeline instead of its matched count.
    pub fn returning(&mut self, columns: impl IntoIterator<Item = impl Into<Column>>) -> &mut Self {
        self.core
            .returning(columns.into_iter().map(|column| column.into().0).collect());
        self
    }

    /// Describe `thing` and its listed role players.
    /// Call before deleting `thing` to return a deletion snapshot.
    pub fn fetch<M, Mode>(
        &mut self,
        thing: Thing<M, Mode>,
        roles: impl IntoIterator<Item = FetchRole<M>>,
    ) -> &mut Self
    where
        M: ThingModel<Schema = S>,
        Mode: SelectionMode,
    {
        let roles = roles
            .into_iter()
            .map(|role| {
                self.check(role.role)
                    .map(|id| DocumentRole::new(id, role.required))
            })
            .collect::<Option<Vec<_>>>();
        if let Some(roles) = roles {
            self.core.fetch(thing.binding, roles);
        }
        self
    }

    /// Answer the number of rows a read plan matches.
    pub fn count(&mut self) -> &mut Self {
        self.core.count();
        self
    }

    /// Answer whether a read plan matches any row.
    pub fn exists(&mut self) -> &mut Self {
        self.core.exists();
        self
    }

    /// Finalize one staged invocation with typed template cells and IID references.
    ///
    /// Use [`Input::absent`] for every referenced cell. Source indexes are relative
    /// to the complete block passed to [`crate::staged::Transaction::stage_stack`].
    /// # Errors
    /// Returns the first builder error or an invalid template or reference.
    pub fn build_staged(
        self,
        schema: &SchemaPackage<S>,
        rows: Vec<Vec<InputValue>>,
        result_refs: Vec<StagedResultRef>,
    ) -> Result<StagedPlan<S>> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let mut templates = Vec::with_capacity(rows.len());
        for row in rows {
            let mut values = vec![None; self.core.input_columns().len()];
            let mut seen = std::collections::BTreeSet::new();
            for cell in row {
                let index = usize::from(cell.column.get());
                let Some(value) = values.get_mut(index) else {
                    return Err(identity_error(ErrorCode::PLAN_BUILDER_HANDLE_UNKNOWN));
                };
                if !seen.insert(index) {
                    return Err(identity_error(ErrorCode::PLAN_INPUT_DUPLICATE));
                }
                *value = cell.value.map_err(literal_error)?;
            }
            templates.push(InputRow::new(values));
        }
        let authority = schema.plan_authority()?;
        let entry = self
            .core
            .build_staged(
                authority.declared_schema(),
                authority.managed_state().managed_semantic_schema().clone(),
                templates,
                result_refs,
            )
            .map_err(Error::from_contract_diagnostic)?;
        Ok(StagedPlan {
            plan: Plan::from_core(entry.plan().clone()),
            entry,
            authority,
        })
    }

    /// Validate the program against the generated schema package.
    ///
    /// A plan with writes answers its matched row count, or the
    /// [`Self::returning`] rows. A read answers rows, or
    /// [`Self::count`] / [`Self::exists`].
    ///
    /// # Errors
    ///
    /// Returns the first invalid builder call, a package without compiled
    /// schema authority, or the plan validation failure (for example a
    /// field the thing does not own, or a key field update).
    pub fn build(self, schema: &SchemaPackage<S>) -> Result<Plan<PlanAnswer, S>> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let authority = schema.plan_authority()?;
        let plan = self
            .core
            .build(
                authority.declared_schema(),
                authority.managed_state().managed_semantic_schema().clone(),
            )
            .map_err(Error::from_contract_diagnostic)?;
        Ok(Plan::from_core(plan))
    }
}

/// A thing being inserted or put; add its fields and players, then take
/// its handle with [`Self::thing`].
pub struct NewThing<'a, S: Schema, M: ThingModel<Schema = S>> {
    builder: &'a mut PlanBuilder<S>,
    thing: Thing<M, Exact>,
}

impl<S: Schema, M: ThingModel<Schema = S>> std::fmt::Debug for NewThing<'_, S, M> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("NewThing")
            .field(&self.thing)
            .finish()
    }
}

impl<S: Schema, M: ThingModel<Schema = S>> NewThing<'_, S, M> {
    /// Give the new thing a field value.
    pub fn field<Owner, V>(self, token: FieldToken<Owner, V>, value: impl Into<Operand>) -> Self
    where
        M: NominalUpcast<Owner>,
        Owner: Model<Schema = S>,
    {
        let operand = self.builder.operand(value);
        if let Some(field) = self.builder.check(owns_id(token.owns_id_json())) {
            self.builder
                .core
                .thing_field(self.thing.binding, field, operand);
        }
        self
    }

    /// Give the new relation a role player.
    pub fn player<Owner, Players, P, PMode>(
        self,
        role: RoleToken<Owner, Players>,
        player: Thing<P, PMode>,
    ) -> Self
    where
        M: RoleTokenCompatible<Owner, Players>,
        Owner: RelationModel<Schema = S>,
        Players: RolePlayerBinding<P, PMode>,
        P: ThingModel<Schema = S>,
        PMode: SelectionMode,
    {
        if let Some(role) = self.builder.check(role_id(role.role_id_json())) {
            self.builder
                .core
                .thing_player(self.thing.binding, role, player.binding);
        }
        self
    }

    /// The new thing's handle.
    #[must_use]
    pub fn thing(self) -> Thing<M, Exact> {
        self.thing
    }
}

#[cfg(test)]
mod tests;

/// Typed values and handles used by generated authoring helpers.
pub use recording::{
    Condition, Expr, Handle, LiteralInput, ManagerInput, Recording, RecordingInput, Value,
};
