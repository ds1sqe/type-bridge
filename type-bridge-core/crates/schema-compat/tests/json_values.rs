//! The shop's values in JSON, as TypeDB 3.16.0-rc0 prints them.
//!
//! The STORED and REFUSED rows were measured on 3.16.0-rc0: the shop wrote the
//! literal with `insert $x isa item, has <attribute> <literal>;` and read
//! it back with `match ...; fetch { "v": $x.<attribute> };` over HTTP. A
//! row holds the literal as JSON (a number, or a string holding the
//! literal) and the exact text `fetch` printed. The claims: the literal
//! loads, `fetch`'s text loads to the same value, and printing that value
//! gives `fetch`'s text byte for byte. A literal TypeDB refused is refused.

use serde_json::value::RawValue;
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};
use type_bridge_schema_compat::{parse_json_value, print_json_value};

use ValueTypeTag::{
    Boolean, Date, DateTime, DateTimeTz, Decimal, Double, Duration, Long, String as Text,
};

fn raw(json: &str) -> Box<RawValue> {
    RawValue::from_string(json.to_owned()).expect("the row is JSON")
}

fn load(value_type: ValueTypeTag, json: &str) -> CanonicalValue {
    parse_json_value(value_type, &raw(json))
        .unwrap_or_else(|error| panic!("{value_type:?} {json} should load: {error}"))
}

