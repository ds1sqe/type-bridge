//! Domain-tagged canonical scalar, cardinality, and annotation values.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::decimal::parse_decimal;
use crate::diagnostic::Diagnostic;
use crate::limits::CodecLimits;
use crate::temporal::{CanonicalDate, CanonicalDateTime, CanonicalDateTimeTz, CanonicalDuration};

/// Validated UTF-8 text bounded by the canonical per-string byte ceiling.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CanonicalString(String);

impl CanonicalString {
    /// Construct canonical text, rejecting values above the byte ceiling.
    pub fn new(value: impl Into<String>) -> Result<Self, Diagnostic> {
        let value = value.into();
        Self::check_length(value.len(), CodecLimits::CANONICAL)?;
        Ok(Self(value))
    }

    /// Construct text under an explicit string and artifact byte budget.
    /// Frozen scalar decoders continue to use [`Self::new`].
    pub fn new_with_limits(
        value: impl Into<String>,
        limits: CodecLimits,
    ) -> Result<Self, Diagnostic> {
        let value = value.into();
        Self::check_length(value.len(), limits).map_err(|error| {
            crate::limits::QueryLimits::annotate_refusal(
                error,
                limits.max_string_bytes.min(limits.max_bytes),
            )
        })?;
        Ok(Self(value))
    }

    /// Recheck existing text against the current caller's byte budgets.
    pub fn validate_limits(&self, limits: CodecLimits) -> Result<(), Diagnostic> {
        Self::check_length(self.0.len(), limits).map_err(|error| {
            crate::limits::QueryLimits::annotate_refusal(
                error,
                limits.max_string_bytes.min(limits.max_bytes),
            )
        })
    }

    fn check_length(actual: usize, limits: CodecLimits) -> Result<(), Diagnostic> {
        let maximum = limits.max_string_bytes.min(limits.max_bytes);
        if actual > maximum {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::CANONICAL_STRING_LIMIT_EXCEEDED,
                "canonical string exceeds the UTF-8 byte ceiling",
            )
            .with_detail("actual_bytes", i64::try_from(actual).unwrap_or(i64::MAX))
            .with_detail("maximum_bytes", i64::try_from(maximum).unwrap_or(i64::MAX)));
        }
        Ok(())
    }

    /// Return the validated text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CanonicalString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for CanonicalString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// A finite IEEE-754 double represented by its exact bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CanonicalDouble(u64);

impl CanonicalDouble {
    /// Construct from a finite double, preserving signed zero and subnormals.
    pub fn new(value: f64) -> Result<Self, Diagnostic> {
        if value.is_finite() {
            Ok(Self(value.to_bits()))
        } else {
            Err(invalid_scalar("double"))
        }
    }
    /// Construct from finite IEEE bits.
    pub fn from_bits(bits: u64) -> Result<Self, Diagnostic> {
        Self::new(f64::from_bits(bits))
    }
    /// Return exact IEEE bits.
    pub const fn bits(self) -> u64 {
        self.0
    }
    /// Return the finite double.
    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
    /// Return fixed-width lowercase hexadecimal bits.
    pub fn bits_hex(self) -> String {
        format!("{:016x}", self.0)
    }
}

/// An owned validated canonical decimal spelling.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecimalValue(String);

impl DecimalValue {
    /// Validate and normalize TypeQL or driver decimal text.
    pub fn new(value: impl AsRef<str>) -> Result<Self, Diagnostic> {
        parse_decimal(value.as_ref())
            .map(|value| Self(value.canonical_string()))
            .ok_or_else(|| invalid_scalar("decimal"))
    }
    /// Return normalized decimal text without the driver suffix.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for DecimalValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl Serialize for DecimalValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}
impl<'de> Deserialize<'de> for DecimalValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

fn invalid_scalar(value_type: &'static str) -> Diagnostic {
    Diagnostic::new(
        crate::error_code::ErrorCode::INVALID_CANONICAL_SCALAR,
        "scalar value is outside its canonical domain",
    )
    .with_detail("value_type", value_type)
}

/// The closed TypeDB value-type vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValueTypeTag {
    /// UTF-8 text.
    String,
    /// Signed 64-bit integer.
    Long,
    /// Finite IEEE-754 binary64.
    Double,
    /// Boolean.
    Boolean,
    /// Gregorian date.
    Date,
    /// Timezone-free date-time.
    DateTime,
    /// Timezone-aware date-time.
    DateTimeTz,
    /// TypeDB decimal.
    Decimal,
    /// TypeDB duration.
    Duration,
    /// TypeDB `vector(length, "float32")`: `length` finite float32
    /// elements, from 1 to 65535. Two lengths are two value types.
    Vector {
        /// The number of elements every value carries.
        length: u16,
    },
}

