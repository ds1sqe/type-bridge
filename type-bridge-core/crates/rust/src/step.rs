//! Plans as typed step values.
//!
//! A plan is a plain immutable value built from a generated package's
//! models: a [`Binding`] is a TypeQL variable of one model
//! (`Item::get(..)`, `Item::where_(..)`), a [`Cond`] a condition on it, an
//! [`Expr`] a value read from it, and [`Binding::set`], [`Binding::delete`]
//! and the generated inserts are write steps. [`plan`] joins steps into one
//! statement whose last step is the result. [`select`] returns model and scalar
//! columns, including an [`optional`] model where it matches or a [`collect`]
//! column with each row's matches. [`cross`] pairs independent bindings.
//! Nothing is sent until the plan is fired with `read` or `write`, or staged in a
//! [`Transaction`]; the plan's type says what comes back.
//! Generated `all`, `where_` and keyed `get` include subtypes. A concrete
//! parent also has `exact()`. Use `set(F, None)` to clear an optional field.
//! A standalone `put` answers every matching model as a vector. On concrete
//! entities with only scalar fields, `insert_many` and `put_many` take literal
//! rows of the same verb. Inserts answer in input order. Puts run every
//! row as TypeDB does and answer the models TypeDB answers for them.
//! `.count()` on either answers
//! the number of rows written instead.
//! [`IntoPlan::explain`] shows the program without a connection. Call
//! [`ExecutionProgramExplanation::text`] for its provider statements in
//! dispatch order.
//!
//! The values are recorded through the core's step list
//! (`type_bridge_contract::query_steps`); every literal travels as a plan
//! parameter. An invalid literal or token does not fail where it is
//! written: it is reported when the plan is explained or staged.

mod decode;
mod fire;

use std::marker::PhantomData;
use std::ops::{Add, Div, Mul, Rem, Sub};
use std::sync::Arc;

use type_bridge_contract::codec::from_canonical_json;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{AttributeId, FunctionId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::{ArithOp, OrderDirection, Reducer};
use type_bridge_contract::query_steps::{
    self as core_steps, Column, Condition, Step, Thing, Value,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

pub use decode::Decode;
#[cfg(feature = "typedb")]
pub(crate) use fire::execute_borrowed;
pub use fire::{Staged, Transaction};
/// The ordered program a plan lowers to, returned by [`IntoPlan::explain`].
pub use type_bridge_orm::execution_program::ExecutionProgramExplanation;

use crate::__codegen::{
    CanonicalDouble, Date, DateTime, DateTimeTz, Decimal, Duration, EncodedScalar, FieldKind,
    FieldToken, Model, NominalUpcast, OrderedValued, Playing, QueryValued, RolePlayerBinding,
    RoleToken, RoleWritePlayer, SubtypeRootModel, TextValued, ThingModel, ValidationPath,
};
use crate::ErrorCode;
use crate::error::ModelValidationPhase;
use crate::error::map_validation_error;
use crate::schema::PlanSchema;
use sealed::PlanKind;

mod sealed {
    pub trait Sealed {}
    impl Sealed for () {}

    /// The kind of a plan that reads `Self` and `O`: `Read` only if both read.
    pub trait PlanKind: Sealed {
        /// The joined kind.
        type Max<O>;
        /// The kind of a joined plan that ends here: a selection of an
        /// insert needs that insert earlier in the plan, which writes.
        type Settled;
    }

    // A clear is a set input, but cannot be an Arg in a downstream package.
    pub trait SetInput {}
    impl<T: Sealed> SetInput for T {}
    impl SetInput for Option<std::convert::Infallible> {}

    /// An insert column whose insert must occur earlier in the same plan.
    pub struct NeedsPriorInsert;
    impl Sealed for NeedsPriorInsert {}

    // References and tuples of sealed values: steps, columns, the tuples
    // of `plan(..)`, `select(..)` and `reduce(..)`.
    impl<T: Sealed + ?Sized> Sealed for &T {}
    macro_rules! tuples {
        ($($t:ident),+) => { impl<$($t),+> Sealed for ($($t,)+) {} };
    }
    tuples!(A);
    tuples!(A, B);
    tuples!(A, B, C);
    tuples!(A, B, C, D);
    tuples!(A, B, C, D, E);
    tuples!(A, B, C, D, E, F);
    tuples!(A, B, C, D, E, F, G);
    tuples!(A, B, C, D, E, F, G, H);
    tuples!(A, B, C, D, E, F, G, H, I);
    tuples!(A, B, C, D, E, F, G, H, I, J);
    tuples!(A, B, C, D, E, F, G, H, I, J, K);
    tuples!(A, B, C, D, E, F, G, H, I, J, K, L);
    tuples!(A, B, C, D, E, F, G, H, I, J, K, L, N);
    tuples!(A, B, C, D, E, F, G, H, I, J, K, L, N, O);
    tuples!(A, B, C, D, E, F, G, H, I, J, K, L, N, O, P);
    tuples!(A, B, C, D, E, F, G, H, I, J, K, L, N, O, P, Q);
}

// ---- faults ---------------------------------------------------------------

/// The first invalid literal or token a value was built from; reported
/// when the plan is explained or staged.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct Fault(Option<Arc<crate::Error>>);

impl Fault {
    fn of(diagnostic: Diagnostic) -> Self {
        Self::refused(crate::Error::from_contract_diagnostic(diagnostic))
    }

    fn refused(error: crate::Error) -> Self {
        Self(Some(Arc::new(error)))
    }

    /// A write names the thing receiving the value. A comparison or key
    /// lookup keeps the field token's declaring owner.
    fn of_field(self, owns: Option<&OwnsFactId>, written: Option<&Thing>) -> Self {
        match (self.0, owns) {
            (Some(error), Some(owns)) => {
                let field = written.and_then(|thing| {
                    OwnsFactId::new(thing.type_id().clone(), owns.attribute().clone()).ok()
                });
                Self::refused(error.again().of_field(field.as_ref().unwrap_or(owns)))
            }
            (error, _) => Self(error),
        }
    }

    /// The earlier fault, or `other`'s.
    fn and(self, other: &Self) -> Self {
        if self.0.is_some() {
            self
        } else {
            other.clone()
        }
    }

    fn check(&self) -> crate::Result<()> {
        match &self.0 {
            Some(error) => Err(error.again()),
            None => Ok(()),
        }
    }
}

/// A value whose fault is already recorded; it is never lowered.
fn placeholder() -> Value {
    Value::literal(CanonicalValue::Boolean(false))
}

fn placeholder_type() -> TypeId {
    TypeId::new(TypeKind::Entity, "thing").expect("a valid label")
}

fn type_of<M: Model>() -> (TypeId, Fault) {
    match from_canonical_json::<TypeId>(M::TYPE_ID_JSON.as_bytes()) {
        Ok(type_id) => (type_id, Fault::default()),
        Err(diagnostic) => (placeholder_type(), Fault::of(diagnostic)),
    }
}

fn owns_fact(owns_id_json: &str) -> Result<OwnsFactId, Diagnostic> {
    let invalid = || {
        Diagnostic::new(
            ErrorCode::INVALID_FIELD_IDENTITY,
            "the field token's identity is not a generated ownership",
        )
    };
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

/// A field token's ownership, or the fault that it is not one.
fn owns_of<O: Model, A>(token: FieldToken<O, A>) -> (Option<OwnsFactId>, Fault) {
    match owns_fact(token.owns_id_json()) {
        Ok(owns) => (Some(owns), Fault::default()),
        Err(diagnostic) => (None, Fault::of(diagnostic)),
    }
}

/// `thing`'s value of `token`'s field.
fn field_of<O: Model, A>(thing: &Thing, token: FieldToken<O, A>) -> (Value, Fault) {
    match owns_of(token) {
        (Some(owns), fault) => (thing.field(owns.attribute().clone()), fault),
        (None, fault) => (placeholder(), fault),
    }
}

fn role_of<O: Model, P>(token: RoleToken<O, P>) -> (Option<RoleId>, Fault) {
    match from_canonical_json::<RoleId>(token.role_id_json().as_bytes()) {
        Ok(role) => (Some(role), Fault::default()),
        Err(diagnostic) => (None, Fault::of(diagnostic)),
    }
}

// ---- kinds ----------------------------------------------------------------

/// A plan that only reads: `read` and `write` fire it.
#[derive(Debug)]
pub struct Read;
/// A plan that writes: only `write` fires it.
#[derive(Debug)]
pub struct Write;
impl sealed::Sealed for Read {}
impl sealed::Sealed for Write {}

/// A plan kind that a transaction of kind `Tx` can run.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot run in a `{Tx}` transaction",
    note = "use `write` to fire a write plan or stage writes in `write_transaction()`. A selection of an insert needs a `plan((..))` that inserts it first"
)]
pub trait AllowedIn<Tx>: sealed::Sealed {}
impl AllowedIn<Read> for Read {}
impl AllowedIn<Write> for Read {}
impl AllowedIn<Write> for Write {}

impl PlanKind for Read {
    type Max<O> = O;
    type Settled = Read;
}
impl PlanKind for Write {
    type Max<O> = Write;
    type Settled = Write;
}
impl PlanKind for sealed::NeedsPriorInsert {
    type Max<O> = Self;
    type Settled = Write;
}
type Max<A, B> = <A as PlanKind>::Max<B>;

/// `Self` is the generated package `S`.
#[diagnostic::on_unimplemented(
    message = "expected generated package `{S}`, found `{Self}`",
    label = "use the same generated package for all steps and the connection"
)]
pub trait OfSchema<S>: crate::schema::Schema {}
impl<S: crate::schema::Schema> OfSchema<S> for S {}

// ---- cardinality ----------------------------------------------------------

/// A value read from a matched binding: one per row.
#[derive(Debug)]
pub struct Many;
/// A literal, known before the statement runs.
#[derive(Debug)]
pub struct One;
impl sealed::Sealed for Many {}
impl sealed::Sealed for One {}

/// Whether a value is a literal ([`One`]) or read from a binding
/// ([`Many`]). A key lookup takes a literal, and a bulk insert takes
/// inserts of literal fields only, with any players. Every statement
/// answers its rows either way.
pub trait Card: sealed::Sealed {
    /// [`One`] only while both are literals.
    type Join<O: Card>: Card;
    #[doc(hidden)]
    const LITERAL: bool;
}
impl Card for One {
    type Join<O: Card> = O;
    const LITERAL: bool = true;
}
impl Card for Many {
    type Join<O: Card> = Many;
    const LITERAL: bool = false;
}

// ---- field kinds ----------------------------------------------------------

/// A key field: matched and compared, never set.
#[derive(Debug)]
pub struct Key;
/// A required field: set, never cleared.
#[derive(Debug)]
pub struct Required;
/// An optional field: set or cleared.
#[derive(Debug)]
pub struct Optional;

