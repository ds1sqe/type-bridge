//! Generated-code SPI for TypeBridge.
//!
//! Internal primitives and traits required by generated schema crates.
//! Hand-written trait implementations are not schema evidence.

use core::fmt;
use core::marker::PhantomData;

pub use crate::schema::{Schema, SchemaPackage, Unbound, sealed};

mod mode_sealed {
    pub trait Sealed {}
}

/// Sealed marker for a binding's exact-versus-subtypes selection behavior.
pub trait SelectionMode: mode_sealed::Sealed + 'static {}

/// Exact-match selection: results materialize as the bound concrete model.
#[derive(Clone, Copy, Debug)]
pub struct Exact;
impl mode_sealed::Sealed for Exact {}
impl SelectionMode for Exact {}

/// Subtype-inclusive selection: results materialize as the generated leaf or
/// closed family associated with the bound root.
#[derive(Clone, Copy, Debug)]
pub struct Subtypes;
impl mode_sealed::Sealed for Subtypes {}
impl SelectionMode for Subtypes {}

/// An owned, nestable validation path.
#[derive(Clone, Debug, Eq, PartialEq, Default)]
pub struct ValidationPath {
    segments: Vec<String>,
}

impl ValidationPath {
    /// Construct an empty validation path at the generated value root.
    #[must_use]
    pub fn root() -> Self {
        Self {
            segments: Vec::new(),
        }
    }

    /// Return a path with one generated field segment appended.
    #[must_use]
    pub fn join(&self, segment: impl Into<String>) -> Self {
        let mut s = self.segments.clone();
        s.push(segment.into());
        Self { segments: s }
    }

    /// Return a path with an index appended to its final segment.
    #[must_use]
    pub fn join_index(&self, index: usize) -> Self {
        let mut s = self.segments.clone();
        if let Some(last) = s.last_mut() {
            last.push_str(&format!("[{index}]"));
        } else {
            s.push(format!("[{index}]"));
        }
        Self { segments: s }
    }

    /// Render the path using the canonical dotted-field notation.
    #[must_use]
    pub fn path(&self) -> String {
        self.segments.join(".")
    }
}

/// A stable generated-input validation failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidationError {
    path: String,
    code: crate::ErrorCode,
}

impl ValidationError {
    /// Construct a failure for a canonical validation path and table code.
    #[must_use]
    pub fn new(path: impl Into<String>, code: crate::ErrorCode) -> Self {
        Self {
            path: path.into(),
            code,
        }
    }

    /// Return the canonical field path that failed validation.
    #[must_use]
    pub fn field(&self) -> &str {
        &self.path
    }

    /// Return the table code of the refused rule.
    #[must_use]
    pub const fn code(&self) -> crate::ErrorCode {
        self.code
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            write!(formatter, "{}", self.code)
        } else {
            write!(formatter, "{}: {}", self.path, self.code)
        }
    }
}

impl std::error::Error for ValidationError {}

/// An exact resolved cardinality.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cardinality {
    min: u64,
    max: Option<u64>,
}

impl Cardinality {
    /// Construct an inclusive cardinality interval.
    #[must_use]
    pub const fn new(min: u64, max: Option<u64>) -> Self {
        Self { min, max }
    }

    /// Return the inclusive minimum number of values.
    #[must_use]
    pub const fn min(self) -> u64 {
        self.min
    }

    /// Return the inclusive maximum, or `None` when unbounded.
    #[must_use]
    pub const fn max(self) -> Option<u64> {
        self.max
    }
}

/// A statically required scalar value.
#[derive(Clone, Debug, PartialEq)]
pub struct Required<T>(T);

impl<T> Required<T> {
    /// Wrap a value required by the resolved schema.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Borrow the required value.
    #[must_use]
    pub const fn get(&self) -> &T {
        &self.0
    }

    /// Borrow the required value.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.0
    }
}

impl<T> core::ops::Deref for Required<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// An optional scalar value.
#[derive(Clone, Debug, PartialEq)]
pub struct Optional<T>(Option<T>);

impl<T> Optional<T> {
    /// Wrap an optional value from the resolved schema.
    #[must_use]
    pub const fn new(value: Option<T>) -> Self {
        Self(value)
    }

    /// Borrow the optional value without consuming the wrapper.
    #[must_use]
    pub const fn as_ref(&self) -> Option<&T> {
        self.0.as_ref()
    }
}

/// A sequence checked against its exact resolved cardinality.
#[derive(Clone, Debug, PartialEq)]
pub struct Sequence<T> {
    values: Vec<T>,
    cardinality: Cardinality,
}

impl<T> Sequence<T> {
    /// Validate and wrap a sequence against its resolved cardinality.
    ///
    /// # Errors
    ///
    /// Returns a stable validation error when the length cannot be represented
    /// or falls outside `cardinality`.
    pub fn try_new(
        values: Vec<T>,
        cardinality: Cardinality,
        path: &ValidationPath,
    ) -> Result<Self, ValidationError> {
        let length = u64::try_from(values.len()).map_err(|_| {
            ValidationError::new(path.path(), crate::ErrorCode::CARDINALITY_OVERFLOW)
        })?;
        if length < cardinality.min() || cardinality.max().is_some_and(|maximum| length > maximum) {
            return Err(ValidationError::new(
                path.path(),
                crate::ErrorCode::CARDINALITY_VIOLATION,
            ));
        }
        Ok(Self {
            values,
            cardinality,
        })
    }

    /// Borrow the validated values in schema order.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        &self.values
    }

    /// Return the cardinality against which this sequence was validated.
    #[must_use]
    pub const fn cardinality(&self) -> Cardinality {
        self.cardinality
    }
}

/// A binary sum used to preserve exact heterogeneous model forms.
#[derive(Clone, Debug, PartialEq)]
pub enum Either<L, R> {
    /// The left accepted model form.
    Left(L),
    /// The right accepted model form.
    Right(R),
}

impl<L: sealed::Sealed, R: sealed::Sealed> sealed::Sealed for Either<L, R> {}

impl<L: Model<Schema = S>, R: Model<Schema = S>, S: Schema> Model for Either<L, R> {
    type Schema = S;
    const TYPE_ID_JSON: &'static str = "either";
}

/// The uninhabited projection of an empty accepted-player set.
#[derive(Clone, Debug, PartialEq)]
pub enum Never {}

/// A finite, normalized floating-point value stored as IEEE 754 bits.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct CanonicalDouble(u64);

impl CanonicalDouble {
    /// Validate and wrap a finite IEEE 754 double.
    ///
    /// # Errors
    ///
    /// Returns `wrong_scalar_domain` for NaN or either infinity.
    pub fn try_new(value: f64) -> Result<Self, ValidationError> {
        if value.is_nan() || value.is_infinite() {
            return Err(ValidationError::new(
                "",
                crate::ErrorCode::WRONG_SCALAR_DOMAIN,
            ));
        }
        Ok(Self(value.to_bits()))
    }

    /// Validate and wrap the bits of a finite IEEE 754 double.
    ///
    /// # Errors
    ///
    /// Returns `wrong_scalar_domain` when `bits` encodes NaN or infinity.
    pub fn try_from_bits(bits: u64) -> Result<Self, ValidationError> {
        let val = f64::from_bits(bits);
        if val.is_nan() || val.is_infinite() {
            return Err(ValidationError::new(
                "",
                crate::ErrorCode::WRONG_SCALAR_DOMAIN,
            ));
        }
        Ok(Self(bits))
    }

