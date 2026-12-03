//! Integration tests for the schema IR, diff and read-only introspection.

use std::collections::BTreeMap;

use type_bridge_orm::_schema::info::*;
use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, TransactionOps};
use type_bridge_orm::*;

#[path = "support/internal.rs"]
mod internal;
use internal::*;

// ── Export backend ──────────────────────────────────────────────────

/// Answers a schema export and nothing else.
struct ExportBackend(Option<&'static str>);

impl DriverBackend for ExportBackend {
    fn open_transaction(
        &self,
        _database: &str,
        _tx_type: TxType,
    ) -> BoxFuture<'_, std::result::Result<Box<dyn TransactionOps>, OrmError>> {
        Box::pin(async { Err(OrmError::Connection("no transactions".into())) })
    }

    fn is_open(&self) -> bool {
        true
    }

    fn schema_text(&self, _database: &str) -> BoxFuture<'_, std::result::Result<String, OrmError>> {
        let schema = self.0;
        Box::pin(async move {
            schema
                .map(str::to_owned)
                .ok_or_else(|| OrmError::Connection("schema export failed".into()))
        })
    }
}

// ── Schema diff tests ───────────────────────────────────────────────

const PERSON: &str = "define\nattribute name, value string;\nentity person, owns name @key;\n";

#[test]
fn schema_diff_detects_added_entity() {
    let old = SchemaInfo::from_typeql(PERSON).unwrap();
    let new = SchemaInfo::from_typeql(&format!("{PERSON}entity company, owns name;\n")).unwrap();

    let diff = old.compare(&new);
    assert!(diff.has_changes());
    assert!(!diff.has_breaking_changes());
    assert!(diff.added_entities.contains(&"company".to_string()));
}

#[test]
fn schema_diff_detects_removed_attribute() {
    // Build old schema with person having name + age
    let mut old_info = SchemaInfo::default();
    old_info.entities.insert(
        "person".into(),
        EntitySchemaEntry {
            type_name: "person".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: vec![
                OwnedAttributeEntry {
                    attr_name: "name".into(),
                    value_type: ValueType::String,
                    annotations: vec![Annotation::Key],
                    is_ordered: false,
                    doc: None,
                    meta: Default::default(),
                },
                OwnedAttributeEntry {
                    attr_name: "age".into(),
                    value_type: ValueType::Long,
                    annotations: vec![],
                    is_ordered: false,
                    doc: None,
                    meta: Default::default(),
                },
            ],
            plays_cardinalities: BTreeMap::new(),
            doc: None,
            meta: Default::default(),
        },
    );

    // New schema without age
    let mut new_info = SchemaInfo::default();
    new_info.entities.insert(
        "person".into(),
        EntitySchemaEntry {
            type_name: "person".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: vec![OwnedAttributeEntry {
                attr_name: "name".into(),
                value_type: ValueType::String,
                annotations: vec![Annotation::Key],
                is_ordered: false,
                doc: None,
                meta: Default::default(),
            }],
            plays_cardinalities: BTreeMap::new(),
            doc: None,
            meta: Default::default(),
        },
    );

    let diff = old_info.compare(&new_info);
    assert!(diff.has_changes());
    assert!(diff.has_breaking_changes());
    let changes = diff.modified_entities.get("person").unwrap();
    assert_eq!(changes.removed_attributes, vec!["age"]);
}

#[test]
fn schema_diff_summary_readable() {
    let new = SchemaInfo::from_typeql(
        "define\nattribute name, value string;\n\
         entity person, owns name, plays employment:employee;\n\
         relation employment, relates employee;\n",
    )
    .unwrap();

    let diff = SchemaInfo::default().compare(&new);
    let summary = diff.summary();
    assert!(
        summary.contains("+ entity person"),
        "summary should mention added entity: {summary}"
    );
    assert!(
        summary.contains("+ relation employment"),
        "summary should mention added relation: {summary}"
    );
}

// ── Schema introspection tests ─────────────────────────────────────

#[tokio::test]
async fn introspect_parses_the_schema_export() {
    let db = Database::with_backend(
        Box::new(ExportBackend(Some(
            "define\nattribute name, value string;\n\
             entity person, owns name, plays employment:employee;\n\
             relation employment, relates employee;\n",
        ))),
        "testdb",
    );

    let info = SchemaManager::new(&db).introspect().await.unwrap();

    assert_eq!(info.attributes["name"].value_type, ValueType::String);
    assert_eq!(info.entities["person"].owned_attributes.len(), 1);
    assert_eq!(info.relations["employment"].roles[0].role_name, "employee");
}

#[test]
fn schema_info_from_typeql_export_preserves_annotations_roles_and_players() {
    let typeql = r#"define

attribute name,
 value string;
attribute age,
 value integer;
entity person,
  owns age @card(0..1),
  owns name @key,
  plays employment:employee;
relation employment,
  relates employee @card(1..1);
"#;

    let info = SchemaInfo::from_typeql(typeql).unwrap();

    assert_eq!(info.attributes["age"].value_type, ValueType::Long);
    let person = &info.entities["person"];
    let name = person
        .owned_attributes
        .iter()
        .find(|attr| attr.attr_name == "name")
        .unwrap();
    assert_eq!(name.annotations, vec![Annotation::Key]);
    let age = person
        .owned_attributes
        .iter()
        .find(|attr| attr.attr_name == "age")
        .unwrap();
    assert_eq!(age.annotations, vec![Annotation::Card(0, Some(1))]);

    let employment = &info.relations["employment"];
    assert_eq!(employment.roles.len(), 1);
    assert_eq!(employment.roles[0].role_name, "employee");
    assert_eq!(employment.roles[0].player_type_names, vec!["person"]);
    assert_eq!(employment.roles[0].cardinality, Some((1, Some(1))));
}

#[tokio::test]
async fn introspect_returns_the_export_error() {
    let db = Database::with_backend(Box::new(ExportBackend(None)), "testdb");

    let error = SchemaManager::new(&db).introspect().await.unwrap_err();

    assert!(
        error.to_string().contains("schema export failed"),
        "{error}"
    );
}