/// A field with several values: compared, never set.
#[derive(Debug)]
pub struct Multiple;

/// A field kind `set` writes.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` field cannot be set",
    label = "keys are matched and multi-valued fields compared, never written by `set`"
)]
pub trait Settable {}
impl Settable for Required {}
impl Settable for Optional {}

// ---- values ---------------------------------------------------------------

/// A value inside a plan: a field, literal, arithmetic or scalar schema
/// function call. `D` is the selected cell type (`i64`, `Option<String>`,
/// ...) and `S` is the generated package.
pub struct Expr<D, S> {
    value: Value,
    fault: Fault,
    /// The field a binding's field read reads; a literal compared with it
    /// and refused names it, as a field token's comparison does.
    field: Option<OwnsFactId>,
    marker: PhantomData<fn() -> (D, S)>,
}

impl<D, S> Expr<D, S> {
    fn new(value: Value, fault: Fault) -> Self {
        Self {
            value,
            fault,
            field: None,
            marker: PhantomData,
        }
    }

    /// Build a generated scalar schema function call.
    #[doc(hidden)]
    pub fn __function(name: &str, args: impl IntoIterator<Item = (Value, Fault)>) -> Self {
        let mut fault = Fault::default();
        let mut values = Vec::new();
        for (value, input_fault) in args {
            values.push(value);
            fault = fault.and(&input_fault);
        }
        match FunctionId::new(name) {
            Ok(function) => Self::new(Value::function(function, values), fault),
            Err(error) => Self::new(placeholder(), fault.and(&Fault::of(error))),
        }
    }
}

/// Widen a scalar expression to an optional result cell.
impl<D, S> From<Expr<D, S>> for Expr<Option<D>, S> {
    fn from(expr: Expr<D, S>) -> Self {
        Self {
            field: expr.field,
            ..Self::new(expr.value, expr.fault)
        }
    }
}

impl<D, S> Clone for Expr<D, S> {
    fn clone(&self) -> Self {
        Self {
            field: self.field.clone(),
            ..Self::new(self.value.clone(), self.fault.clone())
        }
    }
}

/// A literal, or an expression of package `S`, where a value of domain `D`
/// is expected.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a value of type `{D}` of package `{S}`",
    label = "expected a `{D}`, or an expression of a `{D}` field of the same package"
)]
pub trait Arg<D, S>: sealed::Sealed {
    /// [`One`] for a literal; [`Many`] for a value read from a binding.
    type Card: Card;
    #[doc(hidden)]
    fn __value(self) -> (Value, Fault);
}

impl<D, S> sealed::Sealed for Expr<D, S> {}
impl<D, S> Arg<D, S> for Expr<D, S> {
    type Card = Many;
    fn __value(self) -> (Value, Fault) {
        (self.value, self.fault)
    }
}

// Reading an optional field changes its cell, not its operand domain.
impl<D: Scalar, S> Arg<D, S> for Expr<Option<D>, S> {
    type Card = Many;
    fn __value(self) -> (Value, Fault) {
        (self.value, self.fault)
    }
}

// Checked as construction checks it: a non-finite double is
// `wrong_scalar_domain`. A field written with it names the field.
#[doc(hidden)]
pub enum ScalarInput {
    Encoded(EncodedScalar),
    Double(f64),
}

mod scalar_sealed {
    pub trait Sealed {}
}

/// A language scalar a step literal is written in.
pub trait Scalar: scalar_sealed::Sealed + Sized {
    #[doc(hidden)]
    fn into_plan_scalar(self) -> ScalarInput;
}

macro_rules! scalars {
    ($($ty:ty),* $(,)?) => {$(
        impl scalar_sealed::Sealed for $ty {}
        impl Scalar for $ty {
            fn into_plan_scalar(self) -> ScalarInput {
                ScalarInput::Encoded(crate::__codegen::IntoEncodedScalar::into_encoded_scalar(&self))
            }
        }
    )*};
}
scalars!(
    i64,
    bool,
    CanonicalDouble,
    Decimal,
    Date,
    DateTime,
    DateTimeTz,
    Duration,
    Vec<f32>
);
impl scalar_sealed::Sealed for String {}
impl Scalar for String {
    fn into_plan_scalar(self) -> ScalarInput {
        ScalarInput::Encoded(EncodedScalar::String(self))
    }
}
impl scalar_sealed::Sealed for f64 {}
impl Scalar for f64 {
    fn into_plan_scalar(self) -> ScalarInput {
        ScalarInput::Double(self)
    }
}

fn literal(input: ScalarInput) -> (Value, Fault) {
    let root = ValidationPath::root();
    let refused = |error| map_validation_error(error, ModelValidationPhase::Input);
    let canonical = match input {
        ScalarInput::Encoded(EncodedScalar::String(value)) => CanonicalString::new(value)
            .map(CanonicalValue::String)
            .map_err(crate::Error::from_contract_diagnostic),
        ScalarInput::Encoded(value) => value.to_canonical_value(&root).map_err(refused),
        ScalarInput::Double(value) => CanonicalDouble::try_new(value)
            .and_then(|value| EncodedScalar::Double(value).to_canonical_value(&root))
            .map_err(refused),
    };
    match canonical {
        Ok(value) => (Value::literal(value), Fault::default()),
        Err(error) => (placeholder(), Fault::refused(error)),
    }
}

macro_rules! literals {
    ($($ty:ty => $domain:ty),* $(,)?) => {$(
        impl sealed::Sealed for $ty {}
        impl<S> Arg<$domain, S> for $ty {
            type Card = One;
            fn __value(self) -> (Value, Fault) {
                literal(Scalar::into_plan_scalar(self))
            }
        }
    )*};
}
literals!(i64 => i64, bool => bool, f64 => CanonicalDouble, CanonicalDouble => CanonicalDouble,
    String => String, Decimal => Decimal, Date => Date, DateTime => DateTime,
    DateTimeTz => DateTimeTz, Duration => Duration, Vec<f32> => Vec<f32>);
impl sealed::Sealed for str {}
impl<S> Arg<String, S> for &str {
    type Card = One;
    fn __value(self) -> (Value, Fault) {
        literal(Scalar::into_plan_scalar(self.to_owned()))
    }
}

/// A numeric field domain. `+`, `-`, `*`, `/` and `%` on its expressions
/// produce an optional cell of the type TypeDB answers: `/` a double, `%` of
/// two integers an integer and otherwise a double.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a numeric field type",
    label = "expected an integer, double or decimal"
)]
pub trait Numeric: sealed::Sealed {
    /// The value returned by [`sum`].
    type Summed;
    /// The value inside the `Option` returned by [`mean`] and [`median`].
    type Averaged;
    /// The domain of `%`.
    type Remainder;
}
impl Numeric for i64 {
    type Summed = i64;
    type Averaged = f64;
    type Remainder = i64;
}
impl Numeric for CanonicalDouble {
    type Summed = f64;
    type Averaged = f64;
    type Remainder = CanonicalDouble;
}
impl Numeric for Decimal {
    type Summed = Decimal;
    type Averaged = Decimal;
    type Remainder = CanonicalDouble;
}

macro_rules! arithmetic {
    ($($op:ident::$method:ident => $arith:ident, $out:ty;)*) => {$(
        impl<C, D: Numeric, S, R: Arg<D, S>> $op<R> for Expr<C, S>
        where
            Self: Col<NullableOut = Option<D>>,
        {
            type Output = Expr<Option<$out>, S>;
            fn $method(self, rhs: R) -> Self::Output {
                let (rhs, fault) = rhs.__value();
                let value = Value::arith(ArithOp::$arith, self.value, rhs);
                Expr::new(value, self.fault.and(&fault))
            }
        }
    )*};
}
arithmetic! {
    Add::add => Add, D;
    Sub::sub => Sub, D;
    Mul::mul => Mul, D;
    Div::div => Div, CanonicalDouble;
    Rem::rem => Mod, D::Remainder;
}

/// What `set` writes into a field of domain `D` and kind `W` of package
/// `S`. An optional field also accepts `None` to clear it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be written to a `{W}` field of type `{D}` of package `{S}`",
    label = "expected a `{D}`, or an expression of a `{D}` field of the same package"
)]
pub trait SetValue<D, W, S>: sealed::SetInput {
    #[doc(hidden)]
    fn __assigned(self) -> (Option<Value>, Fault);
}
impl<D, W: Settable, S, T: Arg<D, S>> SetValue<D, W, S> for T {
    fn __assigned(self) -> (Option<Value>, Fault) {
        let (value, fault) = self.__value();
        (Some(value), fault)
    }
}
impl<D, S> SetValue<D, Optional, S> for Option<std::convert::Infallible> {
    fn __assigned(self) -> (Option<Value>, Fault) {
        (None, Fault::default())
    }
}

// ---- conditions -----------------------------------------------------------

type MakeCondition = dyn Fn(&Thing) -> Condition + Send + Sync;

/// A condition on a model. Field tokens use their declaring model as
/// the scope. Bound expressions use [`Binding<M>`](Binding) for the
/// binding receiving the condition and read their original operands.
pub struct Cond<M> {
    make: Arc<MakeCondition>,
    fault: Fault,
    marker: PhantomData<fn() -> M>,
}

// A condition on a field applies to a binding of its owner or a subtype.
impl<O: Model, M: NominalUpcast<O>> From<Cond<O>> for Cond<Binding<M>> {
    fn from(condition: Cond<O>) -> Self {
        condition.with_scope()
    }
}

// A bound comparison also composes with field conditions on that model.
impl<M: Model> From<Cond<Binding<M>>> for Cond<M> {
    fn from(condition: Cond<Binding<M>>) -> Self {
        condition.with_scope()
    }
}

impl<M> Clone for Cond<M> {
    fn clone(&self) -> Self {
        Self {
            make: Arc::clone(&self.make),
            fault: self.fault.clone(),
            marker: PhantomData,
        }
    }
}

impl<M> Cond<M> {
    fn new(make: impl Fn(&Thing) -> Condition + Send + Sync + 'static, fault: Fault) -> Self {
        Self {
            make: Arc::new(make),
            fault,
            marker: PhantomData,
        }
    }

    fn with_scope<O>(self) -> Cond<O> {
        Cond {
            make: self.make,
            fault: self.fault,
            marker: PhantomData,
        }
    }

    /// Both conditions hold.
    #[must_use]
    pub fn and(self, other: impl Into<Self>) -> Self {
        let other = other.into();
        let fault = self.fault.clone().and(&other.fault);
        Cond::new(
            move |thing| Condition::all(vec![(self.make)(thing), (other.make)(thing)]),
            fault,
        )
    }

    /// At least one condition holds.
    #[must_use]
    pub fn or(self, other: impl Into<Self>) -> Self {
        let other = other.into();
        let fault = self.fault.clone().and(&other.fault);
        Cond::new(
            move |thing| Condition::any(vec![(self.make)(thing), (other.make)(thing)]),
            fault,
        )
    }
}

