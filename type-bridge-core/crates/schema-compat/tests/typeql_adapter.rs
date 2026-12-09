use type_bridge_contract::schema::{AnnotationKindId, CollectionMode, DocumentId, SchemaFact};
use type_bridge_schema_compat::{
    released_typeql_to_declared_projection, typeql_to_declared, typeql_to_declared_with_references,
    typeql_to_facts,
};

fn document() -> DocumentId {
    DocumentId::new("schema/main.tql").expect("valid test document")
}

#[test]
fn typeql_structural_facts_share_one_assembler() {
    let source = r#"define
entity person, owns name, plays friendship:friend;
attribute name, value string;
relation friendship, relates friend;
"#;

    let declared = typeql_to_declared(document(), source).expect("TypeQL schema adapts");
    let facts = typeql_to_facts(document(), source).expect("facts adapt");

    assert_eq!(declared.facts().len(), facts.len());
    assert!(facts.iter().any(|fact| matches!(fact, SchemaFact::Owns(_))));
    assert!(
        facts
            .iter()
            .any(|fact| matches!(fact, SchemaFact::Relates(_)))
    );
    assert!(
        facts
            .iter()
            .any(|fact| matches!(fact, SchemaFact::Plays(_)))
    );
}

#[test]
fn typeql_reopened_type_declarations_merge_into_one_identity() {
    // Released renders split declarations of one label freely; every
    // compatible re-opening merges into the single type identity.
    let source = "define\nentity person;\nentity person;\n";
    let declared = typeql_to_declared(document(), source).expect("reopened label adapts");
    let types = declared
        .facts()
        .filter(|fact| matches!(fact, SchemaFact::Type(_)))
        .count();
    assert_eq!(types, 1);
}

#[test]
fn released_normalization_does_not_loosen_the_strict_importer() {
    let source = "define\nattribute email, value string, @regex(\"x\");\n";
    let diagnostics = typeql_to_declared(document(), source)
        .expect_err("strict TypeQL retains its annotation separator grammar");
    assert_eq!(
        diagnostics
            .iter()
            .next()
            .expect("diagnostic")
            .diagnostic()
            .code()
            .as_str(),
        "invalid_typeql_schema"
    );
    released_typeql_to_declared_projection(document(), source)
        .expect("released compatibility projection normalizes the frozen grammar");
}

#[test]
fn released_merge_algebra_does_not_change_strict_duplicate_errors() {
    for source in [
        "define\nentity person @doc(\"first\") @doc(\"last\");\n",
        "define\nattribute name, value string;\nentity person, owns name, owns name;\n",
    ] {
        let diagnostics = typeql_to_declared(document(), source)
            .expect_err("strict duplicate facts must remain errors");
        assert_eq!(
            diagnostics
                .iter()
                .next()
                .expect("diagnostic")
                .diagnostic()
                .code()
                .as_str(),
            "duplicate_schema_fact",
            "fixture: {source}"
        );
    }
}

#[test]
fn typeql_duplicate_fact_reports_both_source_locations() {
    // Released object capabilities use the frozen parser's first-wins merge
    // semantics. Definables outside that merge algebra remain strict facts.
    let source = "define\nstruct score: points value integer;\n\
                  struct score: points value integer;\n";
    let diagnostics = typeql_to_declared(document(), source).expect_err("duplicate must fail");
    let diagnostic = diagnostics.iter().next().expect("one diagnostic");

    assert_eq!(
        diagnostic.diagnostic().code().as_str(),
        "duplicate_schema_fact"
    );
    assert_eq!(diagnostic.related().len(), 1);
}

#[test]
fn typeql_typed_annotations_are_exact_and_fail_closed() {
    let source = "define\nattribute score, value integer @values(1, 2);\n";
    let declared = typeql_to_declared(document(), source).expect("typed values adapt");
    assert!(
        declared
            .facts()
            .any(|fact| matches!(fact, SchemaFact::Annotation(_)))
    );

    let range = "define\nattribute score, value integer @range(1..10);\n";
    typeql_to_declared(document(), range).expect("typed range adapts");

    let mixed = "define\nattribute score, value integer @values(1, \"two\");\n";
    let diagnostics =
        typeql_to_declared(document(), mixed).expect_err("mixed domains must fail closed");
    let diagnostic = diagnostics.iter().next().expect("one diagnostic");
    assert_eq!(
        diagnostic.diagnostic().code().as_str(),
        "mixed_values_annotation_domain"
    );
    assert!(diagnostic.primary().is_some());

    let duplicate = "define\nattribute score, value integer @values(1, 1);\n";
    let diagnostics =
        typeql_to_declared(document(), duplicate).expect_err("duplicates must fail closed");
    assert_eq!(
        diagnostics
            .iter()
            .next()
            .expect("one diagnostic")
            .diagnostic()
            .code()
            .as_str(),
        "duplicate_values_annotation_value"
    );
}

#[test]
fn typeql_extended_date_domain_is_preserved() {
    let source = "define\nattribute observed, value date @values(-262143-01-01, 0000-01-01, +262142-12-31);\n";
    typeql_to_declared(document(), source).expect("extended provider dates adapt exactly");
}

