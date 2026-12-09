//! One value in JSON, spelled as TypeDB's `fetch` prints it.
//!
//! The TypeQL grammar lives in this crate, so the codec does too: loading a
//! value is parsing a TypeQL literal and applying TypeDB's own casts.

use serde_json::value::RawValue;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::temporal::{
    CanonicalDateTime, CanonicalDateTimeTz, CanonicalDuration, CanonicalTime, TimeZoneDesignator,
};
use type_bridge_contract::value::{
    CanonicalDouble, CanonicalString, CanonicalValue, DecimalValue, ValueTypeTag,
};
use typeql::value::Literal;

use crate::literal::canonical_literal;

/// Parse one JSON value for a field whose value type is `value_type`.
///
/// The JSON type is the one `fetch` prints for the value type: a boolean, a
/// number for integer and double, a string for the others. Its text is any
/// TypeQL literal TypeDB stores in that value type, so `fetch`'s own text
/// loads (`"1.25dec"`, `"P1Y2M3DT4H5M6.789000000S"`) and so does `"P5W"` or
/// `"2026-12-09T10:15:30Z"`. TypeDB's casts apply: an integer is stored in
/// a double or a decimal, a date in a datetime at midnight. A named-zone
/// datetime also loads in the offset-and-zone form [`print_json_value`]
/// writes. Numbers are parsed from their JSON digits, never through `f64`
/// first, so every `i64` is exact.
pub fn parse_json_value(
    value_type: ValueTypeTag,
    json: &RawValue,
) -> Result<CanonicalValue, Diagnostic> {
    let text = json.get();
    match (value_type, text.as_bytes().first()) {
        (ValueTypeTag::Boolean, Some(b't' | b'f')) => Ok(CanonicalValue::Boolean(text == "true")),
        (ValueTypeTag::Long | ValueTypeTag::Double, Some(b'-' | b'0'..=b'9')) => {
            literal(value_type, text)
        }
        (ValueTypeTag::String, Some(b'"')) => CanonicalString::new(json_string(value_type, json)?)
            .map(CanonicalValue::String)
            .map_err(|error| invalid(value_type, error.message())),
        (ValueTypeTag::DateTimeTz, Some(b'"')) if text.ends_with("]\"") => {
            type_bridge_schema::parse_provider_datetime_tz_evidence(&json_string(value_type, json)?)
                .map(CanonicalValue::DateTimeTz)
                .map_err(|error| invalid(value_type, error.message()))
        }
        (
            ValueTypeTag::Decimal
            | ValueTypeTag::Date
            | ValueTypeTag::DateTime
            | ValueTypeTag::DateTimeTz
            | ValueTypeTag::Duration,
            Some(b'"'),
        ) => literal(value_type, &json_string(value_type, json)?),
        _ => Err(invalid(
            value_type,
            "the JSON type is not the one fetch prints for this value type",
        )),
    }
}

/// Print one value as the JSON `fetch` prints for it.
///
/// The one difference from `fetch`: a datetime with a named zone prints
/// its offset beside the zone (`2026-10-25T01:30:00+01:00[Europe/London]`),
/// because `fetch`'s `<local> <zone>` cannot tell apart the two instants
/// of a daylight-saving fall-back hour.
#[must_use]
pub fn print_json_value(value: &CanonicalValue) -> String {
    match value {
        CanonicalValue::Boolean(value) => value.to_string(),
        CanonicalValue::Long(value) => value.to_string(),
        CanonicalValue::Double(value) => fetch_double(*value),
        CanonicalValue::String(value) => quoted(value.as_str()),
        CanonicalValue::Decimal(value) => fetch_decimal(value),
        CanonicalValue::Date(value) => quoted(&value.to_string()),
        CanonicalValue::DateTime(value) => quoted(&fetch_datetime(*value)),
        CanonicalValue::DateTimeTz(value) => quoted(&fetch_datetime_tz(value)),
        CanonicalValue::Duration(value) => quoted(&fetch_duration(*value)),
    }
}

fn literal(value_type: ValueTypeTag, text: &str) -> Result<CanonicalValue, Diagnostic> {
    let inner = typeql::parse_value(text)
        .map_err(|_| invalid(value_type, "the text is not a TypeQL literal"))?;
    let value = canonical_literal(&Literal { span: None, inner })
        .map_err(|error| invalid(value_type, error.message()))?;
    cast(value_type, value)
}