impl<M> std::ops::Not for Cond<M> {
    type Output = Cond<M>;
    /// The condition does not hold.
    fn not(self) -> Cond<M> {
        let fault = self.fault.clone();
        Cond::new(move |thing| (self.make)(thing).not(), fault)
    }
}

/// The right operand of a comparison with the field `owns`. A refused
/// literal names that field; an expression's own refusal keeps its path.
fn compared<D, S, V: Arg<D, S>>(value: V, owns: Option<&OwnsFactId>) -> (Value, Fault) {
    let (value, fault) = value.__value();
    (
        value,
        fault.of_field(owns.filter(|_| V::Card::LITERAL), None),
    )
}

fn compare<O: Model, A: QueryValued>(
    token: FieldToken<O, A>,
    comparator: ValueComparator,
    value: impl Arg<A::Domain, O::Schema>,
) -> Cond<O> {
    let (owns, token_fault) = owns_of(token);
    let (right, fault) = compared(value, owns.as_ref());
    let fault = token_fault.and(&fault);
    Cond::new(
        move |thing| match &owns {
            Some(owns) => thing
                .field(owns.attribute().clone())
                .compare(comparator, &right),
            None => placeholder().compare(comparator, &right),
        },
        fault,
    )
}

macro_rules! comparisons {
    ([$($bound:ident)?], $($(#[$doc:meta])* $name:ident => $op:ident),* $(,)?) => {
        impl<Owner: Model, A: QueryValued $(+ $bound)?> FieldToken<Owner, A> {$(
            $(#[$doc])*
            #[must_use]
            pub fn $name(self, value: impl Arg<A::Domain, Owner::Schema>) -> Cond<Owner> {
                compare(self, ValueComparator::$op, value)
            }
        )*}

        impl<C, D $(: $bound)?, S> Expr<C, S> where Self: Col<NullableOut = Option<D>> {$(
            $(#[$doc])*
            #[must_use]
            pub fn $name<M: Model<Schema = S>>(self, value: impl Arg<D, S>) -> Cond<Binding<M>> {
                let (right, fault) = compared(value, self.field.as_ref());
                let condition = self.value.compare(ValueComparator::$op, &right);
                Cond::new(move |_| condition.clone(), self.fault.and(&fault))
            }
        )*}
    };
}

comparisons!([],
    /// Equals `value`.
    eq => Equal,
    /// Differs from `value`.
    ne => NotEqual,
);
comparisons!([OrderedValued],
    /// Is less than `value`.
    lt => Less,
    /// Is at most `value`.
    le => LessOrEqual,
    /// Is greater than `value`.
    gt => Greater,
    /// Is at least `value`.
    ge => GreaterOrEqual,
);
comparisons!([TextValued],
    /// Contains `value`.
    contains => Contains,
    /// Starts with `value`.
    starts_with => StartsWith,
    /// Ends with `value`.
    ends_with => EndsWith,
    /// Matches the regular expression `value`.
    like => Like,
);

impl<Owner: Model, A: QueryValued> FieldToken<Owner, A> {
    /// The thing owns a value of this field; `!` for owns none.
    #[must_use]
    pub fn is_present(self) -> Cond<Owner> {
        let (owns, fault) = owns_of(self);
        Cond::new(
            move |thing| match &owns {
                Some(owns) => thing.has(owns.attribute().clone()),
                None => thing.is(placeholder_type(), false),
            },
            fault,
        )
    }

    /// Sort by this field, largest first.
    #[must_use]
    pub fn desc(self) -> SortKey<Owner> {
        SortKey {
            owns: owns_of(self),
            direction: OrderDirection::Descending,
            marker: PhantomData,
        }
    }
}

impl<Owner: Model, Players> RoleToken<Owner, Players> {
    /// This relation links `player` in the role.
    #[must_use]
    pub fn eq<P: Playing>(self, player: &Binding<P>) -> Cond<Owner>
    where
        Players: RolePlayerBinding<P::Root, P::Mode>,
    {
        let (role, fault) = role_of(self);
        let player_thing = player.thing.clone();
        Cond::new(
            move |thing| match &role {
                Some(role) => thing.links(role.clone(), &player_thing),
                None => thing.is(placeholder_type(), false),
            },
            fault.and(&player.fault),
        )
    }

    /// The player's condition that `relation` links it in the role: state
    /// it on the player's binding, as
    /// `participant.where_(NetworkLink::PARTICIPANT.of(&linked))`, to
    /// collect a relation's players.
    #[must_use]
    pub fn of<R: NominalUpcast<Owner>, P: Playing>(self, relation: &Binding<R>) -> Cond<Binding<P>>
    where
        Players: RolePlayerBinding<P::Root, P::Mode>,
    {
        let (role, fault) = role_of(self);
        let relation_thing = relation.thing.clone();
        Cond::new(
            move |player| match &role {
                Some(role) => relation_thing.links(role.clone(), player),
                None => relation_thing.is(placeholder_type(), false),
            },
            fault.and(&relation.fault),
        )
    }
}

/// `target` is reachable from `source` in `depth` hops of the relation
/// that declares both roles, each hop from its `from` player to its `to`
/// player: TypeQL's disjunction of hop chains, one branch per length.
/// State it on `target`, as `target.where_(reachable(..))`. The core
/// refuses a reversed range (`query_plan_reachable_bounds`) and a depth
/// past its ceiling (`query_plan_reachable_depth`).
#[must_use]
pub fn reachable<A: Playing, B: Playing, R: Model, PA, PB>(
    source: &Binding<A>,
    target: &Binding<B>,
    from: RoleToken<R, PA>,
    to: RoleToken<R, PB>,
    depth: std::ops::RangeInclusive<u8>,
) -> Cond<Binding<B>>
where
    PA: RolePlayerBinding<A::Root, A::Mode>,
    PB: RolePlayerBinding<B::Root, B::Mode>,
    A::Schema: OfSchema<R::Schema>,
    B::Schema: OfSchema<R::Schema>,
{
    let (relation, relation_fault) = type_of::<R>();
    let (from, from_fault) = role_of(from);
    let (to, to_fault) = role_of(to);
    let (source_thing, target_thing) = (source.thing.clone(), target.thing.clone());
    Cond::new(
        move |_| match (&from, &to) {
            (Some(from), Some(to)) => Condition::reachable(
                &source_thing,
                &target_thing,
                relation.clone(),
                from.clone(),
                to.clone(),
                depth.clone(),
            ),
            _ => target_thing.is(placeholder_type(), false),
        },
        relation_fault
            .and(&from_fault)
            .and(&to_fault)
            .and(&source.fault)
            .and(&target.fault),
    )
}

/// One sort key on a binding's field.
pub struct SortKey<M> {
    owns: (Option<OwnsFactId>, Fault),
    direction: OrderDirection,
    marker: PhantomData<fn() -> M>,
}

impl<M: Model, A: QueryValued> From<FieldToken<M, A>> for SortKey<M> {
    fn from(token: FieldToken<M, A>) -> Self {
        SortKey {
            owns: owns_of(token),
            direction: OrderDirection::Ascending,
            marker: PhantomData,
        }
    }
}

/// Sort keys: one key, or a tuple of up to four, the first sorting first.
pub trait SortKeys<M> {
    #[doc(hidden)]
    fn __keys(self) -> Vec<SortKey<M>>;
}
impl<M, K: Into<SortKey<M>>> SortKeys<M> for K {
    fn __keys(self) -> Vec<SortKey<M>> {
        vec![self.into()]
    }
}
macro_rules! sort_keys {
    ($($k:ident $i:tt),+) => {
        impl<M, $($k: Into<SortKey<M>>),+> SortKeys<M> for ($($k,)+) {
            fn __keys(self) -> Vec<SortKey<M>> { vec![$(self.$i.into()),+] }
        }
    };
}
sort_keys!(A 0, B 1);
sort_keys!(A 0, B 1, C 2);
sort_keys!(A 0, B 1, C 2, D 3);

// ---- bindings -------------------------------------------------------------

/// A role input to an insert or put. Generated models supply their
/// key match. An explicit binding retains exactly its own conditions.
pub trait WritePlayer<P: Playing> {
    #[doc(hidden)]
    fn __binding(&self) -> Binding<P>;
}

impl<P: Playing> WritePlayer<P> for Binding<P> {
    fn __binding(&self) -> Binding<P> {
        self.clone()
    }
}

/// A TypeQL variable of model `M`, one per answer row.
pub struct Binding<M> {
    thing: Thing,
    fault: Fault,
    marker: PhantomData<fn() -> M>,
}

impl<M> Clone for Binding<M> {
    fn clone(&self) -> Self {
        Self {
            thing: self.thing.clone(),
            fault: self.fault.clone(),
            marker: PhantomData,
        }
    }
}

impl<M> Binding<M> {
    fn from_thing(thing: Thing, fault: Fault) -> Self {
        Self {
            thing,
            fault,
            marker: PhantomData,
        }
    }
}

impl<M: Playing> Binding<M> {
    /// A generated reference may have only an IID. Carry the refusal to
    /// plan construction even if that IID would identify a player.
    #[doc(hidden)]
    #[must_use]
    pub fn __missing_player_key() -> Self {
        let (type_id, fault) = type_of::<M>();
        let reason = type_bridge_orm::projected_model::player_key_required(&type_id);
        let fault = fault.and(&Fault::refused(crate::Error::from_sdk(reason)));
        Self::from_thing(Thing::exact(type_id), fault)
    }

    /// The thing whose key field `key` equals the literal `value`;
    /// generated `get`. It answers rows like any read: none or one, as
    /// TypeDB answers; `one()` or `first()` narrows. A key read from
    /// another binding is a join, which may match several:
    /// `where_(KEY.eq(..))`.
    #[doc(hidden)]
    pub fn __get<A: QueryValued>(
        key: FieldToken<M::Root, A>,
        value: impl Arg<A::Domain, M::Schema, Card = One>,
    ) -> Self {
        Self::lookup(key, value, true)
    }

    #[doc(hidden)]
    pub fn __get_exact<A: QueryValued>(
        key: FieldToken<M::Root, A>,
        value: impl Arg<A::Domain, M::Schema, Card = One>,
    ) -> Self {
        Self::lookup(key, value, false)
    }

    fn lookup<A: QueryValued>(
        key: FieldToken<M::Root, A>,
        value: impl Arg<A::Domain, M::Schema, Card = One>,
        subtypes: bool,
    ) -> Self {
        let (type_id, fault) = type_of::<M>();
        let (owns, token_fault) = owns_of(key);
        let (value, value_fault) = value.__value();
        let fault = fault
            .and(&token_fault)
            .and(&value_fault.of_field(owns.as_ref(), None));
        let thing = match owns {
            Some(owns) if subtypes => Thing::get(type_id, owns.attribute().clone(), value),
            Some(owns) => Thing::get_exact(type_id, owns.attribute().clone(), value),
            None => Thing::exact(type_id),
        };
        Self::from_thing(thing, fault)
    }
}

impl<M: Model> Binding<M> {
    /// Every thing of `M` or a subtype.
    #[doc(hidden)]
    #[must_use]
    pub fn __all() -> Self {
        let (type_id, fault) = type_of::<M>();
        Self::from_thing(Thing::subtypes(type_id), fault)
    }
}

impl<M: ThingModel> Binding<M> {
    /// Every thing of exactly `M`.
    #[doc(hidden)]
    #[must_use]
    pub fn __exact() -> Self {
        let (type_id, fault) = type_of::<M>();
        Self::from_thing(Thing::exact(type_id), fault)
    }
}

impl<M: Model> Binding<M> {
    /// Test whether this binding is a `T` or a subtype (TypeQL `isa`).
    #[must_use]
    pub fn is<T: ThingModel<Schema = M::Schema>>(&self) -> Cond<Self> {
        self.type_test::<T>(true)
    }

    /// Test whether this binding is exactly a `T` (TypeQL `isa!`).
    #[must_use]
    pub fn is_exact<T: ThingModel<Schema = M::Schema>>(&self) -> Cond<Self> {
        self.type_test::<T>(false)
    }

    fn type_test<T: ThingModel<Schema = M::Schema>>(&self, subtypes: bool) -> Cond<Self> {
        let (type_id, fault) = type_of::<T>();
        let thing = self.thing.clone();
        Cond::new(
            move |_| thing.is(type_id.clone(), subtypes),
            self.fault.clone().and(&fault),
        )
    }

    /// The same binding, also satisfying `condition`.
    #[must_use]
    pub fn where_<O>(self, condition: Cond<O>) -> Self
    where
        Cond<O>: Into<Cond<Binding<M>>>,
    {
        let condition = condition.into();
        let thing = self.thing.and((condition.make)(&self.thing));
        Self::from_thing(thing, self.fault.and(&condition.fault))
    }

    /// Keep the thing with this provider IID among the binding's matches.
    #[must_use]
    pub fn where_iid(self, iid: &crate::Iid) -> Self {
        let (value, fault) = literal(iid.to_string().into_plan_scalar());
        let condition = self.thing.iid().compare(ValueComparator::Equal, &value);
        Self::from_thing(self.thing.and(condition), self.fault.and(&fault))
    }

    /// Keep the things with these provider IIDs among the binding's
    /// matches, as TypeQL's `{ $x iid A; } or { $x iid B; }`; one IID is
    /// [`Self::where_iid`]. An empty set matches nothing: the statement
    /// answers no rows and is not sent.
    #[must_use]
    pub fn where_iids<'a>(self, iids: impl IntoIterator<Item = &'a crate::Iid>) -> Self {
        let mut fault = self.fault.clone();
        let pins = iids
            .into_iter()
            .map(|iid| {
                let (value, value_fault) = literal(iid.to_string().into_plan_scalar());
                fault = fault.clone().and(&value_fault);
                self.thing.iid().compare(ValueComparator::Equal, &value)
            })
            .collect();
        Self::from_thing(self.thing.and(Condition::any(pins)), fault)
    }

    /// This binding as a generated schema function's thing argument.
    #[doc(hidden)]
    pub fn __function_argument(&self) -> (Value, Fault) {
        (Value::thing(&self.thing), self.fault.clone())
    }

    /// This binding's value of `field`; generated field accessors.
    #[doc(hidden)]
    pub fn __field<O: Model, A: QueryValued>(
        &self,
        field: FieldToken<O, A>,
    ) -> Expr<A::Domain, M::Schema>
    where
        M: NominalUpcast<O>,
    {
        let (owns, fault) = owns_of(field);
        let value = match &owns {
            Some(owns) => self.thing.field(owns.attribute().clone()),
            None => placeholder(),
        };
        Expr {
            field: owns,
            ..Expr::new(value, self.fault.clone().and(&fault))
        }
    }

    /// Write `field` on every matched thing; the plan answers the models
    /// it wrote. Pass `None` to clear an optional field.
    pub fn set<O: Model, A: QueryValued + FieldKind<O>>(
        &self,
        field: FieldToken<O, A>,
        value: impl SetValue<A::Domain, A::Kind, M::Schema>,
    ) -> Set<M>
    where
        M: NominalUpcast<O>,
        A::Kind: Settable,
    {
        Set {
            thing: self.thing.clone(),
            fields: Vec::new(),
            clears: Vec::new(),
            fault: self.fault.clone(),
            marker: PhantomData,
        }
        .set(field, value)
    }

    /// Delete every matched thing; the plan answers the deleted models.
    #[must_use]
    pub fn delete(&self) -> Rows<M, Write, M::Schema> {
        Rows::new(self.thing.delete(), self.fault.clone())
    }

    /// Link `player` in `role` on every matched relation; the plan
    /// answers the relations it wrote.
    #[must_use]
    pub fn link<O: Model, Players, P: Playing>(
        &self,
        role: RoleToken<O, Players>,
        player: &Binding<P>,
    ) -> Rows<M, Write, M::Schema>
    where
        M: NominalUpcast<O>,
        Players: RolePlayerBinding<P::Root, P::Mode>,
    {
        self.edge(role, player, false)
    }

    /// Unlink `player` from `role` on every matched relation; the plan
    /// answers the relations it wrote.
    #[must_use]
    pub fn unlink<O: Model, Players, P: Playing>(
        &self,
        role: RoleToken<O, Players>,
        player: &Binding<P>,
    ) -> Rows<M, Write, M::Schema>
    where
        M: NominalUpcast<O>,
        Players: RolePlayerBinding<P::Root, P::Mode>,
    {
        self.edge(role, player, true)
    }

    fn edge<O: Model, Players, P>(
        &self,
        role: RoleToken<O, Players>,
        player: &Binding<P>,
        unlink: bool,
    ) -> Rows<M, Write, M::Schema> {
        let (role, fault) = role_of(role);
        let fault = self.fault.clone().and(&fault).and(&player.fault);
        let step = self.thing.step();
        let step = match role {
            Some(role) => step.link(&self.thing, role, &player.thing, unlink),
            None => step,
        };
        Rows::new(step, fault)
    }

    /// Order the rows by `keys`.
    #[must_use]
    pub fn sort<O: Model>(self, keys: impl SortKeys<O>) -> Rows<M, Read, M::Schema>
    where
        M: NominalUpcast<O>,
    {
        let mut fault = self.fault.clone();
        let terms = keys
            .__keys()
            .into_iter()
            .map(|key| {
                let (owns, key_fault) = key.owns;
                fault = fault.clone().and(&key_fault);
                let value = owns.map_or_else(placeholder, |owns| {
                    self.thing.field(owns.attribute().clone())
                });
                (value, key.direction)
            })
            .collect();
        Rows::new(self.thing.step().sort(terms), fault)
    }

    /// Reduce the matched rows to one row of values.
    #[must_use]
    pub fn reduce<R: Reduce<M>>(self, reducers: R) -> Plan<R::Out, Read, M::Schema> {
        let (reducers, fault) = reducers.__reducers(&self.thing);
        Plan::new(
            self.thing.step().reduce(vec![], reducers),
            self.fault.and(&fault),
        )
    }

    /// Group the matched rows by `key`, a field token, a binding or a tuple
    /// of them, and reduce each group to one row.
    #[must_use]
    pub fn group_by<G: GroupKey<M>>(self, key: G) -> Grouped<M, G::Key> {
        let mut fault = self.fault.clone();
        let keys = key.__keys(&self.thing, &mut fault);
        Grouped {
            keys,
            fault,
            thing: self.thing,
            marker: PhantomData,
        }
    }
}

/// The key of [`Binding::group_by`]: one field token of `M`, answering
/// its value; a binding, grouping by its things (TypeQL's `groupby $p`)
/// and answering its model; or a tuple of two or three of them.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a group key of `{M}`",
    label = "expected a field token of the binding's model, a binding, or a tuple of them"
)]
pub trait GroupKey<M> {
    /// The key's value in each group's row.
    type Key;
    #[doc(hidden)]
    fn __keys(self, thing: &Thing, fault: &mut Fault) -> Vec<Value>;
}
impl<M: NominalUpcast<O>, O: Model, A: QueryValued> GroupKey<M> for FieldToken<O, A> {
    type Key = A::Domain;
    fn __keys(self, thing: &Thing, fault: &mut Fault) -> Vec<Value> {
        let (value, field_fault) = field_of(thing, self);
        *fault = fault.clone().and(&field_fault);
        vec![value]
    }
}
impl<M: Model, P: Model> GroupKey<M> for &Binding<P>
where
    P::Schema: OfSchema<M::Schema>,
{
    type Key = P;
    fn __keys(self, _: &Thing, fault: &mut Fault) -> Vec<Value> {
        *fault = fault.clone().and(&self.fault);
        vec![Value::thing(&self.thing)]
    }
}
macro_rules! group_keys {
    ($($k:ident $i:tt),+) => {
        impl<M, $($k: GroupKey<M>),+> GroupKey<M> for ($($k,)+) {
            type Key = ($($k::Key,)+);
            fn __keys(self, thing: &Thing, fault: &mut Fault) -> Vec<Value> {
                let mut keys = Vec::new();
                $(keys.extend(self.$i.__keys(thing, fault));)+
                keys
            }
        }
    };
}
group_keys!(A 0, B 1);
group_keys!(A 0, B 1, C 2);

/// Rows of `M` grouped by a key of type `D`; finish with
/// [`Grouped::reduce`].
pub struct Grouped<M, D> {
    thing: Thing,
    keys: Vec<Value>,
    fault: Fault,
    marker: PhantomData<fn() -> (M, D)>,
}

impl<M: Model, D> Grouped<M, D> {
    /// One row per group: its key and its reduced values. The plan's
    /// result: it neither narrows nor precedes another step.
    #[must_use]
    #[allow(clippy::type_complexity)]
    pub fn reduce<R: Reduce<M>>(self, reducers: R) -> Plan<Vec<(D, R::Out)>, Read, M::Schema> {
        let (reducers, fault) = reducers.__reducers(&self.thing);
        Plan::new(
            self.thing.step().reduce(self.keys, reducers),
            self.fault.and(&fault),
        )
    }
}

// ---- steps ----------------------------------------------------------------

/// Anything that can stand in [`plan`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a step",
    label = "not a step",
    note = "steps are bindings, `set`, `delete`, inserts, `select(..)` and nested `plan(..)`"
)]
pub trait Stage: sealed::Sealed {
    /// The generated package of the models the step mentions.
    type Schema: crate::schema::Schema;
    /// [`Read`] or [`Write`]: a [`plan`] reads only if every step reads.
    type Kind;
    #[doc(hidden)]
    fn __step(&self) -> (Step, Fault);
}