/// (value type, the literal written, what fetch printed)
const STORED: &[(ValueTypeTag, &str, &str)] = &[
    (Boolean, "true", "true"),
    (Boolean, "false", "false"),
    (Long, "19", "19"),
    (Long, "9007199254740993", "9007199254740993"),
    (Long, "-9223372036854775808", "-9223372036854775808"),
    (Long, "9223372036854775807", "9223372036854775807"),
    (Double, "0.5", "0.5"),
    (Double, "-0.0", "-0.0"),
    (Double, "1e300", "1e+300"),
    (Double, "1E300", "1e+300"),
    (Double, "1e+5", "100000.0"),
    (Double, "1.25e2", "125.0"),
    (Double, "1e21", "1e+21"),
    (Double, "1e16", "1e+16"),
    (Double, "1e15", "1000000000000000.0"),
    (Double, "2.5e15", "2500000000000000.0"),
    (Double, "1234567890123456.7", "1234567890123456.8"),
    (Double, "12345678901234567890.0", "1.2345678901234567e+19"),
    (Double, "1.7976931348623157e308", "1.7976931348623157e+308"),
    (Double, "0.1", "0.1"),
    (Double, "0.0001", "0.0001"),
    (Double, "0.00001", "0.00001"),
    (Double, "0.000001", "1e-6"),
    (Double, "1.5e-10", "1.5e-10"),
    (Double, "5e-324", "5e-324"),
    (Double, "4.9e-325", "0.0"),
    (Double, "0.30000000000000004", "0.30000000000000004"),
    // TypeDB stores an integer literal in a double attribute.
    (Double, "1", "1.0"),
    (Double, "-7", "-7.0"),
    (Double, "9007199254740993", "9007199254740992.0"),
    (Double, "-9223372036854775808", "-9.223372036854776e+18"),
    (Decimal, r#""1.25dec""#, r#""1.25dec""#),
    (Decimal, r#""1.250dec""#, r#""1.25dec""#),
    (Decimal, r#""5dec""#, r#""5.0dec""#),
    (Decimal, r#""100dec""#, r#""100.0dec""#),
    (Decimal, r#""-0.0dec""#, r#""0.0dec""#),
    (Decimal, r#""-1.5dec""#, r#""-1.5dec""#),
    (Decimal, r#""+1.5dec""#, r#""1.5dec""#),
    (Decimal, r#""007.5dec""#, r#""7.5dec""#),
    (
        Decimal,
        r#""9223372036854775807.9999999999999999999dec""#,
        r#""9223372036854775807.9999999999999999999dec""#,
    ),
    (
        Decimal,
        r#""-0.000000000000000001dec""#,
        r#""-0.000000000000000001dec""#,
    ),
    // ... and an integer literal in a decimal attribute.
    (Decimal, r#""5""#, r#""5.0dec""#),
    (
        Decimal,
        r#""-9223372036854775808""#,
        r#""-9223372036854775808.0dec""#,
    ),
    (Date, r#""2026-12-09""#, r#""2026-12-09""#),
    (Date, r#""-0005-03-01""#, r#""-0005-03-01""#),
    (Date, r#""0000-01-01""#, r#""0000-01-01""#),
    (Date, r#""0001-01-01""#, r#""0001-01-01""#),
    (Date, r#""9999-12-31""#, r#""9999-12-31""#),
    (Date, r#""+10000-01-01""#, r#""+10000-01-01""#),
    (
        DateTime,
        r#""2026-12-09T10:15""#,
        r#""2026-12-09T10:15:00.000000000""#,
    ),
    (
        DateTime,
        r#""2026-12-09T10:15:30.5""#,
        r#""2026-12-09T10:15:30.500000000""#,
    ),
    (
        DateTime,
        r#""2026-12-09T10:15:30.000000001""#,
        r#""2026-12-09T10:15:30.000000001""#,
    ),
    (
        DateTime,
        r#""-0005-03-01T00:00:00""#,
        r#""-0005-03-01T00:00:00.000000000""#,
    ),
    // ... and a date literal in a datetime attribute, at midnight.
    (
        DateTime,
        r#""2026-12-09""#,
        r#""2026-12-09T00:00:00.000000000""#,
    ),
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30+05:30""#,
        r#""2026-12-09T10:15:30.000000000+05:30""#,
    ),
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30-03:30""#,
        r#""2026-12-09T10:15:30.000000000-03:30""#,
    ),
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30+0530""#,
        r#""2026-12-09T10:15:30.000000000+05:30""#,
    ),
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30Z""#,
        r#""2026-12-09T10:15:30.000000000+00:00""#,
    ),
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30-00:00""#,
        r#""2026-12-09T10:15:30.000000000+00:00""#,
    ),
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30.5+09:00""#,
        r#""2026-12-09T10:15:30.500000000+09:00""#,
    ),
    (Duration, r#""P14M""#, r#""P1Y2M""#),
    (Duration, r#""P12M""#, r#""P1Y""#),
    (Duration, r#""P400D""#, r#""P400D""#),
    (Duration, r#""P35D""#, r#""P35D""#),
    (Duration, r#""P1M""#, r#""P1M""#),
    (Duration, r#""PT0S""#, r#""PT0S""#),
    (Duration, r#""P1W""#, r#""P7D""#),
    (Duration, r#""P1Y1D""#, r#""P1Y1D""#),
    (Duration, r#""PT3600S""#, r#""PT1H""#),
    (Duration, r#""PT3601S""#, r#""PT1H1S""#),
    (Duration, r#""PT60S""#, r#""PT1M""#),
    (Duration, r#""PT61S""#, r#""PT1M1S""#),
    (Duration, r#""PT90M""#, r#""PT1H30M""#),
    (Duration, r#""PT25H""#, r#""PT25H""#),
    (Duration, r#""P1DT1H""#, r#""P1DT1H""#),
    (Duration, r#""P1MT1S""#, r#""P1MT1S""#),
    (Duration, r#""P1DT0S""#, r#""P1D""#),
    (Duration, r#""P0D""#, r#""PT0S""#),
    (Duration, r#""PT0.5S""#, r#""PT0.500000000S""#),
    (Duration, r#""PT3600.5S""#, r#""PT1H0.500000000S""#),
    (Duration, r#""PT0.000000001S""#, r#""PT0.000000001S""#),
    // TypeDB truncates seconds past nine fraction digits.
    (Duration, r#""PT0.1234567899S""#, r#""PT0.123456789S""#),
    (Duration, r#""PT1.9999999999S""#, r#""PT1.999999999S""#),
    (Duration, r#""PT0.0000000009S""#, r#""PT0S""#),
    (
        Duration,
        r#""P1DT0.12345678912345S""#,
        r#""P1DT0.123456789S""#,
    ),
    (
        Duration,
        r#""P1Y2M3DT4H5M6.789S""#,
        r#""P1Y2M3DT4H5M6.789000000S""#,
    ),
    (Text, r#""tab\there""#, r#""tab\there""#),
    (Text, r#""ctl\u0001x""#, r#""ctl\u0001x""#),
    (Text, r#""slash/back\\""#, r#""slash/back\\""#),
    (Text, r#""del\u007f""#, "\"del\u{7f}\""),
    (Text, r#""line   sep""#, "\"line \u{2028} sep\""),
];

#[test]
fn what_the_shop_stored_loads_and_prints_as_fetch_printed_it() {
    for &(value_type, written, fetched) in STORED {
        let from_literal = load(value_type, written);
        let from_fetch = load(value_type, fetched);
        assert_eq!(from_literal, from_fetch, "{value_type:?} {written}");
        assert_eq!(
            print_json_value(&from_fetch),
            fetched,
            "{value_type:?} {written}"
        );
    }
}

/// (value type, the text, the core's code). The comment is TypeDB's answer
/// to the same literal; a row without a TypeDB code is one TypeDB stores
/// and the loader refuses, as noted.
const REFUSED: &[(ValueTypeTag, &str, &str)] = &[
    (Long, "9223372036854775808", "invalid_typeql_integer"), // LIT11
    (Long, "1.0", "json_value_invalid"),                     // DVL15
    (Long, "1e3", "json_value_invalid"),                     // DVL15
    (Double, "1e400", "invalid_typeql_double"),              // LIT11
    (Decimal, r#""1.25""#, "json_value_invalid"),            // DVL15
    (Decimal, r#""1e2dec""#, "json_value_invalid"),          // TQL03
    (
        Decimal,
        r#""1.12345678901234567891dec""#,
        "invalid_typeql_decimal",
    ), // LIT1
    (
        Decimal,
        r#""-9223372036854775808.0000000000000000001dec""#,
        "invalid_typeql_decimal",
    ), // LIT1
    (Date, r#""2026-12-09T00:00:00""#, "json_value_invalid"), // DVL15
    (DateTime, r#""2026-12-09T10:15:30Z""#, "json_value_invalid"), // DVL15
    (DateTimeTz, r#""2026-12-09T10:15:30""#, "json_value_invalid"), // DVL15
    (DateTimeTz, r#""2026-12-09""#, "json_value_invalid"),   // DVL15
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30+05""#,
        "invalid_typeql_datetime_tz",
    ), // LIT8
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30 asia/seoul""#,
        "json_value_invalid",
    ), // TQL03
    (
        DateTimeTz,
        r#""2026-10-25T01:30:00 Europe/London""#,
        "ambiguous_named_timezone_local_datetime",
    ), // LIT9
    (
        DateTimeTz,
        r#""2026-03-29T01:30:00 Europe/London""#,
        "nonexistent_named_timezone_local_datetime",
    ), // LIT10
    (Duration, r#""PT1.5M""#, "json_value_invalid"),         // TQL03
    // Stored as PT0.290448384S: TypeDB wraps past u64 nanoseconds.
    (
        Duration,
        r#""PT18446744074S""#,
        "provider_duration_out_of_range",
    ),
    // Stored as -5.0dec and 5.0dec: TypeQL skips whitespace and comments
    // around a literal; fetch never prints them.
    (Decimal, r#""- 5dec""#, "json_value_invalid"),
    (Decimal, r#"" 5dec""#, "json_value_invalid"),
    (Decimal, r#""5dec #c""#, "json_value_invalid"),
    (Decimal, r##""#c\n5dec""##, "json_value_invalid"),
    (Date, r#""2026-12-09\n""#, "json_value_invalid"),
    // An older driver display: a bracketed zone without an offset.
    (
        DateTimeTz,
        r#""2026-12-09T10:15:30[Asia/Seoul]""#,
        "json_value_invalid",
    ),
];

#[test]
fn a_vector_round_trips_as_one_array_of_the_declared_length() {
    let domain = ValueTypeTag::Vector { length: 4 };
    let value = load(domain, "[0.9,0.1,-0.0,0]");
    let printed = print_json_value(&value);
    assert_eq!(printed, "[0.8999999761581421,0.10000000149011612,-0.0,0.0]");
    assert_eq!(load(domain, &printed), value);
    for invalid in [
        "[]",
        "[1e40,0,0,0]",
        "[1,2,3]",
        "[1,2,3,null]",
        "[[1,2,3,4]]",
    ] {
        let error = parse_json_value(domain, &raw(invalid)).unwrap_err();
        assert_eq!(error.code().as_str(), "json_value_invalid", "{invalid}");
    }
}

#[test]
fn what_typedb_refused_is_refused_with_the_cores_code() {
    for &(value_type, written, code) in REFUSED {
        let error = parse_json_value(value_type, &raw(written))
            .expect_err(&format!("{value_type:?} {written} should be refused"));
        assert_eq!(error.code().as_str(), code, "{written}");
    }
}

/// A value spelled in another JSON type than `fetch` prints for its value
/// type is refused: Mug's stock `"5"` as a string, a boolean or a double
/// as a string, a date as a number, a string as a number.
#[test]
fn a_value_keeps_the_json_type_fetch_prints() {
    for (value_type, json) in [
        (Long, r#""5""#),
        (Boolean, r#""true""#),
        (Double, r#""0.5""#),
        (Date, "20261209"),
        (Text, "5"),
    ] {
        let error = parse_json_value(value_type, &raw(json)).unwrap_err();
        assert_eq!(error.code().as_str(), "json_value_invalid", "{json}");
    }
}

/// (the literal written, what fetch printed, what the library prints).
/// `fetch` prints `<local> <zone>`, which loads; the library prints the
/// offset beside the zone, and that form loads too. TypeDB matches a zone
/// name in any case and stores the zone database's spelling.
const NAMED: &[(&str, &str, &str)] = &[
    (
        r#""2026-12-09T10:15:30 Asia/Seoul""#,
        r#""2026-12-09T10:15:30.000000000 Asia/Seoul""#,
        r#""2026-12-09T10:15:30+09:00[Asia/Seoul]""#,
    ),
    (
        r#""2026-06-09T10:15:30 Europe/London""#,
        r#""2026-06-09T10:15:30.000000000 Europe/London""#,
        r#""2026-06-09T10:15:30+01:00[Europe/London]""#,
    ),
    (
        r#""2026-12-09T10:15:30 Europe/LONDON""#,
        r#""2026-12-09T10:15:30.000000000 Europe/London""#,
        r#""2026-12-09T10:15:30Z[Europe/London]""#,
    ),
    (
        r#""2026-12-09T10:15:30 EUROPE/LONDON""#,
        r#""2026-12-09T10:15:30.000000000 Europe/London""#,
        r#""2026-12-09T10:15:30Z[Europe/London]""#,
    ),
    (
        r#""2026-12-09T10:15:30 US/Eastern""#,
        r#""2026-12-09T10:15:30.000000000 US/Eastern""#,
        r#""2026-12-09T10:15:30-05:00[US/Eastern]""#,
    ),
];

#[test]
fn a_named_zone_prints_its_offset_beside_the_zone() {
    for &(written, fetched, printed) in NAMED {
        let value = load(DateTimeTz, fetched);
        assert_eq!(load(DateTimeTz, written), value, "{written}");
        assert_eq!(print_json_value(&value), printed, "{written}");
        assert_eq!(load(DateTimeTz, printed), value, "{written}");
    }
    // The library's form, too, takes the zone in any case.
    assert_eq!(
        load(DateTimeTz, r#""2026-12-09T10:15:30+09:00[asia/SEOUL]""#),
        load(DateTimeTz, r#""2026-12-09T10:15:30 Asia/Seoul""#)
    );

    // The offset beside the zone is any fixed-offset TypeQL literal: TypeDB
    // stores `+00:00` and `Z` as one value, and prints a fixed offset's
    // seconds with nine digits.
    assert_eq!(
        load(DateTimeTz, r#""2026-12-09T10:15:30+00:00[Europe/London]""#),
        load(DateTimeTz, r#""2026-12-09T10:15:30Z[Europe/London]""#)
    );
    assert_eq!(
        load(
            DateTimeTz,
            r#""2026-12-09T10:15:30.000000000+09:00[Asia/Seoul]""#
        ),
        load(DateTimeTz, r#""2026-12-09T10:15:30 Asia/Seoul""#)
    );

    // London's fall-back hour: the two instants stay apart.
    let summer = load(DateTimeTz, r#""2026-10-25T01:30:00+01:00[Europe/London]""#);
    let winter = load(DateTimeTz, r#""2026-10-25T01:30:00Z[Europe/London]""#);
    assert_ne!(summer, winter);
    assert_eq!(
        print_json_value(&summer),
        r#""2026-10-25T01:30:00+01:00[Europe/London]""#
    );
    assert_eq!(
        print_json_value(&winter),
        r#""2026-10-25T01:30:00Z[Europe/London]""#
    );
}