    /// Return the wrapped floating-point value.
    #[must_use]
    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }

    /// Return the canonical IEEE 754 bit representation.
    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0
    }
}

macro_rules! canonical_scalar {
    ($name:ident, $doc:literal, $code:expr, $parse_expr:expr) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Eq, PartialEq, Hash)]
        pub struct $name(String);

        impl $name {
            /// Validate and wrap a canonical scalar spelling.
            ///
            /// # Errors
            ///
            /// Returns a stable validation error when the value exceeds the
            /// shared string ceiling or is not canonical for this domain.
            pub fn try_new(value: impl Into<String>) -> Result<Self, ValidationError> {
                let s = value.into();
                if type_bridge_contract::value::CanonicalString::new(&s).is_err() {
                    return Err(ValidationError::new(
                        "",
                        crate::ErrorCode::STRING_LIMIT_EXCEEDED,
                    ));
                }
                let check_fn: fn(&str) -> bool = $parse_expr;
                if !check_fn(&s) {
                    return Err(ValidationError::new("", $code));
                }
                Ok(Self(s))
            }

            pub(crate) fn into_string(self) -> String {
                self.0
            }

            /// Return the canonical scalar spelling.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

canonical_scalar!(
    Decimal,
    "A decimal value in the shared canonical lexical form.",
    crate::ErrorCode::NONCANONICAL_DECIMAL,
    |s| {
        if let Some(dec) = type_bridge_contract::decimal::parse_decimal(s) {
            dec.canonical_string() == s
        } else {
            false
        }
    }
);

canonical_scalar!(
    Date,
    "A calendar date in the shared canonical lexical form.",
    crate::ErrorCode::NONCANONICAL_DATE,
    |s| {
        if let Ok(d) = s.parse::<type_bridge_contract::temporal::CanonicalDate>() {
            d.to_string() == s
        } else {
            false
        }
    }
);

canonical_scalar!(
    DateTime,
    "A timezone-free date-time in the shared canonical lexical form.",
    crate::ErrorCode::NONCANONICAL_DATETIME,
    |s| {
        if let Ok(dt) = s.parse::<type_bridge_contract::temporal::CanonicalDateTime>() {
            dt.to_string() == s
        } else {
            false
        }
    }
);

/// A timezone-aware date-time in the shared canonical lexical form.
///
/// Named-zone values retain their provider-resolved effective offset in the
/// private canonical value so both sides of a daylight-saving overlap survive
/// generated-model hydration and later CRUD/query lowering.
#[derive(Clone, Eq, PartialEq, Hash)]
pub struct DateTimeTz {
    spelling: String,
    canonical: type_bridge_contract::temporal::CanonicalDateTimeTz,
}

impl std::fmt::Debug for DateTimeTz {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Preserve the released tuple-wrapper Debug shape.
        formatter
            .debug_tuple("DateTimeTz")
            .field(&self.spelling)
            .finish()
    }
}

impl DateTimeTz {
    pub(crate) fn into_string(self) -> String {
        self.spelling
    }

    /// Validate and wrap a canonical timezone-aware scalar spelling.
    ///
    /// # Errors
    ///
    /// Returns `noncanonical_datetime_tz` when the spelling is not the exact
    /// canonical rendering under the frozen provider timezone policy.
    pub fn try_new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let spelling = value.into();
        if type_bridge_contract::value::CanonicalString::new(&spelling).is_err() {
            return Err(ValidationError::new(
                "",
                crate::ErrorCode::STRING_LIMIT_EXCEEDED,
            ));
        }
        let canonical = type_bridge_schema::parse_provider_datetime_tz(&spelling)
            .map_err(|_| ValidationError::new("", crate::ErrorCode::NONCANONICAL_DATETIME_TZ))?;
        if canonical.to_string() != spelling {
            return Err(ValidationError::new(
                "",
                crate::ErrorCode::NONCANONICAL_DATETIME_TZ,
            ));
        }
        Ok(Self {
            spelling,
            canonical,
        })
    }

    #[must_use]
    pub(crate) fn from_canonical(
        canonical: type_bridge_contract::temporal::CanonicalDateTimeTz,
    ) -> Self {
        Self {
            spelling: canonical.to_string(),
            canonical,
        }
    }

    /// Return the canonical scalar spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.spelling
    }

    #[must_use]
    pub(crate) const fn canonical(&self) -> &type_bridge_contract::temporal::CanonicalDateTimeTz {
        &self.canonical
    }
}

canonical_scalar!(
    Duration,
    "A duration in the shared canonical lexical form.",
    crate::ErrorCode::NONCANONICAL_DURATION,
    |s| {
        if let Ok(dur) = s.parse::<type_bridge_contract::temporal::CanonicalDuration>() {
            dur.to_string() == s
        } else {
            false
        }
    }
);

/// An opaque capability token required for model materialization.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HydrationCapability {
    _private: (),
}

impl HydrationCapability {
    /// Construct the generated-code-only materialization capability.
    #[doc(hidden)]
    pub const fn new() -> Self {
        Self { _private: () }
    }
}

/// Test-support materializer entry point available under test-harness feature.
#[cfg(feature = "test-harness")]
#[doc(hidden)]
pub fn materialize_model_for_test<M: MaterializeModel>(
    row: &HydratedRow,
) -> Result<M, ValidationError> {
    let cap = HydrationCapability::new();
    M::materialize(row, &cap)
}

/// Conversion trait into an `EncodedScalar`.
#[doc(hidden)]
pub trait IntoEncodedScalar {
    #[allow(clippy::wrong_self_convention)]
    fn into_encoded_scalar(&self) -> EncodedScalar;
}

impl IntoEncodedScalar for crate::Iid {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::String(self.as_str().to_owned())
    }
}

impl IntoEncodedScalar for String {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::String(self.clone())
    }
}

impl IntoEncodedScalar for i64 {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::Long(*self)
    }
}

impl IntoEncodedScalar for CanonicalDouble {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::Double(*self)
    }
}

impl IntoEncodedScalar for bool {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::Boolean(*self)
    }
}

impl IntoEncodedScalar for Decimal {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::Decimal(self.clone())
    }
}

impl IntoEncodedScalar for Date {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::Date(self.clone())
    }
}

impl IntoEncodedScalar for DateTime {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::DateTime(self.clone())
    }
}

impl IntoEncodedScalar for DateTimeTz {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::DateTimeTz(self.clone())
    }
}

impl IntoEncodedScalar for Duration {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::Duration(self.clone())
    }
}

impl IntoEncodedScalar for Vec<f32> {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        EncodedScalar::Vector(self.clone())
    }
}

impl IntoEncodedScalar for EncodedScalar {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        self.clone()
    }
}

impl<T: IntoEncodedScalar> IntoEncodedScalar for &T {
    fn into_encoded_scalar(&self) -> EncodedScalar {
        (*self).into_encoded_scalar()
    }
}

/// A generated value wrapper's canonical scalar query domain.
///
/// Generated schema crates implement this marker for attribute wrappers so
/// equality operands can preserve their scalar domain without exposing engine
/// value DTOs.
#[doc(hidden)]
pub trait QueryValued: IntoEncodedScalar {
    /// The canonical scalar type represented by this value.
    type Domain;
}