/// A step with rows that another step may follow, or that narrows.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot end a plan",
    label = "the last step decides the result and must yield rows",
    note = "end with a binding, a write step, `select(..)` or a grouped reduction; narrow with `.first()` after `plan(..)`"
)]
pub trait RowStage: Stage + Sized {
    /// One row of the result.
    type Row;

    /// At most one row.
    #[must_use]
    fn first(self) -> Plan<Option<Self::Row>, Self::Kind, Self::Schema> {
        let (step, fault) = self.__step();
        Plan::new(step.first(), fault)
    }

    /// Exactly one row; anything else is refused when the plan runs.
    #[must_use]
    fn one(self) -> Plan<Self::Row, Self::Kind, Self::Schema> {
        let (step, fault) = self.__step();
        Plan::new(step.one(), fault)
    }

    /// The number of result rows after the plan's final window.
    #[must_use]
    fn count(self) -> Plan<u64, Self::Kind, Self::Schema> {
        let (step, fault) = self.__step();
        Plan::new(step.count(), fault)
    }

    /// Whether a read matches any row.
    #[must_use]
    fn exists(self) -> Plan<bool, Read, Self::Schema>
    where
        Self: RowStage<Kind = Read>,
    {
        let (step, fault) = self.__step();
        Plan::new(step.exists(), fault)
    }

