//! The shop's values in JSON, as TypeDB 3.16.0-rc0 prints them.
//!
//! Every row below was measured on 3.16.0-rc0: the shop wrote the
//! literal with `insert $x isa item, has <attribute> <literal>;` and read
//! it back with `match ...; fetch { "v": $x.<attribute> };` over HTTP. A
//! row holds the literal as JSON (a number, or a string holding the
//! literal) and the exact text `fetch` printed. The claims: the literal
//! loads, `fetch`'s text loads to the same value, and printing that value
//! gives `fetch`'s text byte for byte. A literal TypeDB refused is refused.

use std::collections::BTreeMap;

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

/// (value type, the literal written; TypeDB refused it with the code noted)
const REFUSED: &[(ValueTypeTag, &str)] = &[
    (Long, "9223372036854775808"),                                 // LIT11
    (Long, "1.0"),                                                 // DVL15
    (Long, "1e3"),                                                 // DVL15
    (Double, "1e400"),                                             // LIT11
    (Decimal, r#""1.25""#),                                        // DVL15
    (Decimal, r#""1e2dec""#),                                      // TQL03
    (Decimal, r#""1.12345678901234567891dec""#),                   // LIT1
    (Decimal, r#""-9223372036854775808.0000000000000000001dec""#), // LIT1
    (Date, r#""2026-12-09T00:00:00""#),                            // DVL15
    (DateTime, r#""2026-12-09T10:15:30Z""#),                       // DVL15
    (DateTimeTz, r#""2026-12-09T10:15:30""#),                      // DVL15
    (DateTimeTz, r#""2026-12-09""#),                               // DVL15
    (DateTimeTz, r#""2026-12-09T10:15:30+05""#),                   // LIT8
    (DateTimeTz, r#""2026-12-09T10:15:30 asia/seoul""#),           // TQL03
    (DateTimeTz, r#""2026-10-25T01:30:00 Europe/London""#),        // LIT9, ambiguous
    (DateTimeTz, r#""2026-03-29T01:30:00 Europe/London""#),        // LIT10, skipped hour
    (Duration, r#""PT1.5M""#),                                     // TQL03
];

#[test]
fn what_typedb_refused_is_refused() {
    for &(value_type, written) in REFUSED {
        let error = parse_json_value(value_type, &raw(written))
            .expect_err(&format!("{value_type:?} {written} should be refused"));
        assert_eq!(error.code().as_str(), "json_value_invalid", "{written}");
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

/// Pen 2 was sold in Seoul. `fetch` prints `<local> <zone>`, which loads;
/// the library prints the offset beside the zone, so the two instants of
/// London's fall-back hour stay apart, and that form loads too.
#[test]
fn a_named_zone_prints_its_offset_beside_the_zone() {
    let seoul = load(DateTimeTz, r#""2026-12-09T10:15:30.000000000 Asia/Seoul""#);
    assert_eq!(
        print_json_value(&seoul),
        r#""2026-12-09T10:15:30+09:00[Asia/Seoul]""#
    );
    assert_eq!(load(DateTimeTz, &print_json_value(&seoul)), seoul);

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

/// The shop's whole `fetch` answer, measured on 3.16.0-rc0 after
/// `insert $i isa item, has name "Coke", has in-stock true, has stock 19,
/// has weight 0.5, has price 1.25dec, has made-on 2026-12-09, has
/// stocked-at 2026-12-09T10:15:30.123456789, has sold-at
/// 2026-12-09T10:15:30.123456789+09:00, has shelf-life P1Y2M3DT4H5M6.789S,
/// has tag "a", has tag "b";` and the same for Pen, Mug and Ink, read by
/// `match $i isa item; fetch { "item": { $i.* } };`.
const SHOP_FETCH: &str = r#"[{"item":{"in-stock":true,"made-on":"2026-12-09","name":"Coke","price":"1.25dec","shelf-life":"P1Y2M3DT4H5M6.789000000S","sold-at":"2026-12-09T10:15:30.123456789+09:00","stock":19,"stocked-at":"2026-12-09T10:15:30.123456789","tag":["a","b"],"weight":0.5}},{"item":{"in-stock":false,"made-on":"0001-01-01","name":"Pen","price":"9223372036854775807.9999999999999999999dec","shelf-life":"PT0S","sold-at":"2026-12-09T10:15:30.000000000 Asia/Seoul","stock":9007199254740993,"stocked-at":"2026-12-09T10:15:30.000000000","tag":["a","b"],"weight":-0.0}},{"item":{"in-stock":true,"made-on":"-0005-03-01","name":"Mug","price":"-0.000000000000000001dec","shelf-life":"P35D","sold-at":"2026-12-09T10:15:30.000000000+00:00","stock":-9223372036854775808,"stocked-at":"2026-12-09T00:00:00.000000001","tag":["a","b"],"weight":1e+300}},{"item":{"in-stock":true,"made-on":"9999-12-31","name":"Ink","price":"0.0dec","shelf-life":"P1M","sold-at":"2026-06-09T10:15:30.000000000 Europe/London","stock":9223372036854775807,"stocked-at":"2026-12-09T10:15:30.500000000","tag":["a","b"],"weight":0.1}},{"item":{"name":"Quote \"x\" é \n"}}]"#;

/// Every value of the shop's answer prints back byte for byte, except the
/// two named zones, which print the library's offset-and-zone form.
#[test]
fn the_shop_fetch_answer_prints_back_byte_for_byte() {
    let value_type = |key: &str| match key {
        "in-stock" => Boolean,
        "made-on" => Date,
        "name" | "tag" => Text,
        "price" => Decimal,
        "shelf-life" => Duration,
        "sold-at" => DateTimeTz,
        "stock" => Long,
        "stocked-at" => DateTime,
        "weight" => Double,
        other => panic!("the shop has no attribute {other}"),
    };
    let print = |key: &str, json: &RawValue| {
        print_json_value(&parse_json_value(value_type(key), json).unwrap())
    };
    let answers: Vec<BTreeMap<String, BTreeMap<String, Box<RawValue>>>> =
        serde_json::from_str(SHOP_FETCH).unwrap();
    let mut printed = Vec::new();
    for answer in &answers {
        let fields = answer["item"]
            .iter()
            .map(|(key, json)| {
                let value = match serde_json::from_str::<Vec<Box<RawValue>>>(json.get()) {
                    Ok(list) => format!(
                        "[{}]",
                        list.iter()
                            .map(|json| print(key, json))
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                    Err(_) => print(key, json),
                };
                format!("{}:{value}", serde_json::to_string(key).unwrap())
            })
            .collect::<Vec<_>>();
        printed.push(format!(r#"{{"item":{{{}}}}}"#, fields.join(",")));
    }
    let expected = SHOP_FETCH
        .replace(
            "2026-12-09T10:15:30.000000000 Asia/Seoul",
            "2026-12-09T10:15:30+09:00[Asia/Seoul]",
        )
        .replace(
            "2026-06-09T10:15:30.000000000 Europe/London",
            "2026-06-09T10:15:30+01:00[Europe/London]",
        );
    assert_eq!(format!("[{}]", printed.join(",")), expected);
}