/// A generated attribute wrapper that can materialize a validated grouped
/// query key from its canonical scalar evidence.
#[doc(hidden)]
pub trait GroupedQueryValue: QueryValued + Sized + 'static {
    fn from_group_scalar(value: EncodedScalar) -> Result<Self, ValidationError>;
}

impl QueryValued for crate::Iid {
    type Domain = String;
}
impl QueryValued for String {
    type Domain = String;
}
impl QueryValued for i64 {
    type Domain = i64;
}
impl QueryValued for CanonicalDouble {
    type Domain = CanonicalDouble;
}
impl QueryValued for bool {
    type Domain = bool;
}
impl QueryValued for Decimal {
    type Domain = Decimal;
}
impl QueryValued for Date {
    type Domain = Date;
}
impl QueryValued for DateTime {
    type Domain = DateTime;
}
impl QueryValued for DateTimeTz {
    type Domain = DateTimeTz;
}
impl QueryValued for Duration {
    type Domain = Duration;
}
impl QueryValued for Vec<f32> {
    type Domain = Vec<f32>;
}
impl<T: QueryValued> QueryValued for &T {
    type Domain = T::Domain;
}

/// Target thing category: Entity or Relation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThingKind {
    /// A generated entity type.
    Entity,
    /// A generated relation type.
    Relation,
}

/// A sealed generated schema model associated with its schema marker `S`.
pub trait Model: sealed::Sealed + 'static {
    /// The generated schema that owns this model.
    type Schema: Schema;
    /// Canonical JSON identity for the projected schema type.
    const TYPE_ID_JSON: &'static str;
}

/// An entity or relation schema model.
pub trait ThingModel: Model {
    /// Return whether this generated model represents an entity or relation.
    fn thing_kind() -> ThingKind;
}

/// An entity schema model.
pub trait EntityModel: ThingModel {}

/// A relation schema model.
pub trait RelationModel: ThingModel {}

/// A complete materialized generated model with a mandatory canonical IID.
pub trait CompleteModel: ThingModel + MaterializeModel {
    /// The generated payload accepted when creating this model.
    type Create: IntoEncodedCreate + Clone;
    /// Return the canonical IID of the materialized thing.
    fn iid(&self) -> &str;
}

#[doc(hidden)]
pub trait SubtypeRootModel: ThingModel {
    type Subtypes;
    fn __tb_dispatch_subtype(
        row: &HydratedRow,
        cap: &HydrationCapability,
    ) -> Result<Self::Subtypes, ValidationError>;
}

/// An abstract generated model marker.
pub trait AbstractModel: ThingModel {}

/// Marker for generated attribute values whose canonical domain is text.
pub trait TextValued {}
impl TextValued for String {}

/// Marker for generated attribute values whose canonical domain admits
/// canonical ordering for range comparisons.
#[diagnostic::on_unimplemented(
    message = "`{Self}` values have no order",
    label = "`lt`, `le`, `gt`, `ge`, `max` and `min` need an ordered value type"
)]
pub trait OrderedValued {}

/// The kind of field a generated attribute value is on `Owner`:
/// [`crate::step::Key`], [`crate::step::Required`] or
/// [`crate::step::Optional`]. Generated per owned field.
#[doc(hidden)]
pub trait FieldKind<Owner: Model> {
    /// The field's kind.
    type Kind;
}

/// Marker for generated attribute values whose canonical domain admits
/// numeric reduction, carrying the canonical reduced scalar domain.
pub trait NumericValued {
    /// The canonical scalar domain of domain-preserving reductions.
    type Reduced;
}
impl NumericValued for i64 {
    type Reduced = i64;
}
impl NumericValued for CanonicalDouble {
    type Reduced = f64;
}
impl OrderedValued for String {}
impl OrderedValued for i64 {}
impl OrderedValued for CanonicalDouble {}
impl OrderedValued for f64 {}
impl OrderedValued for Date {}
impl OrderedValued for DateTime {}
impl OrderedValued for DateTimeTz {}
impl OrderedValued for Decimal {}

/// A nonrecursive generated reference model. Key-based references may not have an IID initially.
pub trait ReferenceModel: ThingModel {
    /// Return the canonical IID when this reference is IID-backed.
    fn iid(&self) -> Option<&str>;
}

/// A closed client scalar value over the canonical domains.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub enum EncodedScalar {
    String(String),
    Long(i64),
    Double(CanonicalDouble),
    Decimal(Decimal),
    Boolean(bool),
    Date(Date),
    DateTime(DateTime),
    DateTimeTz(DateTimeTz),
    Duration(Duration),
    Vector(Vec<f32>),
}