    /// Keep at most `rows` rows.
    #[must_use]
    fn limit(self, rows: u64) -> Rows<Self::Row, Self::Kind, Self::Schema> {
        let (step, fault) = self.__step();
        Rows::new(step.limit(rows), fault)
    }

    /// Keep one row per combination of handles currently in scope.
    #[must_use]
    fn distinct(self) -> Rows<Self::Row, Self::Kind, Self::Schema> {
        let (step, fault) = self.__step();
        Rows::new(step.distinct(), fault)
    }

    /// Skip `rows` rows.
    #[must_use]
    fn offset(self, rows: u64) -> Rows<Self::Row, Self::Kind, Self::Schema> {
        let (step, fault) = self.__step();
        Rows::new(step.offset(rows), fault)
    }
}

impl<M: Model> Stage for Binding<M> {
    type Schema = M::Schema;
    type Kind = Read;
    fn __step(&self) -> (Step, Fault) {
        (self.thing.step(), self.fault.clone())
    }
}
impl<M: Model> RowStage for Binding<M> {
    type Row = M;
}

/// Rows of `R` from a plan of kind `K` and package `S`.
pub struct Rows<R, K, S> {
    step: Step,
    fault: Fault,
    #[allow(clippy::type_complexity)]
    marker: PhantomData<fn() -> (R, K, S)>,
}

impl<R, K, S> Rows<R, K, S> {
    fn new(step: Step, fault: Fault) -> Self {
        Self {
            step,
            fault,
            marker: PhantomData,
        }
    }
}

impl<R, K, S> Rows<R, K, S> {
    /// Order the rows by `terms`: values of any binding in the plan, such
    /// as `l.identifier()` and `r.identifier().desc()` for the pairs of
    /// [`cross`]. The first term sorts first.
    #[must_use]
    pub fn sort(self, terms: impl SortTerms<S>) -> Self {
        let (step, fault) = sorted(self.step, self.fault, terms);
        Self::new(step, fault)
    }
}

fn sorted<S>(step: Step, mut fault: Fault, terms: impl SortTerms<S>) -> (Step, Fault) {
    let mut keys = Vec::new();
    for term in terms.__terms() {
        fault = fault.and(&term.fault);
        keys.push((term.value, term.direction));
    }
    (step.sort(keys), fault)
}

/// One sort term of [`Rows::sort`]: a value, ascending, or its
/// [`Expr::desc`].
pub struct SortTerm<S> {
    value: Value,
    fault: Fault,
    direction: OrderDirection,
    marker: PhantomData<fn() -> S>,
}

impl<D, S> From<Expr<D, S>> for SortTerm<S> {
    fn from(expr: Expr<D, S>) -> Self {
        SortTerm {
            value: expr.value,
            fault: expr.fault,
            direction: OrderDirection::Ascending,
            marker: PhantomData,
        }
    }
}

impl<D, S> Expr<D, S> {
    /// Sort by this value, largest first.
    #[must_use]
    pub fn desc(self) -> SortTerm<S> {
        SortTerm {
            direction: OrderDirection::Descending,
            ..self.into()
        }
    }
}

/// Sort terms: one term, or a tuple of up to four, the first sorting first.
pub trait SortTerms<S> {
    #[doc(hidden)]
    fn __terms(self) -> Vec<SortTerm<S>>;
}
impl<S, T: Into<SortTerm<S>>> SortTerms<S> for T {
    fn __terms(self) -> Vec<SortTerm<S>> {
        vec![self.into()]
    }
}
macro_rules! sort_terms {
    ($($t:ident $i:tt),+) => {
        impl<S, $($t: Into<SortTerm<S>>),+> SortTerms<S> for ($($t,)+) {
            fn __terms(self) -> Vec<SortTerm<S>> { vec![$(self.$i.into()),+] }
        }
    };
}
sort_terms!(A 0, B 1);
sort_terms!(A 0, B 1, C 2);
sort_terms!(A 0, B 1, C 2, D 3);

impl<R, K, S> Clone for Rows<R, K, S> {
    fn clone(&self) -> Self {
        Self::new(self.step.clone(), self.fault.clone())
    }
}

impl<R, K, S: crate::schema::Schema> Stage for Rows<R, K, S> {
    type Schema = S;
    type Kind = K;
    fn __step(&self) -> (Step, Fault) {
        (self.step.clone(), self.fault.clone())
    }
}
impl<R, K, S: crate::schema::Schema> RowStage for Rows<R, K, S> {
    type Row = R;
}

/// A finished plan that answers `T`. A grouped reduction can end [`plan`].
pub struct Plan<T, K, S> {
    step: Step,
    fault: Fault,
    #[allow(clippy::type_complexity)]
    marker: PhantomData<fn() -> (T, K, S)>,
}

impl<T, K, S> Plan<T, K, S> {
    fn new(step: Step, fault: Fault) -> Self {
        Self {
            step,
            fault,
            marker: PhantomData,
        }
    }
}

impl<M: ThingModel, S> Plan<Vec<M>, Write, S> {
    /// The number of rows an `insert_many` or `put_many` writes, read
    /// back as nothing else: each of its statements ends in `reduce $n =
    /// count;`, and their counts add up.
    #[must_use]
    pub fn count(self) -> Plan<u64, Write, S> {
        Plan::new(self.step.count(), self.fault)
    }
}

impl<T, K, S> Clone for Plan<T, K, S> {
    fn clone(&self) -> Self {
        Self::new(self.step.clone(), self.fault.clone())
    }
}

/// The columns of a selection. A following step only sees the selected handles.
pub struct Selected<R, K, S> {
    step: Step,
    fault: Fault,
    #[allow(clippy::type_complexity)]
    marker: PhantomData<fn() -> (R, K, S)>,
}

impl<R, K, S> Selected<R, K, S> {
    fn new(step: Step, fault: Fault) -> Self {
        Self {
            step,
            fault,
            marker: PhantomData,
        }
    }

    /// Keep at most `rows` rows.
    #[must_use]
    pub fn limit(self, rows: u64) -> Self {
        Self::new(self.step.limit(rows), self.fault)
    }

    /// Order selected rows by values in scope, including optional fields.
    #[must_use]
    pub fn sort(self, terms: impl SortTerms<S>) -> Self {
        let (step, fault) = sorted(self.step, self.fault, terms);
        Self::new(step, fault)
    }

    /// Keep one row for each distinct combination of selected handles.
    #[must_use]
    pub fn distinct(self) -> Self {
        Self::new(self.step.distinct(), self.fault)
    }

    /// Skip `rows` rows.
    #[must_use]
    pub fn offset(self, rows: u64) -> Self {
        Self::new(self.step.offset(rows), self.fault)
    }

    /// At most one row.
    #[must_use]
    pub fn first(self) -> Plan<Option<R>, K, S>
    where
        K: AllowedIn<Write>,
    {
        Plan::new(self.step.first(), self.fault)
    }

    /// Exactly one row; anything else is refused when the plan runs.
    #[must_use]
    pub fn one(self) -> Plan<R, K, S>
    where
        K: AllowedIn<Write>,
    {
        Plan::new(self.step.one(), self.fault)
    }

    /// The number of selected rows after the final window, counted by
    /// TypeDB without fetching a column; after a write, reads nothing back.
    #[must_use]
    pub fn count(self) -> Plan<u64, K, S>
    where
        K: AllowedIn<Write>,
    {
        Plan::new(self.step.count(), self.fault)
    }
}

impl<R, S> Selected<R, Read, S> {
    /// Whether a read selects any row.
    #[must_use]
    pub fn exists(self) -> Plan<bool, Read, S> {
        Plan::new(self.step.exists(), self.fault)
    }
}

impl<R, K, S: crate::schema::Schema> Stage for Selected<R, K, S> {
    type Schema = S;
    type Kind = K;
    fn __step(&self) -> (Step, Fault) {
        (self.step.clone(), self.fault.clone())
    }
}

impl<R, K, S> Clone for Selected<R, K, S> {
    fn clone(&self) -> Self {
        Self::new(self.step.clone(), self.fault.clone())
    }
}

/// A chain of assignments to one binding. Clears follow the value updates.
pub struct Set<M> {
    thing: Thing,
    fields: Vec<(OwnsFactId, Value)>,
    clears: Vec<OwnsFactId>,
    fault: Fault,
    marker: PhantomData<fn() -> M>,
}

impl<M> Clone for Set<M> {
    fn clone(&self) -> Self {
        Self {
            thing: self.thing.clone(),
            fields: self.fields.clone(),
            clears: self.clears.clone(),
            fault: self.fault.clone(),
            marker: PhantomData,
        }
    }
}

impl<M: Model> Set<M> {
    /// Also write or clear `field` in the same statement.
    #[must_use]
    pub fn set<O: Model, A: QueryValued + FieldKind<O>>(
        mut self,
        field: FieldToken<O, A>,
        value: impl SetValue<A::Domain, A::Kind, M::Schema>,
    ) -> Self
    where
        M: NominalUpcast<O>,
        A::Kind: Settable,
    {
        let (owns, token_fault) = owns_of(field);
        let (value, value_fault) = value.__assigned();
        self.fault = self
            .fault
            .and(&token_fault)
            .and(&value_fault.of_field(owns.as_ref(), Some(&self.thing)));
        if let Some(owns) = owns {
            match value {
                Some(value) => self.fields.push((owns, value)),
                None => self.clears.push(owns),
            }
        }
        self
    }
}

