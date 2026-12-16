//! A supplier sends the shop its items as JSON keyed by the schema's
//! labels, the way TypeDB's `fetch` prints them. A document loads into a
//! create value only through `ProjectedCreate::try_new`, so a broken rule
//! is refused with the core's code, naming the field, before anything is
//! sent; a read thing prints back as `fetch` printed it.

#[path = "support/json_shop.rs"]
mod json_shop;

use json_shop::{COKE_FETCH, field, installed, item};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticPathSegment, SdkExecutionDiagnostic, SdkQueryDiagnosticIdentity,
};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_orm::{ProjectedCreate, ProjectedThing};

fn refused(json: &str) -> SdkExecutionDiagnostic {
    ProjectedCreate::try_from_json(&installed(), item(), json)
        .expect_err("the document breaks a rule")
}

fn names_field(error: &SdkExecutionDiagnostic, label: &str) -> bool {
    error
        .path()
        .contains(&SdkDiagnosticPathSegment::Field(field(label)))
}

fn text(value: &str) -> CanonicalValue {
    CanonicalValue::String(CanonicalString::new(value).unwrap())
}

/// Coke's fetch document is the supplier's feed: it loads as it is, and
/// the thing it describes prints back byte for byte.
#[test]
fn cokes_fetch_document_loads_and_prints_back() {
    let installed = installed();
    let coke = ProjectedCreate::try_from_json(&installed, item(), COKE_FETCH).unwrap();
    let values = |label: &str| {
        coke.fields()[&field(label)]
            .iter()
            .map(|value| value.value().clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(values("name"), [text("Coke")]);
    assert_eq!(values("stock"), [CanonicalValue::Long(19)]);
    assert_eq!(values("tag"), [text("cold"), text("fizzy")]);

    let read = ProjectedThing::try_new(
        &installed,
        item(),
        "0x1e00000000000000000000".to_owned(),
        coke.fields()
            .iter()
            .map(|(field, values)| (field.clone(), values.clone()))
            .collect(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(read.to_json(&installed).unwrap(), COKE_FETCH);
}

/// Pen 2 and Mug 5 arrive with the shop's rules broken. Each is refused
/// with the code the core gives every create value, at the field.
#[test]
fn a_broken_rule_is_refused_with_the_cores_code_at_the_field() {
    for (json, code, label) in [
        (
            r#"{"name":"pen","stock":2}"#,
            "regex_constraint_violation",
            "name",
        ),
        (
            r#"{"name":"Mug","stock":-5}"#,
            "range_constraint_violation",
            "stock",
        ),
        (
            r#"{"name":"Mug","stock":5,"size":"medium"}"#,
            "values_constraint_violation",
            "size",
        ),
        (
            r#"{"name":"Pen","stock":2,"tag":["blue","ink","cap"]}"#,
            "field_cardinality_violation",
            "tag",
        ),
        (r#"{"name":"Pen"}"#, "missing_required_field", "stock"),
        (
            r#"{"name":"Pen","stock":"2"}"#,
            "json_value_invalid",
            "stock",
        ),
        // A value the codec refuses keeps the core's reason as its code.
        (
            r#"{"name":"Pen","stock":2,"sold-at":"2026-10-25T01:30:00 Europe/London"}"#,
            "ambiguous_named_timezone_local_datetime",
            "sold-at",
        ),
    ] {
        let error = refused(json);
        assert_eq!(error.code().as_str(), code, "{json}");
        assert!(names_field(&error, label), "{json}: {:?}", error.path());
    }
}

/// Python's field name `in_stock` is not a label; `in-stock` is. A
/// document that is not one object, or names a key twice, is malformed.
#[test]
fn a_key_that_is_not_a_label_is_refused_by_name() {
    let error = refused(r#"{"name":"Mug","stock":5,"in_stock":true}"#);
    assert_eq!(error.code().as_str(), "record_json_unknown_key");
    assert_eq!(
        error.path().last(),
        Some(&SdkDiagnosticPathSegment::ContractField(
            SdkQueryDiagnosticIdentity::new("in_stock").unwrap()
        ))
    );
    assert_eq!(
        refused(r#"[{"name":"Mug","stock":5}]"#).code().as_str(),
        "record_json_malformed"
    );
    // Pen or Mug: a key given twice keeps neither.
    assert_eq!(
        refused(r#"{"name":"Pen","name":"Mug","stock":2}"#)
            .code()
            .as_str(),
        "record_json_malformed"
    );
}

/// A missing optional value may come as `null`, as `fetch { "size":
/// $i.size }` prints it.
#[test]
fn null_is_a_value_left_out() {
    let installed = installed();
    let mug = ProjectedCreate::try_from_json(
        &installed,
        item(),
        r#"{"name":"Mug","stock":5,"size":null}"#,
    )
    .unwrap();
    assert!(mug.fields()[&field("size")].is_empty());
    assert!(!mug.field_is_present(&field("size")));
}

#[test]
fn an_empty_array_is_an_empty_collection_only_for_a_sequence_of_vectors() {
    let installed = json_shop::installed_for(
        r#"format: typebridge.schema/v2
attributes:
  embedding: { value: { type: 'vector(4, "float32")' } }
  colour: { value: { type: 'vector(3, "float32")' } }
entities:
  item:
    owns:
      embedding: { card: { min: 0, max: 1 } }
      colour: { card: { min: 0, max: 2 } }
"#,
    );
    ProjectedCreate::try_from_json(&installed, item(), r#"{"colour":[]}"#).unwrap();
    let error = ProjectedCreate::try_from_json(&installed, item(), r#"{"embedding":[]}"#)
        .expect_err("an empty vector is invalid");
    assert_eq!(error.code().as_str(), "json_value_invalid");
    assert_eq!(
        error.path(),
        [
            SdkDiagnosticPathSegment::Type(item()),
            SdkDiagnosticPathSegment::Field(field("embedding")),
        ]
    );
}