/// The casts TypeDB applies when a literal of one value type is written to
/// an attribute of another; every other pair it refuses (`DVL15`).
fn cast(value_type: ValueTypeTag, value: CanonicalValue) -> Result<CanonicalValue, Diagnostic> {
    let refused = || {
        invalid(
            value_type,
            "TypeDB does not store a literal of this value type here",
        )
    };
    match (value_type, value) {
        (value_type, value) if value.value_type() == value_type => Ok(value),
        (ValueTypeTag::Double, CanonicalValue::Long(value)) => double(value_type, value as f64),
        (ValueTypeTag::Double, CanonicalValue::Decimal(value)) => {
            double(value_type, value.as_str().parse().map_err(|_| refused())?)
        }
        (ValueTypeTag::Decimal, CanonicalValue::Long(value)) => {
            DecimalValue::new(value.to_string())
                .map(CanonicalValue::Decimal)
                .map_err(|_| refused())
        }
        (ValueTypeTag::DateTime, CanonicalValue::Date(date)) => Ok(CanonicalValue::DateTime(
            CanonicalDateTime::new(date, CanonicalTime::new(0, 0, 0, 0).map_err(|_| refused())?),
        )),
        _ => Err(refused()),
    }
}

fn double(value_type: ValueTypeTag, value: f64) -> Result<CanonicalValue, Diagnostic> {
    CanonicalDouble::new(value)
        .map(CanonicalValue::Double)
        .map_err(|error| invalid(value_type, error.message()))
}

fn json_string(value_type: ValueTypeTag, json: &RawValue) -> Result<String, Diagnostic> {
    serde_json::from_str(json.get())
        .map_err(|_| invalid(value_type, "the JSON string is malformed"))
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string always serializes to JSON")
}

/// TypeDB prints a double with `serde_json`, as this does: the shortest
/// text that reads back to the same double (`1e+300`, `1e-6`, `0.00001`).
fn fetch_double(value: CanonicalDouble) -> String {
    serde_json::to_string(&value.get()).expect("a finite double serializes")
}

fn fetch_decimal(value: &DecimalValue) -> String {
    let text = value.as_str();
    if text.contains('.') {
        format!("\"{text}dec\"")
    } else {
        format!("\"{text}.0dec\"")
    }
}

/// `fetch` prints every second and nine fraction digits.
fn fetch_datetime(value: CanonicalDateTime) -> String {
    let (hour, minute, second, nanosecond) = value.time().components();
    format!(
        "{}T{hour:02}:{minute:02}:{second:02}.{nanosecond:09}",
        value.date()
    )
}

fn fetch_datetime_tz(value: &CanonicalDateTimeTz) -> String {
    let offset = match value.zone() {
        TimeZoneDesignator::Named(_) => {
            return type_bridge_schema::format_provider_datetime_tz_evidence(value);
        }
        TimeZoneDesignator::Utc => 0,
        TimeZoneDesignator::OffsetSeconds(seconds) => *seconds,
    };
    let sign = if offset < 0 { '-' } else { '+' };
    let absolute = offset.unsigned_abs();
    let (hours, minutes, seconds) = (absolute / 3_600, absolute % 3_600 / 60, absolute % 60);
    let local = fetch_datetime(value.local());
    if seconds == 0 {
        format!("{local}{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{local}{sign}{hours:02}:{minutes:02}:{seconds:02}")
    }
}

/// `fetch` folds months into years and seconds into hours and minutes, but
/// never days into months or hours into days.
fn fetch_duration(value: CanonicalDuration) -> String {
    let (negative, months, days, seconds, nanosecond) = value.components();
    let mut text = String::from(if negative { "-P" } else { "P" });
    for (amount, unit) in [(months / 12, 'Y'), (months % 12, 'M'), (days, 'D')] {
        if amount != 0 {
            text.push_str(&format!("{amount}{unit}"));
        }
    }
    if seconds != 0 || nanosecond != 0 {
        text.push('T');
        for (amount, unit) in [(seconds / 3_600, 'H'), (seconds % 3_600 / 60, 'M')] {
            if amount != 0 {
                text.push_str(&format!("{amount}{unit}"));
            }
        }
        match (seconds % 60, nanosecond) {
            (0, 0) => {}
            (second, 0) => text.push_str(&format!("{second}S")),
            (second, nanosecond) => text.push_str(&format!("{second}.{nanosecond:09}S")),
        }
    }
    if text.ends_with('P') {
        text.push_str("T0S");
    }
    text
}

fn invalid(value_type: ValueTypeTag, reason: &str) -> Diagnostic {
    Diagnostic::new(ErrorCode::JSON_VALUE_INVALID, reason)
        .with_detail("value_type", value_type.as_str())
}