impl<M: Model> Stage for Set<M> {
    type Schema = M::Schema;
    type Kind = Write;
    fn __step(&self) -> (Step, Fault) {
        let mut step = self.thing.step();
        if !self.fields.is_empty() {
            step = step.set(&self.thing, self.fields.clone());
        }
        if !self.clears.is_empty() {
            step = step.unset(&self.thing, self.clears.clone());
        }
        (step, self.fault.clone())
    }
}
impl<M: Model> RowStage for Set<M> {
    type Row = M;
}

/// An insert, TypeQL `insert`.
#[derive(Debug)]
pub struct New;
/// Match the requested model and its subtypes before inserting (TypeQL `put ... isa`).
#[derive(Debug)]
pub struct Put;
/// Match exactly the requested model before inserting (TypeQL `put ... isa!`).
#[derive(Debug)]
pub struct PutExact;

#[doc(hidden)]
pub use type_bridge_contract::query_plan::Creation;

/// The verb of an [`Insert`] determines which model types it can return.
pub trait Verb: sealed::Sealed {
    #[doc(hidden)]
    const MODE: Creation;
    /// The family for a plain put, the named type for an exact put or insert.
    type Row<M: SubtypeRootModel>;
}
impl sealed::Sealed for New {}
impl sealed::Sealed for Put {}
impl sealed::Sealed for PutExact {}
impl Verb for New {
    const MODE: Creation = Creation::Insert;
    type Row<M: SubtypeRootModel> = M;
}
impl Verb for Put {
    const MODE: Creation = Creation::Put;
    type Row<M: SubtypeRootModel> = M::Subtypes;
}
impl Verb for PutExact {
    const MODE: Creation = Creation::PutExact;
    type Row<M: SubtypeRootModel> = M;
}

/// A required member a named insert has not set yet.
#[derive(Debug)]
pub struct Unset;
/// A required member a named insert has set.
#[derive(Debug)]
pub struct IsSet;

/// Every required member of an insert is set: the state of a named insert
/// is a list `(R0, (R1, (.., ())))` of [`IsSet`].
#[diagnostic::on_unimplemented(
    message = "the insert does not set every required member",
    label = "each `Unset` in `{Self}` is a required member still to set",
    note = "an insert is a step, a column and a plan once its required members are set"
)]
pub trait Complete: sealed::Sealed {}
impl Complete for () {}
impl<T: Complete> Complete for (IsSet, T) {}

/// An insert of `M`, answering the models it writes, one per row. `C` is
/// [`One`] while its fields are literals (a bulk insert takes those);
/// `V` is [`New`], [`Put`] or [`PutExact`]; `R` is the required members a named insert
/// has set ([`Complete`]). Generated traits add a setter per field and
/// role.
pub struct Insert<M, C = One, V = New, R = ()> {
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
    created: (Step, Thing),
    fault: Fault,
    /// Required list fields that still need a value when the insert is explained or staged.
    missing: Vec<(&'static str, &'static str)>,
    #[allow(clippy::type_complexity)]
    marker: PhantomData<fn() -> (M, C, V, R)>,
}

impl<M, C, V, R> Clone for Insert<M, C, V, R> {
    fn clone(&self) -> Self {
        Self {
            fields: self.fields.clone(),
            players: self.players.clone(),
            created: self.created.clone(),
            fault: self.fault.clone(),
            missing: self.missing.clone(),
            marker: PhantomData,
        }
    }
}

impl<M, C, V, R> Insert<M, C, V, R> {
    /// The same insert in another required-member state; generated named
    /// constructors and setters.
    #[doc(hidden)]
    #[must_use]
    pub fn __state<R2>(self) -> Insert<M, C, V, R2> {
        Insert {
            fields: self.fields,
            players: self.players,
            created: self.created,
            fault: self.fault,
            missing: self.missing,
            marker: PhantomData,
        }
    }

    /// The value's fault, or the first required list with no values.
    fn fault(&self) -> Fault {
        match self.missing.first() {
            Some((_, path)) => {
                let mut diagnostic = Diagnostic::new(
                    ErrorCode::MISSING_REQUIRED_FIELD,
                    format!("the insert does not set its required field `{path}`"),
                );
                for name in path.split('.') {
                    diagnostic = diagnostic.at(
                        type_bridge_contract::diagnostic::DiagnosticPathSegment::Identifier(
                            name.to_owned(),
                        ),
                    );
                }
                self.fault.clone().and(&Fault::of(diagnostic))
            }
            None => self.fault.clone(),
        }
    }
}

impl<M: ThingModel, V: Verb> Insert<M, One, V> {
    /// An insert with no values yet; generated `insert` and `put`.
    #[doc(hidden)]
    #[must_use]
    pub fn __new() -> Self {
        let (_, fault) = type_of::<M>();
        Self::build(Vec::new(), Vec::new(), fault, Vec::new())
    }

    /// An insert of every field a create value holds; generated
    /// `insert_from` and `put_from`. It writes what the named setters
    /// would write.
    #[doc(hidden)]
    #[must_use]
    pub fn __from_create(value: impl crate::IntoCreate<M>) -> Self {
        let (_, mut fault) = type_of::<M>();
        let row = match value.__row() {
            Ok(row) => row,
            Err(error) => {
                fault = fault.and(&Fault::refused(error));
                core_steps::Row::default()
            }
        };
        Self::build(row.fields, row.players, fault, Vec::new())
    }

    /// Register required list fields by identity JSON and path
    /// (`entity:person.person:tag`).
    /// Explaining or staging the insert checks that each received a value.
    #[doc(hidden)]
    #[must_use]
    pub fn __requires(mut self, members: &[(&'static str, &'static str)]) -> Self {
        self.missing = members.to_vec();
        self
    }
}

impl<M: SubtypeRootModel, V: Verb, R: Complete> Insert<M, One, V, R> {
    /// Build a standalone bulk write from the generated constructor's literal rows.
    #[doc(hidden)]
    pub fn __many(rows: impl IntoIterator<Item = Self>) -> Plan<Vec<V::Row<M>>, Write, M::Schema> {
        let (type_id, mut fault) = type_of::<M>();
        let mut many = Vec::new();
        for row in rows {
            fault = fault.and(&row.fault);
            many.push(core_steps::Row {
                fields: row.fields,
                players: row.players,
            });
        }
        let create = match V::MODE {
            Creation::Insert => core_steps::insert_many,
            Creation::Put => core_steps::put_many,
            Creation::PutExact => core_steps::put_exact_many,
        };
        Plan::new(create(type_id, many), fault)
    }
}

impl<M: ThingModel, C, V: Verb, R> Insert<M, C, V, R> {
    fn build(
        mut fields: Vec<(OwnsFactId, Value)>,
        mut players: Vec<(RoleId, Thing)>,
        fault: Fault,
        missing: Vec<(&'static str, &'static str)>,
    ) -> Self {
        // The model's field and role order, not the setters' call order,
        // so one statement has one plan in every SDK. The sorts are
        // stable: a multi-valued field keeps its values' order, a role with
        // several players its players' order.
        fields.sort_by(|(left, _), (right, _)| left.attribute().cmp(right.attribute()));
        players.sort_by(|(left, _), (right, _)| left.cmp(right));
        // The created thing is fixed per value, so `select((&order, ..))`
        // names the thing this insert creates.
        let (type_id, _) = type_of::<M>();
        let create = match V::MODE {
            Creation::Insert => core_steps::insert,
            Creation::Put => core_steps::put,
            Creation::PutExact => core_steps::put_exact,
        };
        let created = create(type_id, fields.clone(), players.clone());
        Self {
            fields,
            players,
            created,
            fault,
            missing,
            marker: PhantomData,
        }
    }

    /// Also write `field`; generated setters of single-valued fields.
    #[doc(hidden)]
    pub fn __field<O: Model, A: QueryValued, X: Arg<A::Domain, M::Schema>>(
        mut self,
        field: FieldToken<O, A>,
        value: X,
    ) -> Insert<M, <C as Card>::Join<X::Card>, V, R>
    where
        C: Card,
        M: NominalUpcast<O>,
    {
        let identity = field.evidence_json().0;
        let (owns, token_fault) = owns_of(field);
        let (value, value_fault) = value.__value();
        let fault = self
            .fault
            .and(&token_fault)
            .and(&value_fault.of_field(owns.as_ref(), Some(&self.created.1)));
        if let Some(owns) = owns {
            self.fields.push((owns, value));
        }
        self.missing.retain(|(member, _)| *member != identity);
        Insert::build(self.fields, self.players, fault, self.missing)
    }

    /// Also write each of `values` to the multi-valued `field`; generated
    /// setters of multi-valued fields. A required field stays missing until
    /// it has a value.
    #[doc(hidden)]
    pub fn __fields<O: Model, A: QueryValued, X: Arg<A::Domain, M::Schema>>(
        mut self,
        field: FieldToken<O, A>,
        values: impl IntoIterator<Item = X>,
    ) -> Insert<M, <C as Card>::Join<X::Card>, V, R>
    where
        C: Card,
        M: NominalUpcast<O>,
    {
        let identity = field.evidence_json().0;
        let (owns, token_fault) = owns_of(field);
        let mut fault = self.fault.and(&token_fault);
        let mut written = false;
        for value in values {
            let (value, value_fault) = value.__value();
            fault = fault.and(&value_fault.of_field(owns.as_ref(), Some(&self.created.1)));
            if let Some(owns) = &owns {
                self.fields.push((owns.clone(), value));
            }
            written = true;
        }
        if written {
            self.missing.retain(|(member, _)| *member != identity);
        }
        Insert::build(self.fields, self.players, fault, self.missing)
    }

    /// Also link `player` in `role`; generated role setters. A role with
    /// several players takes one per call. A player keeps the insert's
    /// [`Card`]: a bulk insert's rows take players as the single insert
    /// does.
    #[doc(hidden)]
    pub fn __player<O: Model, Players, P: Playing>(
        mut self,
        role: RoleToken<O, Players>,
        player: &impl WritePlayer<P>,
    ) -> Insert<M, C, V, R>
    where
        Players: RoleWritePlayer<P::Root, P::Mode>,
    {
        let identity = role.role_json();
        let (role, role_fault) = role_of(role);
        let player = player.__binding();
        let fault = self.fault.and(&role_fault).and(&player.fault);
        if let Some(role) = role {
            self.players.push((role, player.thing));
        }
        self.missing.retain(|(member, _)| *member != identity);
        Insert::build(self.fields, self.players, fault, self.missing)
    }
}

impl<M: ThingModel, C, V, R: Complete> Stage for Insert<M, C, V, R> {
    type Schema = M::Schema;
    type Kind = Write;
    fn __step(&self) -> (Step, Fault) {
        (self.created.0.clone(), self.fault())
    }
}
impl<M: SubtypeRootModel, C, V: Verb, R: Complete> RowStage for Insert<M, C, V, R> {
    type Row = V::Row<M>;
}

