//! Keep the migration reference's manifest examples executable: the fixtures
//! are re-derived by the engine, decode and re-encode byte for byte, and the
//! reference embeds their exact bytes and checksums.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::schema::{DeclaredSchema, DocumentId, SourcedSchemaFact};
use type_bridge_schema::ManagedDeltaContext;
use type_bridge_schema_compat::typeql_to_declared;
use type_bridge_schema_migration::{
    MigrationGenerationOutcome, MigrationGenerationRequest, MigrationHistoryGraph,
    MigrationMergeRequest, VerifiedSchemaMigrationManifest, decode_verified_manifest,
    encode_verified_manifest, generate_merge_migration, generate_next_migration,
    migration_runtime_capability_vocabulary, select_merge_heads, verified_manifest_digest,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn fixtures() -> PathBuf {
    root().join("tests/contracts/migration")
}

fn context() -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        ManagedScopeId::new("example-schema").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        migration_runtime_capability_vocabulary().unwrap(),
    )
}

fn schema(text: &str) -> DeclaredSchema {
    if text.is_empty() {
        return DeclaredSchema::from_facts(
            FormatVersion::V1,
            CapabilitySet::new(),
            Vec::<SourcedSchemaFact>::new(),
        )
        .unwrap();
    }
    typeql_to_declared(
        DocumentId::new("example.tql").unwrap(),
        &format!("define {text}"),
    )
    .unwrap()
}

/// `0001_person`, two branches `0002_company` and `0002_team`, and the merge
/// `0003_sync` of both, as `make` and `merge` author them.
fn example_history() -> (
    VerifiedSchemaMigrationManifest,
    VerifiedSchemaMigrationManifest,
) {
    let make = |manifests: &[VerifiedSchemaMigrationManifest], name: &str, target: &str| {
        let graph = MigrationHistoryGraph::from_verified(manifests.to_vec()).unwrap();
        let MigrationGenerationOutcome::Generated(generated) = generate_next_migration(
            &graph,
            &MigrationGenerationRequest {
                app_label: "example",
                base_name: name,
                genesis_source: &schema(""),
                desired: &schema(target),
                context: &context(),
            },
        )
        .unwrap() else {
            panic!("{name} changes the schema");
        };
        generated.manifest().clone()
    };
    let person = make(&[], "person", "entity person;");
    let company = make(
        std::slice::from_ref(&person),
        "company",
        "entity person; entity company;",
    );
    let team = make(
        std::slice::from_ref(&person),
        "team",
        "entity person; entity team;",
    );
    let graph = MigrationHistoryGraph::from_verified([person.clone(), company, team]).unwrap();
    let heads = select_merge_heads(&graph, None).unwrap();
    let merge = generate_merge_migration(
        &graph,
        &MigrationMergeRequest {
            app_label: "example",
            base_name: "sync",
            heads: &heads,
            genesis_source: &schema(""),
            desired: &schema("entity person; entity company; entity team;"),
            accepted_drops: &BTreeSet::new(),
            context: &context(),
        },
    )
    .unwrap();
    (person, merge.join().manifest().clone())
}

/// Return each `<!-- migration-example: NAME -->` block of the reference with
/// the checksum line that may follow it.
fn documented() -> Vec<(String, String, Option<String>)> {
    let document = fs::read_to_string(root().join("docs/reference/migrations.md")).unwrap();
    document
        .split("<!-- migration-example: ")
        .skip(1)
        .map(|example| {
            let (name, rest) = example.split_once(" -->").unwrap();
            let (_, rest) = rest.split_once("```json\n").unwrap();
            let (bytes, rest) = rest.split_once("\n```").unwrap();
            let checksum = rest
                .trim_start()
                .strip_prefix("Checksum: `")
                .and_then(|rest| rest.split_once('`'))
                .map(|(checksum, _)| checksum.to_owned());
            (name.to_owned(), bytes.to_owned(), checksum)
        })
        .collect()
}

#[test]
fn documented_manifests_are_re_derived_and_decode_byte_for_byte() {
    let (person, join) = example_history();
    for (name, manifest) in [("manifest-v1.json", &person), ("join-v2.json", &join)] {
        let bytes = fs::read(fixtures().join(name)).unwrap();
        assert_eq!(bytes, encode_verified_manifest(manifest).unwrap(), "{name}");
    }
    let decoded = decode_verified_manifest(
        &fs::read(fixtures().join("manifest-v1.json")).unwrap(),
        (&schema(""), &context()),
    )
    .unwrap();
    assert_eq!(decoded, person);

    let examples = documented();
    let names = examples
        .iter()
        .map(|(name, _, _)| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "manifest-v1.json",
            "join-v2.json",
            "merge-report.json",
            "rebase-report.json",
            "applied-record.json"
        ]
    );
    for (name, bytes, checksum) in &examples {
        assert_eq!(
            bytes.as_bytes(),
            fs::read(fixtures().join(name)).unwrap(),
            "{name}"
        );
        if let Some(manifest) = match name.as_str() {
            "manifest-v1.json" => Some(&person),
            "join-v2.json" => Some(&join),
            _ => None,
        } {
            assert_eq!(
                checksum.as_deref(),
                Some(
                    verified_manifest_digest(manifest)
                        .unwrap()
                        .to_hex()
                        .as_str()
                ),
                "{name}"
            );
        }
    }
}

/// Rewrite the manifest fixtures after an intended format change.
#[test]
#[ignore = "rewrites committed fixtures; run explicitly and review the diff"]
fn regenerate_migration_reference_manifests() {
    let (person, join) = example_history();
    fs::create_dir_all(fixtures()).unwrap();
    for (name, manifest) in [("manifest-v1.json", &person), ("join-v2.json", &join)] {
        fs::write(
            fixtures().join(name),
            encode_verified_manifest(manifest).unwrap(),
        )
        .unwrap();
        eprintln!(
            "{name} checksum {}",
            verified_manifest_digest(manifest).unwrap().to_hex()
        );
    }
}