impl EncodedScalar {
    pub fn as_string(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_long(&self) -> Option<i64> {
        match self {
            Self::Long(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_double(&self) -> Option<CanonicalDouble> {
        match self {
            Self::Double(d) => Some(*d),
            _ => None,
        }
    }

    pub fn as_boolean(&self) -> Option<bool> {
        match self {
            Self::Boolean(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_decimal(&self) -> Option<&Decimal> {
        match self {
            Self::Decimal(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_date(&self) -> Option<&Date> {
        match self {
            Self::Date(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_datetime(&self) -> Option<&DateTime> {
        match self {
            Self::DateTime(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_datetime_tz(&self) -> Option<&DateTimeTz> {
        match self {
            Self::DateTimeTz(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_duration(&self) -> Option<&Duration> {
        match self {
            Self::Duration(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_vector(&self) -> Option<&[f32]> {
        match self {
            Self::Vector(v) => Some(v),
            _ => None,
        }
    }

    pub(crate) fn to_canonical_value(
        &self,
        path: &ValidationPath,
    ) -> Result<type_bridge_contract::value::CanonicalValue, ValidationError> {
        use type_bridge_contract::temporal::{CanonicalDate, CanonicalDateTime, CanonicalDuration};
        use type_bridge_contract::value::{CanonicalDouble, CanonicalString, CanonicalValue};
        match self {
            Self::String(s) => CanonicalString::new(s)
                .map(CanonicalValue::String)
                .map_err(|_| {
                    ValidationError::new(path.path(), crate::ErrorCode::STRING_LIMIT_EXCEEDED)
                }),
            Self::Long(n) => Ok(CanonicalValue::Long(*n)),
            Self::Double(d) => CanonicalDouble::new(d.get())
                .map(CanonicalValue::Double)
                .map_err(|_| {
                    ValidationError::new(path.path(), crate::ErrorCode::WRONG_SCALAR_DOMAIN)
                }),
            Self::Boolean(b) => Ok(CanonicalValue::Boolean(*b)),
            Self::Decimal(d) => {
                if type_bridge_contract::decimal::parse_decimal(d.as_str()).is_some() {
                    type_bridge_contract::value::DecimalValue::new(d.as_str())
                        .map(CanonicalValue::Decimal)
                        .map_err(|_| {
                            ValidationError::new(
                                path.path(),
                                crate::ErrorCode::NONCANONICAL_DECIMAL,
                            )
                        })
                } else {
                    Err(ValidationError::new(
                        path.path(),
                        crate::ErrorCode::NONCANONICAL_DECIMAL,
                    ))
                }
            }
            Self::Date(d) => d
                .as_str()
                .parse::<CanonicalDate>()
                .map(CanonicalValue::Date)
                .map_err(|_| {
                    ValidationError::new(path.path(), crate::ErrorCode::NONCANONICAL_DATE)
                }),
            Self::DateTime(dt) => dt
                .as_str()
                .parse::<CanonicalDateTime>()
                .map(CanonicalValue::DateTime)
                .map_err(|_| {
                    ValidationError::new(path.path(), crate::ErrorCode::NONCANONICAL_DATETIME)
                }),
            Self::DateTimeTz(dtz) => Ok(CanonicalValue::DateTimeTz(dtz.canonical().clone())),
            Self::Duration(dur) => dur
                .as_str()
                .parse::<CanonicalDuration>()
                .map(CanonicalValue::Duration)
                .map_err(|_| {
                    ValidationError::new(path.path(), crate::ErrorCode::NONCANONICAL_DURATION)
                }),
            Self::Vector(v) => type_bridge_contract::value::CanonicalVector::new(v.iter().copied())
                .map(CanonicalValue::Vector)
                .map_err(|source| ValidationError::new(path.path(), source.code())),
        }
    }
}

/// Validate a vector against its attribute's length: a vector of another
/// length is another value type, `wrong_scalar_domain` at `path`, as the
/// core refuses it. An empty or non-finite one keeps its canonical refusal.
///
/// # Errors
///
/// Returns the canonical vector refusal or `wrong_scalar_domain` at `path`.
pub fn validate_vector_length(
    value: &[f32],
    length: u16,
    path: &ValidationPath,
) -> Result<(), ValidationError> {
    let vector = type_bridge_contract::value::CanonicalVector::new(value.iter().copied())
        .map_err(|source| ValidationError::new(path.path(), source.code()))?;
    if vector.length() != length {
        return Err(ValidationError::new(
            path.path(),
            crate::ErrorCode::WRONG_SCALAR_DOMAIN,
        ));
    }
    Ok(())
}

/// Validate a string against the shared canonical string ceiling.
///
/// # Errors
///
/// Returns `string_limit_exceeded` at `path` when the value is too large.
pub fn validate_canonical_string(
    value: &str,
    path: &ValidationPath,
) -> Result<(), ValidationError> {
    if type_bridge_contract::value::CanonicalString::new(value).is_err() {
        return Err(ValidationError::new(
            path.path(),
            crate::ErrorCode::STRING_LIMIT_EXCEEDED,
        ));
    }
    Ok(())
}

/// Prefix a nested validation failure with its generated parent path. A
/// wrapper's own refusal names its attribute; given for a field, it names
/// the field instead.
pub fn prefix_validation_path(
    err: ValidationError,
    parent_path: &ValidationPath,
) -> ValidationError {
    let sub_path = err.field();
    let full_path = if sub_path.is_empty() || sub_path.starts_with("attribute:") {
        parent_path.path()
    } else {
        format!("{}.{}", parent_path.path(), sub_path)
    };
    ValidationError::new(full_path, err.code())
}

/// A document-hidden closed constraint descriptor for attribute value and owns-edge validation.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct ConstraintDescriptor {
    range_min: Option<EncodedScalar>,
    range_max: Option<EncodedScalar>,
    regex: Option<&'static str>,
    values: Option<Vec<EncodedScalar>>,
}

impl ConstraintDescriptor {
    #[must_use]
    pub fn new(
        range_min: Option<EncodedScalar>,
        range_max: Option<EncodedScalar>,
        regex: Option<&'static str>,
        values: Option<Vec<EncodedScalar>>,
    ) -> Self {
        Self {
            range_min,
            range_max,
            regex,
            values,
        }
    }

    pub fn validate(
        &self,
        value: &EncodedScalar,
        path: &ValidationPath,
    ) -> Result<(), ValidationError> {
        if let Some(pattern) = self.regex {
            let Some(s) = value.as_string() else {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::WRONG_SCALAR_DOMAIN,
                ));
            };
            let re = regex::Regex::new(pattern).map_err(|_| {
                ValidationError::new(path.path(), crate::ErrorCode::INVALID_REGEX_PATTERN)
            })?;
            if !re.is_match(s) {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::REGEX_CONSTRAINT_VIOLATION,
                ));
            }
        }

        let canonical_val = value.to_canonical_value(path)?;

        if let Some(allowed) = &self.values {
            let mut found = false;
            for item in allowed {
                let allowed_canon = item.to_canonical_value(path)?;
                if canonical_val.value_type() != allowed_canon.value_type() {
                    return Err(ValidationError::new(
                        path.path(),
                        crate::ErrorCode::WRONG_SCALAR_DOMAIN,
                    ));
                }
                let equal = match canonical_val.semantic_cmp_same_domain(&allowed_canon) {
                    Some(std::cmp::Ordering::Equal) => true,
                    Some(_) => false,
                    None => canonical_val == allowed_canon,
                };
                if equal {
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::VALUES_CONSTRAINT_VIOLATION,
                ));
            }
        }
        if let Some(min) = &self.range_min {
            let min_canon = min.to_canonical_value(path)?;
            let cmp = canonical_val
                .semantic_cmp_same_domain(&min_canon)
                .ok_or_else(|| {
                    ValidationError::new(path.path(), crate::ErrorCode::WRONG_SCALAR_DOMAIN)
                })?;
            if cmp == std::cmp::Ordering::Less {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::RANGE_CONSTRAINT_VIOLATION,
                ));
            }
        }
        if let Some(max) = &self.range_max {
            let max_canon = max.to_canonical_value(path)?;
            let cmp = canonical_val
                .semantic_cmp_same_domain(&max_canon)
                .ok_or_else(|| {
                    ValidationError::new(path.path(), crate::ErrorCode::WRONG_SCALAR_DOMAIN)
                })?;
            if cmp == std::cmp::Ordering::Greater {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::RANGE_CONSTRAINT_VIOLATION,
                ));
            }
        }
        Ok(())
    }
}

/// Opaque origin state retained by generated complete models and references.
///
/// The state is deliberately uninspectable, redacted in debug output, and
/// ignored by value equality. User-authored references carry the unbound
/// default; only runtime hydration can construct a bound origin.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct ReferenceOrigin {
    projected: Option<type_bridge_orm::ProjectedReferenceOrigin>,
    detached_snapshot: bool,
}

impl ReferenceOrigin {
    /// Whether this generated value retains a deleted root snapshot.
    #[must_use]
    pub fn deleted(&self) -> bool {
        self.projected
            .as_ref()
            .is_some_and(|origin| origin.is_deleted())
    }

    #[must_use]
    pub(crate) const fn from_projected(
        origin: Option<type_bridge_orm::ProjectedReferenceOrigin>,
    ) -> Self {
        Self {
            projected: origin,
            detached_snapshot: false,
        }
    }

    #[must_use]
    pub(crate) fn projected(&self) -> Option<type_bridge_orm::ProjectedReferenceOrigin> {
        self.projected.clone()
    }

    #[must_use]
    pub(crate) const fn detached_snapshot() -> Self {
        Self {
            projected: None,
            detached_snapshot: true,
        }
    }

    #[must_use]
    pub(crate) const fn is_detached_snapshot(&self) -> bool {
        self.detached_snapshot
    }
}

impl fmt::Debug for ReferenceOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ReferenceOrigin([REDACTED])")
    }
}

impl PartialEq for ReferenceOrigin {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for ReferenceOrigin {}

/// A transport-neutral encoded IID-or-typed-key reference.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct EncodedReference {
    type_id_json: &'static str,
    iid: Option<String>,
    keys: Vec<(&'static str, EncodedScalar)>,
    origin: ReferenceOrigin,
}

impl EncodedReference {
    pub fn try_new(
        type_id_json: &'static str,
        iid: Option<String>,
        keys: Vec<(&'static str, EncodedScalar)>,
        path: &ValidationPath,
    ) -> Result<Self, ValidationError> {
        Self::try_new_with_origin(type_id_json, iid, keys, ReferenceOrigin::default(), path)
    }

    #[doc(hidden)]
    pub fn try_new_with_origin(
        type_id_json: &'static str,
        iid: Option<String>,
        keys: Vec<(&'static str, EncodedScalar)>,
        origin: ReferenceOrigin,
        path: &ValidationPath,
    ) -> Result<Self, ValidationError> {
        if iid.as_deref().is_some_and(|value| value.trim().is_empty()) {
            return Err(ValidationError::new(
                path.join("iid").path(),
                crate::ErrorCode::EMPTY_IID,
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for (index, (token, _)) in keys.iter().enumerate() {
            if !seen.insert(*token) {
                return Err(ValidationError::new(
                    path.join("keys").join_index(index).path(),
                    crate::ErrorCode::DUPLICATE_REFERENCE_KEY,
                ));
            }
        }
        if iid.is_none() && keys.is_empty() {
            return Err(ValidationError::new(
                path.path(),
                crate::ErrorCode::MISSING_REFERENCE_IDENTITY,
            ));
        }
        if iid.is_none() && keys.len() > 1 {
            return Err(ValidationError::new(
                path.path(),
                crate::ErrorCode::MULTIPLE_REFERENCE_KEYS_WITHOUT_IID,
            ));
        }
        Ok(Self {
            type_id_json,
            iid,
            keys,
            origin,
        })
    }

    #[must_use]
    pub const fn type_id_json(&self) -> &'static str {
        self.type_id_json
    }

    #[must_use]
    pub fn iid(&self) -> Option<&str> {
        self.iid.as_deref()
    }

    #[must_use]
    pub fn keys(&self) -> &[(&'static str, EncodedScalar)] {
        &self.keys
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn origin(&self) -> &ReferenceOrigin {
        &self.origin
    }
}

/// Ordered encoded owned fields and active roles for a thing creation payload.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct EncodedCreate {
    type_id_json: &'static str,
    fields: Vec<(&'static str, Vec<EncodedScalar>)>,
    roles: Vec<(&'static str, Vec<EncodedReference>)>,
}

impl EncodedCreate {
    #[must_use]
    pub const fn new(
        type_id_json: &'static str,
        fields: Vec<(&'static str, Vec<EncodedScalar>)>,
        roles: Vec<(&'static str, Vec<EncodedReference>)>,
    ) -> Self {
        Self {
            type_id_json,
            fields,
            roles,
        }
    }

    #[must_use]
    pub const fn type_id_json(&self) -> &'static str {
        self.type_id_json
    }

    #[must_use]
    pub fn fields(&self) -> &[(&'static str, Vec<EncodedScalar>)] {
        &self.fields
    }

    #[must_use]
    pub fn roles(&self) -> &[(&'static str, Vec<EncodedReference>)] {
        &self.roles
    }
}

/// Nonrecursive player reference evidence carried by a hydrated role.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct HydratedPlayer {
    type_id_json: String,
    iid: Option<String>,
    keys: Vec<(String, EncodedScalar)>,
    fields: Option<Vec<(String, Vec<EncodedScalar>)>>,
    exact_reference: bool,
    origin: ReferenceOrigin,
}

impl HydratedPlayer {
    #[must_use]
    pub fn new(
        type_id_json: &'static str,
        iid: Option<String>,
        keys: Vec<(&'static str, EncodedScalar)>,
    ) -> Self {
        Self {
            type_id_json: type_id_json.to_owned(),
            iid,
            keys: keys
                .into_iter()
                .map(|(identity, value)| (identity.to_owned(), value))
                .collect(),
            fields: None,
            exact_reference: false,
            origin: ReferenceOrigin::default(),
        }
    }

    #[must_use]
    #[allow(dead_code)]
    pub(crate) fn from_owned(
        type_id_json: String,
        iid: Option<String>,
        keys: Vec<(String, EncodedScalar)>,
    ) -> Self {
        Self {
            type_id_json,
            iid,
            keys,
            fields: None,
            exact_reference: false,
            origin: ReferenceOrigin::default(),
        }
    }

    #[must_use]
    pub(crate) fn from_reference_owned(
        type_id_json: String,
        iid: Option<String>,
        keys: Vec<(String, EncodedScalar)>,
    ) -> Self {
        Self {
            type_id_json,
            iid,
            keys,
            fields: None,
            exact_reference: true,
            origin: ReferenceOrigin::default(),
        }
    }

    /// Convert one complete nonrecursive hydrated entity row into exact role-player evidence.
    #[must_use]
    pub fn from_complete_row(row: HydratedRow) -> Self {
        Self::from_complete_row_with_keys(row, Vec::new())
    }

    #[must_use]
    pub(crate) fn from_complete_row_with_keys(
        row: HydratedRow,
        keys: Vec<(String, EncodedScalar)>,
    ) -> Self {
        debug_assert!(row.roles.is_empty());
        Self {
            type_id_json: row.type_id_json,
            iid: Some(row.iid),
            keys,
            fields: Some(row.fields),
            exact_reference: false,
            origin: row.origin,
        }
    }

    #[must_use]
    pub(crate) fn from_owned_with_origin(
        type_id_json: String,
        iid: Option<String>,
        keys: Vec<(String, EncodedScalar)>,
        origin: ReferenceOrigin,
    ) -> Self {
        Self {
            type_id_json,
            iid,
            keys,
            fields: None,
            exact_reference: true,
            origin,
        }
    }

    #[must_use]
    pub fn type_id_json(&self) -> &str {
        &self.type_id_json
    }

    #[must_use]
    pub fn iid(&self) -> Option<&str> {
        self.iid.as_deref()
    }

    #[must_use]
    pub fn keys(&self) -> &[(String, EncodedScalar)] {
        &self.keys
    }

    /// Return complete nonrecursive field evidence, or `None` for reference-form players.
    #[must_use]
    pub fn fields(&self) -> Option<&[(String, Vec<EncodedScalar>)]> {
        self.fields.as_deref()
    }

    #[must_use]
    pub(crate) const fn is_exact_reference(&self) -> bool {
        self.exact_reference
    }

    /// Reconstruct the complete nonrecursive hydrated row carried by this player.
    #[must_use]
    pub fn complete_row(&self) -> Option<HydratedRow> {
        Some(HydratedRow {
            type_id_json: self.type_id_json.clone(),
            iid: self.iid.clone()?,
            fields: self.fields.clone()?,
            roles: Vec::new(),
            origin: self.origin.clone(),
        })
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn origin(&self) -> &ReferenceOrigin {
        &self.origin
    }
}

/// A transport-neutral hydrated thing with exact concrete type identity, mandatory IID, owned-value evidence, and role-player evidence.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct HydratedRow {
    type_id_json: String,
    iid: String,
    fields: Vec<(String, Vec<EncodedScalar>)>,
    roles: Vec<(String, Vec<HydratedPlayer>)>,
    origin: ReferenceOrigin,
}

impl HydratedRow {
    #[must_use]
    pub fn new(
        type_id_json: &'static str,
        iid: String,
        fields: Vec<(&'static str, Vec<EncodedScalar>)>,
        roles: Vec<(&'static str, Vec<HydratedPlayer>)>,
    ) -> Self {
        Self {
            type_id_json: type_id_json.to_owned(),
            iid,
            fields: fields
                .into_iter()
                .map(|(identity, values)| (identity.to_owned(), values))
                .collect(),
            roles: roles
                .into_iter()
                .map(|(identity, players)| (identity.to_owned(), players))
                .collect(),
            origin: ReferenceOrigin::default(),
        }
    }

    #[must_use]
    #[allow(dead_code)]
    pub(crate) fn from_owned(
        type_id_json: String,
        iid: String,
        fields: Vec<(String, Vec<EncodedScalar>)>,
        roles: Vec<(String, Vec<HydratedPlayer>)>,
    ) -> Self {
        Self {
            type_id_json,
            iid,
            fields,
            roles,
            origin: ReferenceOrigin::default(),
        }
    }

    #[must_use]
    pub(crate) fn from_owned_with_origin(
        type_id_json: String,
        iid: String,
        fields: Vec<(String, Vec<EncodedScalar>)>,
        roles: Vec<(String, Vec<HydratedPlayer>)>,
        origin: ReferenceOrigin,
    ) -> Self {
        Self {
            type_id_json,
            iid,
            fields,
            roles,
            origin,
        }
    }

    pub(crate) fn mark_detached_snapshot(&mut self) {
        self.origin = ReferenceOrigin::detached_snapshot();
    }

    #[must_use]
    pub fn type_id_json(&self) -> &str {
        &self.type_id_json
    }

    #[must_use]
    pub fn iid(&self) -> &str {
        &self.iid
    }

    #[must_use]
    pub fn fields(&self) -> &[(String, Vec<EncodedScalar>)] {
        &self.fields
    }

    #[must_use]
    pub fn roles(&self) -> &[(String, Vec<HydratedPlayer>)] {
        &self.roles
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn origin(&self) -> &ReferenceOrigin {
        &self.origin
    }

    pub fn validate_shape(
        &self,
        expected_type_id: &'static str,
        expected_fields: &[&'static str],
        expected_roles: &[&'static str],
        path: &ValidationPath,
    ) -> Result<(), ValidationError> {
        if self.type_id_json != expected_type_id {
            return Err(ValidationError::new(
                path.path(),
                crate::ErrorCode::WRONG_CONCRETE_MODEL_TYPE,
            ));
        }
        let mut seen_fields = std::collections::BTreeSet::new();
        for (k, _) in &self.fields {
            if !seen_fields.insert(k.as_str()) {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::DUPLICATE_SCALAR_EVIDENCE,
                ));
            }
            if !expected_fields.contains(&k.as_str()) {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::UNEXPECTED_FIELD_EVIDENCE,
                ));
            }
        }
        let mut seen_roles = std::collections::BTreeSet::new();
        for (r, _) in &self.roles {
            if !seen_roles.insert(r.as_str()) {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::DUPLICATE_ROLE_EVIDENCE,
                ));
            }
            if !expected_roles.contains(&r.as_str()) {
                return Err(ValidationError::new(
                    path.path(),
                    crate::ErrorCode::UNEXPECTED_ROLE_EVIDENCE,
                ));
            }
        }
        Ok(())
    }
}

/// Lowering trait from a generated create payload into an `EncodedCreate`.
#[doc(hidden)]
pub trait IntoEncodedCreate: sealed::Sealed {
    fn into_encoded_create(self) -> Result<EncodedCreate, ValidationError>;
}

/// Materializing trait for one exact generated create type from canonical evidence.
#[doc(hidden)]
pub trait MaterializeCreate: IntoEncodedCreate + Sized {
    type Schema: crate::schema::Schema;
    fn materialize_create(
        value: &DecodedCreate,
        path: &ValidationPath,
    ) -> Result<Self, ValidationError>;
}

/// Materializing trait for one exact generated reference type from detached evidence.
#[doc(hidden)]
pub trait MaterializeReference: IntoEncodedReference + Sized {
    type Schema: crate::schema::Schema;
    fn materialize_reference(
        value: &HydratedPlayer,
        path: &ValidationPath,
    ) -> Result<Self, ValidationError>;
}

/// Owned canonical create evidence used only at generated nominal decode.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedCreate {
    type_id_json: String,
    fields: Vec<(String, Vec<EncodedScalar>)>,
    roles: Vec<(String, Vec<HydratedPlayer>)>,
}

impl DecodedCreate {
    #[must_use]
    pub fn new(
        type_id_json: String,
        fields: Vec<(String, Vec<EncodedScalar>)>,
        roles: Vec<(String, Vec<HydratedPlayer>)>,
    ) -> Self {
        Self {
            type_id_json,
            fields,
            roles,
        }
    }

    #[must_use]
    pub fn type_id_json(&self) -> &str {
        &self.type_id_json
    }

    #[must_use]
    pub fn fields(&self) -> &[(String, Vec<EncodedScalar>)] {
        &self.fields
    }

    #[must_use]
    pub fn roles(&self) -> &[(String, Vec<HydratedPlayer>)] {
        &self.roles
    }
}

/// Uninhabited create payload for a concrete read model whose schema shape
/// cannot be instantiated at its own scope.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub enum UnconstructibleCreate {}

impl sealed::Sealed for UnconstructibleCreate {}

impl IntoEncodedCreate for UnconstructibleCreate {
    fn into_encoded_create(self) -> Result<EncodedCreate, ValidationError> {
        match self {}
    }
}

/// Lowering trait from a generated reference into an `EncodedReference`.
#[doc(hidden)]
pub trait IntoEncodedReference: sealed::Sealed {
    fn into_encoded_reference(self) -> Result<EncodedReference, ValidationError>;
}

/// Materializing trait for generated complete read models or families from a `HydratedRow`.
#[doc(hidden)]
pub trait MaterializeModel: Model + Sized {
    fn materialize(row: &HydratedRow, cap: &HydrationCapability) -> Result<Self, ValidationError>;
}

/// Lowering trait from one exact generated hydrated model into detached snapshot evidence.
#[doc(hidden)]
pub trait IntoHydratedSnapshot: Model + Sized {
    fn into_hydrated_snapshot(self) -> Result<HydratedRow, ValidationError>;
}

/// Convert generated encoded reference evidence into a detached hydrated role player.
#[doc(hidden)]
pub fn hydrated_player_from_encoded_reference(value: EncodedReference) -> HydratedPlayer {
    HydratedPlayer::from_reference_owned(
        value.type_id_json().to_owned(),
        value.iid().map(str::to_owned),
        value
            .keys()
            .iter()
            .map(|(identity, scalar)| ((*identity).to_owned(), scalar.clone()))
            .collect(),
    )
}

/// A closed subtype family enum representing a concrete descendant closure for a root `Root`.
pub trait ModelFamily: sealed::Sealed {
    /// The generated root model whose concrete descendants form this family.
    type Root: ThingModel;
    /// The generated schema that owns the family.
    type Schema: Schema;
    /// Return the canonical IID of the materialized family member.
    fn iid(&self) -> &str;
}

/// A sealed generated struct value associated with its schema marker `S`.
pub trait StructValue: sealed::Sealed {
    /// The generated schema that owns this struct value.
    type Schema: Schema;
    /// Canonical JSON identity for the projected schema struct.
    const STRUCT_ID_JSON: &'static str;
}

/// Lowering trait from one exact generated struct into ordered scalar evidence.
#[doc(hidden)]
pub trait IntoEncodedStruct: StructValue + Sized {
    fn into_encoded_struct(self) -> EncodedStruct;
}

/// Materializing trait for one exact generated struct from canonical evidence.
#[doc(hidden)]
pub trait MaterializeStruct: IntoEncodedStruct + Sized {
    fn materialize_struct(
        value: &DecodedStruct,
        path: &ValidationPath,
    ) -> Result<Self, ValidationError>;
}

/// Ordered generated struct evidence before installed-projection validation.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct EncodedStruct {
    type_id_json: &'static str,
    members: Vec<Option<EncodedScalar>>,
}

impl EncodedStruct {
    #[must_use]
    pub fn new(type_id_json: &'static str, members: Vec<Option<EncodedScalar>>) -> Self {
        Self {
            type_id_json,
            members,
        }
    }

    #[must_use]
    pub const fn type_id_json(&self) -> &'static str {
        self.type_id_json
    }

    #[must_use]
    pub fn members(&self) -> &[Option<EncodedScalar>] {
        &self.members
    }
}

/// Owned canonical struct evidence used only at generated nominal decode.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedStruct {
    type_id_json: String,
    members: Vec<Option<EncodedScalar>>,
}

impl DecodedStruct {
    #[must_use]
    pub fn new(type_id_json: String, members: Vec<Option<EncodedScalar>>) -> Self {
        Self {
            type_id_json,
            members,
        }
    }

    #[must_use]
    pub fn type_id_json(&self) -> &str {
        &self.type_id_json
    }

    #[must_use]
    pub fn members(&self) -> &[Option<EncodedScalar>] {
        &self.members
    }
}

/// How a binding of a generated model plays a role: a concrete model as
/// itself ([`Exact`]), a family as its root and every subtype
/// ([`Subtypes`]).
#[diagnostic::on_unimplemented(
    message = "a binding of `{Self}` cannot play a role",
    label = "only bindings of generated models and families play roles"
)]
pub trait Playing: Model {
    /// The model the role's players are checked against.
    type Root: ThingModel;
    /// [`Exact`] or [`Subtypes`].
    type Mode;
}

/// A role whose players may be written as a binding of `Player` in
/// `Mode`: a concrete player as itself, a family only when every concrete
/// model in it plays the role, since TypeDB refuses to write a variable
/// that may hold a non-player.
#[diagnostic::on_unimplemented(
    message = "a binding of `{Player}` cannot be written in this role",
    label = "some concrete model in `{Player}` does not play the role",
    note = "insert one subtype's binding, or match through the family with a condition"
)]
pub trait RoleWritePlayer<Player: ThingModel, Mode> {}

impl<Players, Player> RoleWritePlayer<Player, Exact> for Players
where
    Player: ThingModel,
    Players: RolePlayer<Player>,
{
}

/// A resolver-proven nominal upcast relation.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not `{Target}` or one of its subtypes",
    label = "a field or condition of `{Target}` does not apply to `{Self}`"
)]
pub trait NominalUpcast<Target: Model>: Model {}

/// A resolver-proven specialized-role upcast relation.
pub trait RoleUpcast<ActiveRole, AncestorRole>: Model {}

/// Positive generated evidence that one role token is active on a relation.
///
/// Unlike nominal inheritance, this relation is intentionally subtractive:
/// generated specializing relations do not implement compatibility for the
/// specialized-away ancestor role.
pub trait RoleTokenCompatible<Owner: RelationModel, Players>: RelationModel {}

/// Positive generated evidence that a role's exact player union admits one
/// bound player model.
#[diagnostic::on_unimplemented(
    message = "`{Player}` cannot play this role",
    label = "the role's players are listed in `{Self}`"
)]
pub trait RolePlayer<Player: ThingModel> {}

/// Positive generated evidence that a role admits one binding mode and model.
#[diagnostic::on_unimplemented(
    message = "`{Player}` cannot play this role",
    label = "the role's players are listed in `{Self}`"
)]
pub trait RolePlayerBinding<Player: ThingModel, Mode> {}

impl<Players, Player> RolePlayerBinding<Player, Exact> for Players
where
    Player: ThingModel,
    Players: RolePlayer<Player>,
{
}

/// A schema type/query token branded by its exact owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TypeToken<Owner: Model> {
    type_id_json: &'static str,
    metadata_json: &'static str,
    marker: PhantomData<fn() -> Owner>,
}

impl<Owner: Model> TypeToken<Owner> {
    /// Construct a token from canonical type identity and metadata JSON.
    #[must_use]
    pub const fn new(type_id_json: &'static str, metadata_json: &'static str) -> Self {
        Self {
            type_id_json,
            metadata_json,
            marker: PhantomData,
        }
    }

    /// Return the token's canonical type identity JSON.
    #[must_use]
    pub const fn type_id_json(self) -> &'static str {
        self.type_id_json
    }

    /// Return the token's canonical metadata JSON.
    #[must_use]
    pub const fn metadata_json(self) -> &'static str {
        self.metadata_json
    }
}

/// An owned-field token branded by owner and value model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldToken<Owner: Model, Value> {
    owns_id_json: &'static str,
    metadata_json: &'static str,
    marker: PhantomData<fn() -> (Owner, Value)>,
}

impl<Owner: Model, Value> FieldToken<Owner, Value> {
    /// Construct a token from canonical owns-edge identity and metadata JSON.
    #[must_use]
    pub const fn new(owns_id_json: &'static str, metadata_json: &'static str) -> Self {
        Self {
            owns_id_json,
            metadata_json,
            marker: PhantomData,
        }
    }