impl<T: Stage> Stage for &T {
    type Schema = T::Schema;
    type Kind = T::Kind;
    fn __step(&self) -> (Step, Fault) {
        (**self).__step()
    }
}

// ---- plan(..), select(..), cross(..) --------------------------------------

/// A step that can end a plan: its rows are the plan's result.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot end a plan",
    label = "the last step decides the result and must yield rows",
    note = "end with a binding, a write step, `select(..)` or a grouped reduction; narrow with `.first()` after `plan(..)`"
)]
pub trait Last: sealed::Sealed {
    /// One row of the result.
    type Row;
    /// The generated package of the step.
    type Schema: crate::schema::Schema;
    /// [`Read`] or [`Write`], as a plan that ends here runs.
    type Kind;
    /// A plan of kind `K` that ends in this step: it ends the same way.
    type Joined<K>;
    #[doc(hidden)]
    fn __last(&self) -> (Step, Fault);
    #[doc(hidden)]
    fn __joined<K>(step: Step, fault: Fault) -> Self::Joined<K>;
}
impl<T: RowStage> Last for T {
    type Row = T::Row;
    type Schema = T::Schema;
    type Kind = <T as Stage>::Kind;
    type Joined<K> = Rows<T::Row, K, T::Schema>;
    fn __last(&self) -> (Step, Fault) {
        self.__step()
    }
    fn __joined<K>(step: Step, fault: Fault) -> Self::Joined<K> {
        Rows::new(step, fault)
    }
}
impl<R, K: PlanKind, S: crate::schema::Schema> Last for Selected<R, K, S> {
    type Row = R;
    type Schema = S;
    type Kind = K::Settled;
    type Joined<J> = Selected<R, J, S>;
    fn __last(&self) -> (Step, Fault) {
        (self.step.clone(), self.fault.clone())
    }
    fn __joined<J>(step: Step, fault: Fault) -> Self::Joined<J> {
        Selected::new(step, fault)
    }
}
// Only a grouped reduction can end a plan with rows of (key, reductions).
impl<D, R, K, S: crate::schema::Schema> Last for Plan<Vec<(D, R)>, K, S> {
    type Row = (D, R);
    type Schema = S;
    type Kind = K;
    type Joined<J> = Plan<Vec<(D, R)>, J, S>;
    fn __last(&self) -> (Step, Fault) {
        (self.step.clone(), self.fault.clone())
    }
    fn __joined<J>(step: Step, fault: Fault) -> Self::Joined<J> {
        Plan::new(step, fault)
    }
}
impl<R, K, S> sealed::Sealed for Selected<R, K, S> {}

/// A tuple of up to 8 steps of one generated package; the last decides the
/// result.
#[diagnostic::on_unimplemented(
    message = "`plan(..)` takes a tuple of up to 8 steps ending in a step with rows",
    label = "not a tuple of steps"
)]
pub trait Stages: sealed::Sealed {
    /// The joined plan: rows, a selection or groups, as its last step.
    type Joined;
    #[doc(hidden)]
    fn __steps(&self) -> (Vec<Step>, Fault);
    #[doc(hidden)]
    fn __joined(step: Step, fault: Fault) -> Self::Joined;
}

macro_rules! max_kind {
    ($last:ident) => { $last::Kind };
    ($first:ident, $($rest:ident),+) => { Max<$first::Kind, max_kind!($($rest),+)> };
}

macro_rules! stages {
    ($($s:ident $i:tt),*; $last:ident $l:tt) => {
        impl<$($s: Stage,)* $last: Last> Stages for ($($s,)* $last,)
        where
            $($s::Schema: OfSchema<$last::Schema>, $s::Kind: PlanKind,)*
        {
            type Joined = $last::Joined<max_kind!($($s,)* $last)>;
            fn __joined(step: Step, fault: Fault) -> Self::Joined {
                $last::__joined(step, fault)
            }
            #[allow(unused_mut)]
            fn __steps(&self) -> (Vec<Step>, Fault) {
                let mut fault = Fault::default();
                let mut steps = Vec::new();
                $(
                    let (step, step_fault) = self.$i.__step();
                    fault = fault.and(&step_fault);
                    steps.push(step);
                )*
                let (step, step_fault) = self.$l.__last();
                steps.push(step);
                (steps, fault.and(&step_fault))
            }
        }
    };
}
stages!(; L 0);
stages!(A 0; L 1);
stages!(A 0, B 1; L 2);
stages!(A 0, B 1, C 2; L 3);
stages!(A 0, B 1, C 2, D 3; L 4);
stages!(A 0, B 1, C 2, D 3, E 4; L 5);
stages!(A 0, B 1, C 2, D 3, E 4, F 5; L 6);
stages!(A 0, B 1, C 2, D 3, E 4, F 5, G 6; L 7);

/// Join steps into one statement: their stages run in order and the last
/// step's rows are the result. The joined plan reads, and runs in a read
/// transaction, when every step reads; one write step makes it write.
/// Nest `plan(..)` for more than 8 steps.
#[must_use]
pub fn plan<S: Stages>(steps: S) -> S::Joined {
    let (steps, fault) = steps.__steps();
    S::__joined(core_steps::plan(&steps), fault)
}

/// One column of [`select`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a selected column",
    label = "select a binding, an insert, a field expression, or an optional or collected binding"
)]
pub trait Col: sealed::Sealed {
    /// The column's value in a row with no optional model column.
    type Out;
    /// The column's value if any selected model is optional.
    #[doc(hidden)]
    type NullableOut;
    /// Choose the nullable row if this column is an optional model.
    #[doc(hidden)]
    type IfOptional<Nullable, Otherwise>;
    /// [`Read`] for a binding. An insert column requires its insert earlier in the plan.
    type Kind;
    /// The column's package.
    type Schema;
    #[doc(hidden)]
    fn __column(&self) -> (Column, Fault);
}

impl<M: Model> Col for &Binding<M> {
    type Out = M;
    type NullableOut = Self::Out;
    type IfOptional<Nullable, Otherwise> = Otherwise;
    type Kind = Read;
    type Schema = M::Schema;
    fn __column(&self) -> (Column, Fault) {
        (Column::Model(self.thing.clone()), self.fault.clone())
    }
}

impl<M: SubtypeRootModel, C, V: Verb, R: Complete> Col for &Insert<M, C, V, R> {
    type Out = V::Row<M>;
    type NullableOut = Self::Out;
    type IfOptional<Nullable, Otherwise> = Otherwise;
    type Kind = sealed::NeedsPriorInsert;
    type Schema = M::Schema;
    fn __column(&self) -> (Column, Fault) {
        (Column::Model(self.created.1.clone()), self.fault())
    }
}

macro_rules! scalar_column {
    ($cell:ty) => {
        impl<D: Scalar, S: crate::schema::Schema> Col for Expr<$cell, S> {
            type Out = $cell;
            type NullableOut = Option<D>;
            type IfOptional<Nullable, Otherwise> = Otherwise;
            type Kind = Read;
            type Schema = S;
            fn __column(&self) -> (Column, Fault) {
                (Column::Value(self.value.clone()), self.fault.clone())
            }
        }
    };
}
scalar_column!(D);
scalar_column!(Option<D>);

/// A column that may be absent in a row (TypeQL `try`); see [`optional`].
pub struct OptionalColumn<M> {
    thing: Thing,
    fault: Fault,
    marker: PhantomData<fn() -> M>,
}

/// Select `binding` where it matches, or nothing in rows where it does
/// not: the column is `Option<M>`.
#[must_use]
pub fn optional<M: Model>(binding: &Binding<M>) -> OptionalColumn<M> {
    OptionalColumn {
        thing: binding.thing.clone(),
        fault: binding.fault.clone(),
        marker: PhantomData,
    }
}

impl<M> sealed::Sealed for OptionalColumn<M> {}
impl<M: Model> Col for OptionalColumn<M> {
    type Out = Option<M>;
    type NullableOut = Self::Out;
    type IfOptional<Nullable, Otherwise> = Nullable;
    type Kind = Read;
    type Schema = M::Schema;
    fn __column(&self) -> (Column, Fault) {
        (Column::Optional(self.thing.clone()), self.fault.clone())
    }
}

/// The models of a binding that match with each row; see [`collect`].
pub struct CollectColumn<M> {
    thing: Thing,
    fault: Fault,
    marker: PhantomData<fn() -> M>,
}

/// Select, in each row, the distinct models of `binding` that match with
/// it, in IID order: the column is `Vec<M>`, empty where none matches. It
/// neither filters nor multiplies rows; a window counts the rows.
#[must_use]
pub fn collect<M: Model>(binding: &Binding<M>) -> CollectColumn<M> {
    CollectColumn {
        thing: binding.thing.clone(),
        fault: binding.fault.clone(),
        marker: PhantomData,
    }
}

impl<M> sealed::Sealed for CollectColumn<M> {}
impl<M: Model> Col for CollectColumn<M> {
    type Out = Vec<M>;
    type NullableOut = Self::Out;
    type IfOptional<Nullable, Otherwise> = Otherwise;
    type Kind = Read;
    type Schema = M::Schema;
    fn __column(&self) -> (Column, Fault) {
        (Column::Collect(self.thing.clone()), self.fault.clone())
    }
}

/// A tuple of 1 to 16 columns of one generated package.
#[diagnostic::on_unimplemented(
    message = "`select(..)` takes a tuple of 1 to 16 columns of one generated package",
    label = "not a tuple of selected columns"
)]
pub trait Selection: sealed::Sealed {
    /// One row.
    type Row;
    /// [`Read`] when every column reads.
    type Kind;
    /// The columns' package.
    type Schema;
    #[doc(hidden)]
    fn __columns(&self) -> (Vec<Column>, Fault);
}

impl<C: Col> Selection for (C,) {
    type Row = (C::Out,);
    type Kind = C::Kind;
    type Schema = C::Schema;
    fn __columns(&self) -> (Vec<Column>, Fault) {
        let (column, fault) = self.0.__column();
        (vec![column], fault)
    }
}

// Choose the nullable tuple once, even when several models are optional.
macro_rules! selection_row {
    ($nullable:ty, $plain:ty;) => { $plain };
    ($nullable:ty, $plain:ty; $first:ident $(, $rest:ident)*) => {
        <$first as Col>::IfOptional<$nullable, selection_row!($nullable, $plain; $($rest),*)>
    };
}