#[test]
fn nonportable_v1_annotations_fail_at_the_adapter_boundary() {
    for (source, expected_code) in [
        (
            "define\nattribute name, value string;\nentity person, owns name @cascade;\n",
            "unsupported_typeql_annotation",
        ),
        (
            "define\nattribute name, value string;\nentity person, owns name @subkey(primary);\n",
            "unsupported_typeql_annotation",
        ),
    ] {
        let diagnostics =
            typeql_to_declared(document(), source).expect_err("nonportable annotation must fail");
        assert_eq!(
            diagnostics
                .iter()
                .next()
                .expect("one diagnostic")
                .diagnostic()
                .code()
                .as_str(),
            expected_code,
            "fixture must parse and reject at the portability boundary: {source}"
        );
    }
}

#[test]
fn ordered_owns_and_relates_with_distinct_are_canonical_facts() {
    let declared = typeql_to_declared(
        document(),
        "define\nattribute tag, value string;\n\
         entity person, owns tag[] @distinct;\n\
         relation team, relates member[] @distinct;\n",
    )
    .expect("ordered capability facts adapt exactly");

    let mut ordered_owns = 0;
    let mut ordered_relates = 0;
    let mut distinct_annotations = 0;
    for fact in declared.facts() {
        match fact {
            SchemaFact::Owns(owns) => {
                assert_eq!(owns.collection_mode(), CollectionMode::OrderedList);
                ordered_owns += 1;
            }
            SchemaFact::Relates(relates) => {
                assert_eq!(relates.collection_mode(), CollectionMode::OrderedList);
                ordered_relates += 1;
            }
            SchemaFact::Annotation(annotation)
                if annotation.id().kind() == &AnnotationKindId::Distinct =>
            {
                distinct_annotations += 1;
            }
            _ => {}
        }
    }
    assert_eq!(ordered_owns, 1);
    assert_eq!(ordered_relates, 1);
    assert_eq!(distinct_annotations, 2);
}

#[test]
fn ordered_role_specialization_is_canonical_in_strict_and_released_adapters() {
    let source = "define\n\
        relation membership, relates member[] @distinct;\n\
        relation curated-membership, sub membership,\n\
          relates curated-member[] as member[];\n";

    for declared in [
        typeql_to_declared(document(), source)
            .expect("strict adapter accepts ordered specialization"),
        released_typeql_to_declared_projection(document(), source)
            .expect("released adapter accepts ordered specialization"),
    ] {
        let specialized = declared
            .facts()
            .find_map(|fact| match fact {
                SchemaFact::Relates(relates)
                    if relates.id().role().label().as_str() == "curated-member" =>
                {
                    Some(relates)
                }
                _ => None,
            })
            .expect("specialized role is a canonical fact");

        assert_eq!(specialized.collection_mode(), CollectionMode::OrderedList);
        let parent = specialized
            .specializes()
            .expect("specialization target is preserved");
        assert_eq!(parent.declaring_relation().as_str(), "membership");
        assert_eq!(parent.label().as_str(), "member");
    }
}

#[test]
fn oversized_body_only_schema_references_reject_without_panicking() {
    let oversized = "x".repeat(256);
    let source = format!(
        "define\nentity person;\nfun inspect($candidate: person) -> {{ person }}:\n  match $candidate isa {oversized};\n  return {{ $candidate }};\n"
    );
    let diagnostics = typeql_to_declared_with_references(document(), &source)
        .expect_err("body-only references must obey the canonical identifier bound");
    assert_eq!(
        diagnostics
            .iter()
            .next()
            .expect("one diagnostic")
            .diagnostic()
            .code()
            .as_str(),
        "typeql_function_reference_invalid",
    );
}

/// TypeDB 3.16.0-rc0 exports the shop's embedding as below (measured). Both
/// the strict and the released reader take it back to the facts the
/// Split-YAML declares, the index included, so `migration verify` compares
/// like with like.
#[test]
fn the_exported_shop_embedding_reads_back_as_its_split_yaml() {
    let export = r#"define

attribute embedding,
 value vector(4, "float32") @index(hnsw:cosine);
attribute name,
 value string;
entity item,
  owns embedding @card(0..1),
  owns name @key;
"#;
    let yaml = r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
  embedding: { value: { type: 'vector(4, "float32")', index: hnsw:cosine } }
entities:
  item:
    owns:
      name: { key: true }
      embedding: { card: { min: 0, max: 1 } }
"#;
    let declared = type_bridge_schema::normalize_documents(
        &type_bridge_schema::SchemaDocumentSet::parse([(
            DocumentId::new("shop.yaml").unwrap(),
            yaml,
        )])
        .unwrap(),
    )
    .unwrap();
    for read_back in [
        typeql_to_declared(document(), export).unwrap(),
        released_typeql_to_declared_projection(document(), export).unwrap(),
    ] {
        assert_eq!(
            read_back.declared_identity_fingerprint(),
            declared.declared_identity_fingerprint()
        );
    }
    assert!(declared.facts().any(|fact| matches!(
        fact,
        SchemaFact::Annotation(annotation) if annotation.id().kind() == &AnnotationKindId::Index
    )));
}