    /// Return the token's canonical owns-edge identity JSON.
    #[must_use]
    pub const fn owns_id_json(self) -> &'static str {
        self.owns_id_json
    }

    /// Return the token's canonical metadata JSON.
    #[must_use]
    pub const fn metadata_json(self) -> &'static str {
        self.metadata_json
    }

    /// Borrow both canonical evidence fragments without consuming the token.
    pub(crate) const fn evidence_json(&self) -> (&'static str, &'static str) {
        (self.owns_id_json, self.metadata_json)
    }
}

/// A related-role token branded by owner and exact accepted-player enum.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoleToken<Owner: Model, Players> {
    role_id_json: &'static str,
    metadata_json: &'static str,
    marker: PhantomData<fn() -> (Owner, Players)>,
}

impl<Owner: Model, Players> RoleToken<Owner, Players> {
    /// Construct a token from canonical role identity and metadata JSON.
    #[must_use]
    pub const fn new(role_id_json: &'static str, metadata_json: &'static str) -> Self {
        Self {
            role_id_json,
            metadata_json,
            marker: PhantomData,
        }
    }

    /// Return the token's canonical role identity JSON.
    #[must_use]
    pub const fn role_id_json(self) -> &'static str {
        self.role_id_json
    }

    /// Borrow the canonical role identity JSON without consuming the token.
    pub(crate) const fn role_json(&self) -> &'static str {
        self.role_id_json
    }

    /// Return the token's canonical metadata JSON.
    #[must_use]
    pub const fn metadata_json(self) -> &'static str {
        self.metadata_json
    }
}