macro_rules! selection {
    ($first:ident 0 $(, $c:ident $i:tt)+) => {
        impl<$first: Col $(, $c: Col)+> Selection for ($first, $($c,)+)
        where
            $first::Kind: PlanKind,
            $($c::Kind: PlanKind, $c::Schema: OfSchema<$first::Schema>,)+
        {
            type Row = selection_row!(
                ($first::NullableOut, $($c::NullableOut,)+), ($first::Out, $($c::Out,)+);
                $first $(, $c)+
            );
            type Kind = max_kind!($first $(, $c)+);
            type Schema = $first::Schema;
            fn __columns(&self) -> (Vec<Column>, Fault) {
                let (column, mut fault) = self.0.__column();
                let mut columns = vec![column];
                $(
                    let (column, column_fault) = self.$i.__column();
                    fault = fault.and(&column_fault);
                    columns.push(column);
                )+
                (columns, fault)
            }
        }
    };
}
selection!(A 0, B 1);
selection!(A 0, B 1, C 2);
selection!(A 0, B 1, C 2, D 3);
selection!(A 0, B 1, C 2, D 3, E 4);
selection!(A 0, B 1, C 2, D 3, E 4, F 5);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, N 12);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, N 12, O 13);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, N 12, O 13, P 14);
selection!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, N 12, O 13, P 14, Q 15);

/// Keep these columns for later steps. As a result this yields one tuple
/// per row. It is a read plan when every column reads.
/// An optional field answers `Option<T>`. Selecting an optional model makes
/// every scalar cell in the tuple `Option<T>`.
/// A selection of an insert needs a [`plan`] that inserts it first.
#[must_use]
pub fn select<S: Selection>(columns: S) -> Selected<S::Row, S::Kind, S::Schema> {
    let (columns, fault) = columns.__columns();
    Selected::new(core_steps::select(columns), fault)
}

/// As [`select`], for two bindings nothing connects: every pair of their
/// matches is a row.
#[must_use]
pub fn cross<A: Model, B: Model>(pair: (&Binding<A>, &Binding<B>)) -> Rows<(A, B), Read, A::Schema>
where
    B::Schema: OfSchema<A::Schema>,
{
    let (left, right) = pair;
    Rows::new(
        core_steps::cross(&left.thing, &right.thing),
        left.fault.clone().and(&right.fault),
    )
}

// ---- reductions -----------------------------------------------------------

/// One reduction of a field of `O`, answering `Out`: it reduces a
/// binding of `O` or of one of its subtypes.
pub struct Reduction<O, Out> {
    reducer: Reducer,
    field: (Option<OwnsFactId>, Fault),
    marker: PhantomData<fn() -> (O, Out)>,
}

fn reduction<O: Model, A, Out>(reducer: Reducer, field: FieldToken<O, A>) -> Reduction<O, Out> {
    Reduction {
        reducer,
        field: owns_of(field),
        marker: PhantomData,
    }
}

/// The number of rows: a reduction of any binding.
#[derive(Debug)]
pub struct Counted;

/// The number of rows.
#[must_use]
pub fn count() -> Counted {
    Counted
}

/// The sum of `field`; `0` over no rows.
#[must_use]
pub fn sum<O: Model, A: QueryValued>(
    field: FieldToken<O, A>,
) -> Reduction<O, <A::Domain as Numeric>::Summed>
where
    A::Domain: Numeric,
{
    reduction(Reducer::Sum, field)
}

/// The largest value of `field`; `None` over no rows.
#[must_use]
pub fn max<O: Model, A: QueryValued + OrderedValued>(
    field: FieldToken<O, A>,
) -> Reduction<O, Option<A::Domain>> {
    reduction(Reducer::Max, field)
}

/// The smallest value of `field`; `None` over no rows.
#[must_use]
pub fn min<O: Model, A: QueryValued + OrderedValued>(
    field: FieldToken<O, A>,
) -> Reduction<O, Option<A::Domain>> {
    reduction(Reducer::Min, field)
}

/// The mean of `field`; `None` over no rows.
#[must_use]
pub fn mean<O: Model, A: QueryValued>(
    field: FieldToken<O, A>,
) -> Reduction<O, Option<<A::Domain as Numeric>::Averaged>>
where
    A::Domain: Numeric,
{
    reduction(Reducer::Mean, field)
}

/// The median of `field`; `None` over no rows.
#[must_use]
pub fn median<O: Model, A: QueryValued>(
    field: FieldToken<O, A>,
) -> Reduction<O, Option<<A::Domain as Numeric>::Averaged>>
where
    A::Domain: Numeric,
{
    reduction(Reducer::Median, field)
}

/// The standard deviation of `field`; `None` over fewer than two rows.
#[must_use]
pub fn std<O: Model, A: QueryValued>(field: FieldToken<O, A>) -> Reduction<O, Option<f64>>
where
    A::Domain: Numeric,
{
    reduction(Reducer::Std, field)
}

/// One reduction of a binding of `M`: `count()`, or a reduction of a
/// field of `M` or of one of its supertypes.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not reduce a binding of `{M}`",
    label = "a field of another model, or of another generated package"
)]
pub trait Reduces<M>: sealed::Sealed {
    /// The reduced value.
    type Out;
    #[doc(hidden)]
    fn __reducer(self, thing: &Thing, fault: &mut Fault) -> (Reducer, Option<Value>);
}
impl sealed::Sealed for Counted {}
impl<M> Reduces<M> for Counted {
    type Out = u64;
    fn __reducer(self, _: &Thing, _: &mut Fault) -> (Reducer, Option<Value>) {
        (Reducer::Count, None)
    }
}
impl<O, Out> sealed::Sealed for Reduction<O, Out> {}
impl<M: NominalUpcast<O>, O: Model, Out> Reduces<M> for Reduction<O, Out> {
    type Out = Out;
    fn __reducer(self, thing: &Thing, fault: &mut Fault) -> (Reducer, Option<Value>) {
        let (owns, field_fault) = self.field;
        *fault = fault.clone().and(&field_fault);
        let value = owns.map_or_else(placeholder, |owns| thing.field(owns.attribute().clone()));
        (self.reducer, Some(value))
    }
}

/// A tuple of up to 8 reductions of a binding of `M`.
pub trait Reduce<M>: sealed::Sealed {
    /// The reduced values, in order.
    type Out;
    #[doc(hidden)]
    fn __reducers(self, thing: &Thing) -> (Vec<(Reducer, Option<Value>)>, Fault);
}

macro_rules! reduce {
    ($($r:ident $i:tt),+) => {
        impl<M, $($r: Reduces<M>),+> Reduce<M> for ($($r,)+) {
            type Out = ($($r::Out,)+);
            fn __reducers(self, thing: &Thing) -> (Vec<(Reducer, Option<Value>)>, Fault) {
                let mut fault = Fault::default();
                let reducers = vec![$(self.$i.__reducer(thing, &mut fault)),+];
                (reducers, fault)
            }
        }
    };
}
reduce!(A 0);
reduce!(A 0, B 1);
reduce!(A 0, B 1, C 2);
reduce!(A 0, B 1, C 2, D 3);
reduce!(A 0, B 1, C 2, D 3, E 4);
reduce!(A 0, B 1, C 2, D 3, E 4, F 5);
reduce!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
reduce!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

// ---- plans ----------------------------------------------------------------

/// What can be fired or staged, and what it gives.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a plan",
    label = "not a plan",
    note = "plans are bindings, write steps, inserts, `plan(..)`, `select(..)` and narrowed results such as `.first()`"
)]
pub trait IntoPlan: sealed::Sealed {
    /// The fired plan's result.
    type Out: Decode;
    /// [`Read`] or [`Write`].
    type Kind: AllowedIn<Write>;
    /// The generated package the plan runs under.
    type Schema: PlanSchema;
    #[doc(hidden)]
    fn __statement(&self) -> (Step, Fault);

    /// The program this plan runs as, without a connection: usually one
    /// statement, more when it also fetches models. The program actually
    /// sent is the `type_bridge.plan.program` TRACE event of the fired
    /// call.
    ///
    /// # Errors
    ///
    /// Returns an invalid literal or token the plan was built from, or the
    /// plan's validation and lowering failures.
    fn explain(&self) -> crate::Result<ExecutionProgramExplanation> {
        fire::program::<Self>(self)?
            .explain()
            .map_err(crate::Error::from_contract_diagnostic)
    }

    /// The canonical bytes of each plan this statement runs, in execution
    /// order, without a connection: canonical JSON, the same in every SDK
    /// for the same statement and caller values. A capture build records
    /// these bytes for each plan it dispatches.
    ///
    /// # Errors
    ///
    /// As [`IntoPlan::explain`], and a plan over the codec limits.
    fn plan_bytes(&self) -> crate::Result<Vec<Vec<u8>>> {
        fire::program::<Self>(self)?
            .plans()
            .iter()
            .map(|plan| {
                plan.canonical_bytes()
                    .map_err(crate::Error::from_contract_diagnostic)
            })
            .collect()
    }
}

impl<T, K, S> sealed::Sealed for Plan<T, K, S> {}
impl<T: Decode, K: AllowedIn<Write>, S: PlanSchema> IntoPlan for Plan<T, K, S> {
    type Out = T;
    type Kind = K;
    type Schema = S;
    fn __statement(&self) -> (Step, Fault) {
        (self.step.clone(), self.fault.clone())
    }
}

impl<R, K, S> sealed::Sealed for Rows<R, K, S> {}
impl<R, K: AllowedIn<Write>, S: PlanSchema> IntoPlan for Rows<R, K, S>
where
    Vec<R>: Decode,
{
    type Out = Vec<R>;
    type Kind = K;
    type Schema = S;
    fn __statement(&self) -> (Step, Fault) {
        (self.step.clone(), self.fault.clone())
    }
}

impl<R, K: AllowedIn<Write>, S: PlanSchema> IntoPlan for Selected<R, K, S>
where
    Vec<R>: Decode,
{
    type Out = Vec<R>;
    type Kind = K;
    type Schema = S;
    fn __statement(&self) -> (Step, Fault) {
        (self.step.clone(), self.fault.clone())
    }
}

impl<M> sealed::Sealed for Binding<M> {}
impl<M: Model> IntoPlan for Binding<M>
where
    M::Schema: PlanSchema,
    Vec<M>: Decode,
{
    type Out = Vec<M>;
    type Kind = Read;
    type Schema = M::Schema;
    fn __statement(&self) -> (Step, Fault) {
        (self.thing.step(), self.fault.clone())
    }
}

impl<M> sealed::Sealed for Set<M> {}
impl<M: Model> IntoPlan for Set<M>
where
    M::Schema: PlanSchema,
    Vec<M>: Decode,
{
    type Out = Vec<M>;
    type Kind = Write;
    type Schema = M::Schema;
    fn __statement(&self) -> (Step, Fault) {
        self.__step()
    }
}

impl<M, C, V, R> sealed::Sealed for Insert<M, C, V, R> {}
impl<M: SubtypeRootModel, C, V: Verb, R: Complete> IntoPlan for Insert<M, C, V, R>
where
    M::Schema: PlanSchema,
    Vec<V::Row<M>>: Decode,
{
    type Out = Vec<V::Row<M>>;
    type Kind = Write;
    type Schema = M::Schema;
    fn __statement(&self) -> (Step, Fault) {
        self.__step()
    }
}
