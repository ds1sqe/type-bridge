//! The shop's items gain an embedding, a TypeDB 3.16 vector with its
//! index, and lose it again. Each migration states the statements it sends,
//! in the order TypeDB commits them (measured on 3.16.0-rc0): the index is
//! defined with the vector value and undefined from it; a value type that
//! becomes a vector is redefined before its index is defined, and one that
//! stops being a vector loses its index first. A vector left without an
//! index is sent as asked; TypeDB refuses it at commit (SVL63).

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::schema::{DeclaredSchema, DocumentId};
use type_bridge_schema::{
    ManagedDeltaContext, SafetyClass, SchemaDocumentSet, normalize_documents,
};
use type_bridge_schema_migration::{
    MigrationGenerationOutcome, MigrationGenerationRequest, MigrationHistoryGraph,
    VerifiedSchemaMigrationManifest, generate_next_migration,
    migration_runtime_capability_vocabulary, render_migration_preview,
};

/// The shop's items, with `embedding` as the attribute's `value:` mapping
/// when given.
fn shop(embedding: Option<&str>) -> DeclaredSchema {
    let (attribute, owns) = match embedding {
        Some(value) => (
            format!("  embedding: {{ value: {value} }}\n"),
            "      embedding: { card: { min: 0, max: 1 } }\n",
        ),
        None => (String::new(), ""),
    };
    let source = format!(
        "format: typebridge.schema/v2\n\
         attributes:\n  name: {{ value: string }}\n{attribute}\
         entities:\n  item:\n    owns:\n      name: {{ key: true }}\n{owns}"
    );
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("shop.yaml").unwrap(), source)]).unwrap();
    normalize_documents(&documents).unwrap()
}

const EMBEDDING_4: &str = r#"{ type: 'vector(4, "float32")', index: hnsw:cosine }"#;

fn context() -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        ManagedScopeId::new("shop").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        migration_runtime_capability_vocabulary().unwrap(),
    )
}

/// The next migration toward `desired` after `history`.
fn next(
    history: &[VerifiedSchemaMigrationManifest],
    name: &str,
    desired: &DeclaredSchema,
) -> VerifiedSchemaMigrationManifest {
    let graph = MigrationHistoryGraph::from_verified(history.to_vec()).unwrap();
    let genesis = DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), []).unwrap();
    let request = MigrationGenerationRequest {
        app_label: "shop",
        base_name: name,
        genesis_source: &genesis,
        desired,
        context: &context(),
    };
    match generate_next_migration(&graph, &request) {
        Ok(MigrationGenerationOutcome::Generated(generated)) => generated.manifest().clone(),
        Ok(MigrationGenerationOutcome::UpToDate) => panic!("{name}: nothing to migrate"),
        Err(diagnostic) => panic!("{name}: {:?}", diagnostic.code()),
    }
}

fn statements(manifest: &VerifiedSchemaMigrationManifest) -> Vec<String> {
    render_migration_preview(manifest, &context())
        .unwrap()
        .split("\n\n")
        .map(|statement| statement.trim().to_owned())
        .filter(|statement| !statement.is_empty())
        .collect()
}

#[test]
fn the_shop_embedding_migrates_as_typedb_accepts_it() {
    let shop_items = next(&[], "items", &shop(None));

    // Adding the embedding defines the index with the value type.
    let add = next(
        std::slice::from_ref(&shop_items),
        "embedding",
        &shop(Some(EMBEDDING_4)),
    );
    assert_eq!(add.safety(), SafetyClass::Additive);
    assert_eq!(
        statements(&add),
        [
            "define attribute embedding;",
            r#"define embedding, value vector(4, "float32");"#,
            "define item, owns embedding;",
            r#"define embedding, value vector(4, "float32") @index(hnsw:cosine);"#,
            "define item, owns embedding @card(0..1);",
        ]
    );
    let with_embedding = [shop_items.clone(), add];

    // Removing it undefines the index, the ownership and the type.
    let remove = next(&with_embedding, "no_embedding", &shop(None));
    assert_eq!(remove.safety(), SafetyClass::Destructive);
    assert_eq!(
        statements(&remove),
        [
            "undefine @card from item owns embedding;",
            r#"undefine @index from embedding value vector(4, "float32");"#,
            "undefine owns embedding from item;",
            "undefine embedding;",
        ]
    );

    // A vector without its index is sent; TypeDB refuses it at commit.
    let no_index = next(
        &with_embedding,
        "no_index",
        &shop(Some(r#"{ type: 'vector(4, "float32")' }"#)),
    );
    assert_eq!(
        statements(&no_index),
        [r#"undefine @index from embedding value vector(4, "float32");"#]
    );

    // A new length is a new value type; TypeDB keeps the index.
    let longer = next(
        &with_embedding,
        "embedding_8",
        &shop(Some(
            r#"{ type: 'vector(8, "float32")', index: hnsw:cosine }"#,
        )),
    );
    assert_eq!(longer.safety(), SafetyClass::Destructive);
    assert_eq!(
        statements(&longer),
        [r#"redefine embedding, value vector(8, "float32");"#]
    );

    // A vector that becomes a double loses its index before the redefine.
    let scalar = next(&with_embedding, "embedding_double", &shop(Some("double")));
    assert_eq!(scalar.safety(), SafetyClass::Destructive);
    assert_eq!(
        statements(&scalar),
        [
            r#"undefine @index from embedding value vector(4, "float32");"#,
            "redefine embedding, value double;",
        ]
    );

    // A double that becomes a vector is redefined before its index.
    let double = next(
        std::slice::from_ref(&shop_items),
        "embedding_double",
        &shop(Some("double")),
    );
    let vector = next(&[shop_items, double], "embedding", &shop(Some(EMBEDDING_4)));
    assert_eq!(vector.safety(), SafetyClass::Destructive);
    assert_eq!(
        statements(&vector),
        [
            r#"redefine embedding, value vector(4, "float32");"#,
            r#"define embedding, value vector(4, "float32") @index(hnsw:cosine);"#,
        ]
    );
}