crate::enum_spellings!(ValueTypeTag, "scalar_domain", canonical {
    "string" => String,
    "long" => Long,
    "double" => Double,
    "boolean" => Boolean,
    "date" => Date,
    "datetime" => DateTime,
    "datetime_tz" => DateTimeTz,
    "decimal" => Decimal,
    "duration" => Duration,
}, aliases {
    // Node 2.2 accepted the TypeQL spelling for this scalar domain.
    "datetime-tz" => DateTimeTz,
}, family Vector => Self::parse_vector);

impl ValueTypeTag {
    /// Return the stable contract spelling.
    pub fn as_str(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Vector { length } => format!(r#"vector({length}, "float32")"#).into(),
            _ => self.scalar_spelling().expect("scalar value type").into(),
        }
    }

    /// Return a vector value type's length.
    pub const fn vector_length(self) -> Option<u16> {
        match self {
            Self::Vector { length } => Some(length),
            _ => None,
        }
    }

    /// Parse TypeDB's vector spelling, `vector(N, "float32")`, with N from
    /// 1 to 65535.
    pub fn parse_vector(value: &str) -> Option<Self> {
        let (length, precision) = value
            .trim()
            .strip_prefix("vector(")?
            .strip_suffix(')')?
            .split_once(',')?;
        let length = length.trim();
        if precision.trim() != "\"float32\"" || !length.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        match length.parse::<u16>() {
            Ok(length) if length > 0 => Some(Self::Vector { length }),
            _ => None,
        }
    }
}

impl fmt::Display for ValueTypeTag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_str())
    }
}

impl Serialize for ValueTypeTag {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.as_str())
    }
}

impl<'de> Deserialize<'de> for ValueTypeTag {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = std::borrow::Cow::<str>::deserialize(deserializer)?;
        // Serde's derive accepted only canonical spellings; keep that.
        value
            .parse::<Self>()
            .ok()
            .filter(|tag| tag.as_str() == value)
            .ok_or_else(|| D::Error::custom(format!("unknown value type `{value}`")))
    }
}

/// A finite float32 vector, stored as its exact IEEE bits so that equality
/// and the canonical bytes keep signed zero apart, as for a double.
///
/// TypeDB has no ordering on vectors; the derived order is only the
/// deterministic representation order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CanonicalVector(Vec<u32>);

impl CanonicalVector {
    /// Construct from 1 to 65535 finite elements.
    pub fn new(elements: impl IntoIterator<Item = f32>) -> Result<Self, Diagnostic> {
        let bits = elements
            .into_iter()
            .map(|element| element.is_finite().then(|| element.to_bits()))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| invalid_scalar("vector"))?;
        if bits.is_empty() || bits.len() > usize::from(u16::MAX) {
            return Err(invalid_scalar("vector"));
        }
        Ok(Self(bits))
    }

    /// Return the number of elements, the length of its value type.
    pub fn length(&self) -> u16 {
        u16::try_from(self.0.len()).expect("the constructor bounds the length")
    }

    /// Return the elements.
    pub fn elements(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.0.iter().map(|bits| f32::from_bits(*bits))
    }

    /// Return the elements' IEEE-754 binary32 bits, in order. A native
    /// binding can lend them as floats without a copy.
    pub fn bits(&self) -> &[u32] {
        &self.0
    }
}

/// A canonical scalar value with an explicit domain tag.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CanonicalValue {
    /// UTF-8 text.
    String(CanonicalString),
    /// Signed 64-bit integer; JSON uses a decimal string.
    Long(i64),
    /// Finite binary64; JSON uses fixed-width IEEE bits.
    Double(CanonicalDouble),
    /// Boolean.
    Boolean(bool),
    /// Date.
    Date(CanonicalDate),
    /// Timezone-free date-time.
    DateTime(CanonicalDateTime),
    /// Timezone-aware date-time.
    DateTimeTz(CanonicalDateTimeTz),
    /// Decimal.
    Decimal(DecimalValue),
    /// Duration.
    Duration(CanonicalDuration),
    /// Float32 vector; JSON uses an array of numbers.
    Vector(CanonicalVector),
}