/// A playing-fact token branded by player, role owner, and accepted-player enum.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlaysToken<Player: Model, Owner: Model, Players> {
    plays_id_json: &'static str,
    metadata_json: &'static str,
    #[allow(clippy::type_complexity)]
    marker: PhantomData<fn() -> (Player, Owner, Players)>,
}

impl<Player: Model, Owner: Model, Players> PlaysToken<Player, Owner, Players> {
    /// Construct a token from canonical playing identity and metadata JSON.
    #[must_use]
    pub const fn new(plays_id_json: &'static str, metadata_json: &'static str) -> Self {
        Self {
            plays_id_json,
            metadata_json,
            marker: PhantomData,
        }
    }

    /// Return the token's canonical playing identity JSON.
    #[must_use]
    pub const fn plays_id_json(self) -> &'static str {
        self.plays_id_json
    }

    /// Return the token's canonical metadata JSON.
    #[must_use]
    pub const fn metadata_json(self) -> &'static str {
        self.metadata_json
    }
}

/// A typed schema-function token branded by schema `S`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FunctionToken<S: Schema, Arguments, Output> {
    function_id: &'static str,
    metadata_json: &'static str,
    marker: PhantomData<fn(Arguments) -> (S, Output)>,
}

impl<S: Schema, Arguments, Output> FunctionToken<S, Arguments, Output> {
    /// Construct a token from a function identifier and canonical metadata JSON.
    #[must_use]
    pub const fn new(function_id: &'static str, metadata_json: &'static str) -> Self {
        Self {
            function_id,
            metadata_json,
            marker: PhantomData,
        }
    }