impl CanonicalValue {
    /// Decode one tagged scalar under explicit string and artifact byte budgets.
    /// Frozen scalar decoders retain their default one-MiB construction policy.
    pub fn from_json_with_limits(
        value: serde_json::Value,
        limits: CodecLimits,
    ) -> Result<Self, Diagnostic> {
        if value.get("kind").and_then(serde_json::Value::as_str) == Some("string") {
            #[derive(Deserialize)]
            #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
            enum StringWire {
                String { value: String },
            }
            let StringWire::String { value } = serde_json::from_value(value).map_err(|_| {
                Diagnostic::new(
                    crate::error_code::ErrorCode::INVALID_CANONICAL_VALUE,
                    "invalid string scalar",
                )
            })?;
            CanonicalString::new_with_limits(value, limits).map(Self::String)
        } else {
            serde_json::from_value(value).map_err(|_| {
                Diagnostic::new(
                    crate::error_code::ErrorCode::INVALID_CANONICAL_VALUE,
                    "invalid canonical scalar",
                )
            })
        }
    }

    /// Return the closed scalar-domain tag.
    pub fn value_type(&self) -> ValueTypeTag {
        match self {
            Self::String(_) => ValueTypeTag::String,
            Self::Long(_) => ValueTypeTag::Long,
            Self::Double(_) => ValueTypeTag::Double,
            Self::Boolean(_) => ValueTypeTag::Boolean,
            Self::Date(_) => ValueTypeTag::Date,
            Self::DateTime(_) => ValueTypeTag::DateTime,
            Self::DateTimeTz(_) => ValueTypeTag::DateTimeTz,
            Self::Decimal(_) => ValueTypeTag::Decimal,
            Self::Duration(_) => ValueTypeTag::Duration,
            Self::Vector(value) => ValueTypeTag::Vector {
                length: value.length(),
            },
        }
    }

    /// Compare values within one scalar domain by provider semantics.
    ///
    /// This is deliberately separate from representation `Ord`, which remains
    /// the deterministic identity order used by canonical sets and bytes.
    /// Compare values only when both belong to the same semantic scalar domain.
    ///
    /// Returns `None` for different domains or a domain without semantic ordering.
    pub fn semantic_cmp_same_domain(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::String(left), Self::String(right)) => Some(left.cmp(right)),
            (Self::Long(left), Self::Long(right)) => Some(left.cmp(right)),
            (Self::Double(left), Self::Double(right)) => left.get().partial_cmp(&right.get()),
            (Self::Boolean(left), Self::Boolean(right)) => Some(left.cmp(right)),
            (Self::Date(left), Self::Date(right)) => Some(left.cmp(right)),
            (Self::DateTime(left), Self::DateTime(right)) => Some(left.cmp(right)),
            (Self::DateTimeTz(left), Self::DateTimeTz(right)) => Some(
                left.semantic_utc_nanoseconds()
                    .cmp(&right.semantic_utc_nanoseconds()),
            ),
            (Self::Decimal(left), Self::Decimal(right)) => {
                let left = parse_decimal(left.as_str()).expect("DecimalValue is always validated");
                let right =
                    parse_decimal(right.as_str()).expect("DecimalValue is always validated");
                Some(left.compare(&right))
            }
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ValueWire {
    String {
        value: CanonicalString,
    },
    Long {
        value: String,
    },
    Double {
        bits: String,
    },
    Boolean {
        value: bool,
    },
    Date {
        value: CanonicalDate,
    },
    #[serde(rename = "datetime")]
    DateTime {
        value: CanonicalDateTime,
    },
    #[serde(rename = "datetime_tz")]
    DateTimeTz {
        value: CanonicalDateTimeTz,
    },
    Decimal {
        value: DecimalValue,
    },
    Duration {
        value: CanonicalDuration,
    },
    // Each element as the double it widens to, the text TypeDB prints. A
    // `Number`, not an `f64`, so that a tagged decode also works where
    // `serde_json` keeps numbers as text (`arbitrary_precision`).
    Vector {
        value: Vec<serde_json::Number>,
    },
}

impl Serialize for CanonicalValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let wire = match self {
            Self::String(value) => ValueWire::String {
                value: value.clone(),
            },
            Self::Long(value) => ValueWire::Long {
                value: value.to_string(),
            },
            Self::Double(value) => ValueWire::Double {
                bits: value.bits_hex(),
            },
            Self::Boolean(value) => ValueWire::Boolean { value: *value },
            Self::Date(value) => ValueWire::Date { value: *value },
            Self::DateTime(value) => ValueWire::DateTime { value: *value },
            Self::DateTimeTz(value) => ValueWire::DateTimeTz {
                value: value.clone(),
            },
            Self::Decimal(value) => ValueWire::Decimal {
                value: value.clone(),
            },
            Self::Duration(value) => ValueWire::Duration { value: *value },
            Self::Vector(value) => ValueWire::Vector {
                value: value
                    .elements()
                    .map(|element| {
                        serde_json::Number::from_f64(f64::from(element))
                            .expect("a canonical vector's elements are finite")
                    })
                    .collect(),
            },
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CanonicalValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match ValueWire::deserialize(deserializer)? {
            ValueWire::String { value } => Ok(Self::String(value)),
            ValueWire::Boolean { value } => Ok(Self::Boolean(value)),
            ValueWire::Date { value } => Ok(Self::Date(value)),
            ValueWire::DateTime { value } => Ok(Self::DateTime(value)),
            ValueWire::DateTimeTz { value } => Ok(Self::DateTimeTz(value)),
            ValueWire::Decimal { value } => Ok(Self::Decimal(value)),
            ValueWire::Duration { value } => Ok(Self::Duration(value)),
            // A double rounds to the nearest float32, as TypeDB rounds it.
            ValueWire::Vector { value } => value
                .iter()
                .map(|element| element.as_f64().map(|element| element as f32))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| D::Error::custom("a vector element is not a number"))
                .and_then(|elements| CanonicalVector::new(elements).map_err(D::Error::custom))
                .map(Self::Vector),
            ValueWire::Long { value } => {
                let parsed = value.parse::<i64>().map_err(D::Error::custom)?;
                if parsed.to_string() != value {
                    return Err(D::Error::custom("long value is not canonical"));
                }
                Ok(Self::Long(parsed))
            }
            ValueWire::Double { bits } => {
                if bits.len() != 16
                    || bits
                        .bytes()
                        .any(|b| !b.is_ascii_digit() && !(b'a'..=b'f').contains(&b))
                {
                    return Err(D::Error::custom(
                        "double bits are not canonical lowercase hex",
                    ));
                }
                let bits = u64::from_str_radix(&bits, 16).map_err(D::Error::custom)?;
                CanonicalDouble::from_bits(bits)
                    .map(Self::Double)
                    .map_err(D::Error::custom)
            }
        }
    }
}

/// A validated cardinality. `None` means an unbounded maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cardinality {
    min: u64,
    max: Option<u64>,
}

impl Cardinality {
    /// Construct a cardinality, rejecting inverted and exact-zero ranges.
    pub fn new(min: u64, max: Option<u64>) -> Result<Self, Diagnostic> {
        if max.is_some_and(|max| max < min || max == 0) {
            Err(Diagnostic::new(
                crate::error_code::ErrorCode::INVALID_CARDINALITY,
                "cardinality maximum is below its minimum or exactly zero",
            ))
        } else {
            Ok(Self { min, max })
        }
    }
    /// Return the minimum.
    pub const fn min(self) -> u64 {
        self.min
    }
    /// Return the optional finite maximum.
    pub const fn max(self) -> Option<u64> {
        self.max
    }
}