    /// Return the schema function identifier to the generated query facade.
    ///
    /// Application code invokes the nominal generated function wrapper rather
    /// than resolving a function by this provider-facing spelling.
    #[doc(hidden)]
    #[must_use]
    pub const fn __function_id(self) -> &'static str {
        self.function_id
    }

    /// Return the token's canonical metadata JSON.
    #[must_use]
    pub const fn metadata_json(self) -> &'static str {
        self.metadata_json
    }
}

/// A typed asynchronous stream result marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stream<T>(PhantomData<fn() -> T>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_scalar_wrappers_do_not_expose_lexical_ordering() {
        let source = include_str!("__codegen.rs");
        let (_, macro_and_invocations) = source
            .split_once("macro_rules! canonical_scalar")
            .expect("canonical scalar macro remains present");
        let (macro_body, _) = macro_and_invocations
            .split_once("canonical_scalar!(\n    Decimal")
            .expect("canonical scalar invocations remain present");
        assert!(macro_body.contains("#[derive(Clone, Debug, Eq, PartialEq, Hash)]"));
        assert!(!macro_body.contains("Ord"));
        assert!(!macro_body.contains("PartialOrd"));
    }

    #[test]
    fn scalar_domain_wrappers_and_validation() {
        let path = ValidationPath::root().join("test");

        let double_ok = CanonicalDouble::try_new(3.125).unwrap();
        assert_eq!(double_ok.get(), 3.125);
        assert_eq!(
            CanonicalDouble::try_new(f64::NAN).unwrap_err().code(),
            "wrong_scalar_domain"
        );
        assert_eq!(
            CanonicalDouble::try_new(f64::INFINITY).unwrap_err().code(),
            "wrong_scalar_domain"
        );
        let neg_zero = CanonicalDouble::try_new(-0.0).unwrap();
        let pos_zero = CanonicalDouble::try_new(0.0).unwrap();
        assert_ne!(neg_zero.to_bits(), pos_zero.to_bits());

        let dec = Decimal::try_new("123.45").unwrap();
        assert_eq!(dec.as_str(), "123.45");
        assert_eq!(
            Decimal::try_new("123.4500").unwrap_err().code(),
            "noncanonical_decimal"
        );

        let date = Date::try_new("2026-07-28").unwrap();
        assert_eq!(date.as_str(), "2026-07-28");
        assert_eq!(
            Date::try_new("2026-7-28").unwrap_err().code(),
            "noncanonical_date"
        );

        let dt = DateTime::try_new("2026-07-28T03:55:00").unwrap();
        assert_eq!(dt.as_str(), "2026-07-28T03:55:00");

        let dtz = DateTimeTz::try_new("2026-07-28T03:55:00Z").unwrap();
        assert_eq!(dtz.as_str(), "2026-07-28T03:55:00Z");
        let named = DateTimeTz::try_new("2026-07-28T03:55:00[Europe/Amsterdam]").unwrap();
        assert_eq!(named.as_str(), "2026-07-28T03:55:00[Europe/Amsterdam]");

        let overlap_earlier = type_bridge_schema::parse_provider_datetime_tz_evidence(
            "2024-10-27T01:30:00+01:00[Europe/London]",
        )
        .unwrap();
        let overlap_later = type_bridge_schema::parse_provider_datetime_tz_evidence(
            "2024-10-27T01:30:00Z[Europe/London]",
        )
        .unwrap();
        let earlier = DateTimeTz::from_canonical(overlap_earlier.clone());
        let later = DateTimeTz::from_canonical(overlap_later.clone());
        assert_eq!(earlier.as_str(), later.as_str());
        assert_ne!(earlier, later);
        assert_eq!(
            EncodedScalar::DateTimeTz(earlier)
                .to_canonical_value(&path)
                .unwrap(),
            type_bridge_contract::value::CanonicalValue::DateTimeTz(overlap_earlier)
        );
        assert_eq!(
            EncodedScalar::DateTimeTz(later)
                .to_canonical_value(&path)
                .unwrap(),
            type_bridge_contract::value::CanonicalValue::DateTimeTz(overlap_later)
        );

        let dur = Duration::try_new("P1D").unwrap();
        assert_eq!(dur.as_str(), "P1D");

        let seq = Sequence::try_new(vec![1, 2], Cardinality::new(1, Some(3)), &path).unwrap();
        assert_eq!(seq.as_slice(), &[1, 2]);

        let seq_err = Sequence::try_new(vec![1, 2, 3, 4], Cardinality::new(1, Some(3)), &path);
        assert_eq!(seq_err.unwrap_err().code(), "cardinality_violation");

        let constraint = ConstraintDescriptor::new(
            Some(EncodedScalar::String("a".to_owned())),
            Some(EncodedScalar::String("z".to_owned())),
            Some("^a.*z$"),
            None,
        );
        let s_val = EncodedScalar::String("abcz".to_owned());
        assert_eq!(constraint.validate(&s_val, &path), Ok(()));
    }
}