#[derive(Serialize, Deserialize)]
struct CardinalityWire {
    kind: CardinalityKind,
    min: String,
    max: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CardinalityKind {
    Cardinality,
}

impl Serialize for Cardinality {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        CardinalityWire {
            kind: CardinalityKind::Cardinality,
            min: self.min.to_string(),
            max: self
                .max
                .map_or_else(|| "unbounded".to_owned(), |max| max.to_string()),
        }
        .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for Cardinality {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = CardinalityWire::deserialize(deserializer)?;
        let min = wire.min.parse::<u64>().map_err(D::Error::custom)?;
        if min.to_string() != wire.min {
            return Err(D::Error::custom("cardinality minimum is not canonical"));
        }
        let max = if wire.max == "unbounded" {
            None
        } else {
            let max = wire.max.parse::<u64>().map_err(D::Error::custom)?;
            if max.to_string() != wire.max {
                return Err(D::Error::custom("cardinality maximum is not canonical"));
            }
            Some(max)
        };
        Self::new(min, max).map_err(D::Error::custom)
    }
}

/// A generic canonical annotation value without freezing annotation fact DTOs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum AnnotationValue {
    /// Marker annotation with no payload.
    Unit,
    /// One scalar payload.
    Scalar(CanonicalValue),
    /// A semantically ordered scalar sequence.
    Ordered(Vec<CanonicalValue>),
    /// A semantically unordered deterministically sorted scalar set.
    Unordered(BTreeSet<CanonicalValue>),
    /// A cardinality payload.
    Cardinality(Cardinality),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::MAX_CANONICAL_STRING_BYTES;

    #[test]
    fn long_decimal_double_and_cardinality_have_binding_safe_shapes() {
        assert_eq!(
            serde_json::to_string(&CanonicalValue::Long(9_007_199_254_740_993)).unwrap(),
            r#"{"kind":"long","value":"9007199254740993"}"#
        );
        let decimal = CanonicalValue::Decimal(DecimalValue::new("+001.2300dec").unwrap());
        assert_eq!(
            serde_json::to_string(&decimal).unwrap(),
            r#"{"kind":"decimal","value":"1.23"}"#
        );
        let negative_zero = CanonicalValue::Double(CanonicalDouble::new(-0.0).unwrap());
        assert_eq!(
            serde_json::to_string(&negative_zero).unwrap(),
            r#"{"kind":"double","bits":"8000000000000000"}"#
        );
        assert!(Cardinality::new(0, Some(0)).is_err());
    }

    /// Coke's embedding is a `vector(4, "float32")`: the tag spells it as
    /// TypeDB does, the value travels as the doubles TypeDB prints and comes
    /// back with the same bits, and every older kind keeps its bytes.
    #[test]
    fn a_vector_is_one_more_value_kind_and_older_kinds_keep_their_bytes() {
        let tag: ValueTypeTag = r#"vector(4, "float32")"#.parse().unwrap();
        assert_eq!(tag, ValueTypeTag::Vector { length: 4 });
        assert_eq!(
            serde_json::to_string(&tag).unwrap(),
            r#""vector(4, \"float32\")""#
        );
        for refused in [
            r#"vector(0, "float32")"#,
            r#"vector(65536, "float32")"#,
            "vector(4)",
        ] {
            assert!(refused.parse::<ValueTypeTag>().is_err(), "{refused}");
        }
        assert_eq!(
            serde_json::to_string(&ValueTypeTag::DateTimeTz).unwrap(),
            r#""datetime_tz""#
        );
        // The wire takes only the canonical spellings.
        for alias in [r#""datetime-tz""#, r#""vector( 04 ,\"float32\")""#] {
            assert!(
                serde_json::from_str::<ValueTypeTag>(alias).is_err(),
                "{alias}"
            );
        }

        let coke = CanonicalValue::Vector(CanonicalVector::new([0.9, -0.0, 0.0, 1.0]).unwrap());
        assert_eq!(coke.value_type(), tag);
        let bytes = crate::codec::to_canonical_json(&coke).unwrap();
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            r#"{"kind":"vector","value":[0.8999999761581421,-0.0,0.0,1.0]}"#
        );
        assert_eq!(
            crate::codec::from_canonical_json::<CanonicalValue>(&bytes).unwrap(),
            coke
        );
        // Negative zero, the smallest subnormal and the largest float32
        // keep their bits through the canonical bytes.
        let awkward = CanonicalValue::Vector(
            CanonicalVector::new([-0.0, f32::from_bits(1), f32::MAX]).unwrap(),
        );
        let bytes = crate::codec::to_canonical_json(&awkward).unwrap();
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            r#"{"kind":"vector","value":[-0.0,1.401298464324817e-45,3.4028234663852886e+38]}"#
        );
        assert_eq!(
            crate::codec::from_canonical_json::<CanonicalValue>(&bytes).unwrap(),
            awkward
        );
        // A double rounds to the nearest float32, as TypeDB rounds it; one
        // past float32's range or no element at all is refused.
        assert_eq!(
            serde_json::from_str::<CanonicalValue>(r#"{"kind":"vector","value":[0.9,-0.0,0,1]}"#)
                .unwrap(),
            coke
        );
        for refused in [r#"[1e39]"#, "[]"] {
            let wire = format!(r#"{{"kind":"vector","value":{refused}}}"#);
            assert!(
                serde_json::from_str::<CanonicalValue>(&wire).is_err(),
                "{refused}"
            );
        }

        let older = [
            (
                CanonicalValue::Boolean(true),
                r#"{"kind":"boolean","value":true}"#,
            ),
            (
                CanonicalValue::Date("2026-12-09".parse().unwrap()),
                r#"{"kind":"date","value":"2026-12-09"}"#,
            ),
            (
                CanonicalValue::DateTime("2026-12-09T10:30:00".parse().unwrap()),
                r#"{"kind":"datetime","value":"2026-12-09T10:30:00"}"#,
            ),
            (
                CanonicalValue::Duration("PT1.5S".parse().unwrap()),
                r#"{"kind":"duration","value":"PT1.5S"}"#,
            ),
        ];
        for (value, expected) in older {
            assert_eq!(
                String::from_utf8(crate::codec::to_canonical_json(&value).unwrap()).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn double_policy_rejects_nonfinite_and_preserves_exact_finite_bits() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(CanonicalDouble::new(value).is_err());
        }

        let positive_zero = CanonicalDouble::new(0.0).unwrap();
        let negative_zero = CanonicalDouble::new(-0.0).unwrap();
        assert_ne!(positive_zero, negative_zero);

        for bits in [0, 0x8000_0000_0000_0000, 1] {
            let value = CanonicalValue::Double(CanonicalDouble::from_bits(bits).unwrap());
            let bytes = serde_json::to_vec(&value).unwrap();
            assert_eq!(
                serde_json::from_slice::<CanonicalValue>(&bytes).unwrap(),
                value,
            );
        }

        assert!(
            serde_json::from_str::<CanonicalValue>(
                r#"{"kind":"double","bits":"7ff0000000000000"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn canonical_strings_enforce_the_byte_limit_without_changing_wire_shape() {
        let boundary = CanonicalString::new("x".repeat(MAX_CANONICAL_STRING_BYTES)).unwrap();
        assert_eq!(boundary.as_str().len(), MAX_CANONICAL_STRING_BYTES);
        let error = CanonicalString::new("x".repeat(MAX_CANONICAL_STRING_BYTES + 1)).unwrap_err();
        assert_eq!(
            error.category(),
            crate::error_code::ErrorCategory::ResourceLimit
        );
        assert_eq!(error.code().as_str(), "canonical_string_limit_exceeded");
        assert_eq!(
            serde_json::to_string(&CanonicalValue::String(
                CanonicalString::new("text").unwrap()
            ))
            .unwrap(),
            r#"{"kind":"string","value":"text"}"#,
        );
    }

    #[test]
    fn semantic_order_is_numeric_and_distinct_from_representation_order() {
        let decimal_two = CanonicalValue::Decimal(DecimalValue::new("2").unwrap());
        let decimal_ten = CanonicalValue::Decimal(DecimalValue::new("10").unwrap());
        assert_eq!(
            decimal_two.semantic_cmp_same_domain(&decimal_ten),
            Some(Ordering::Less)
        );

        let negative_zero = CanonicalValue::Double(CanonicalDouble::new(-0.0).unwrap());
        let positive_zero = CanonicalValue::Double(CanonicalDouble::new(0.0).unwrap());
        assert_ne!(negative_zero, positive_zero);
        assert_eq!(
            negative_zero.semantic_cmp_same_domain(&positive_zero),
            Some(Ordering::Equal)
        );

        assert_eq!(
            CanonicalValue::Long(-10).semantic_cmp_same_domain(&CanonicalValue::Long(-2)),
            Some(Ordering::Less),
        );
        assert_eq!(
            CanonicalValue::String(CanonicalString::new("alpha").unwrap())
                .semantic_cmp_same_domain(&CanonicalValue::String(
                    CanonicalString::new("beta").unwrap()
                ),),
            Some(Ordering::Less),
        );
        assert_eq!(
            CanonicalValue::Long(1).semantic_cmp_same_domain(&CanonicalValue::Double(
                CanonicalDouble::new(1.0).unwrap()
            )),
            None,
        );
    }
}
