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
use type_bridge_contract::migration::{MigrationId, MigrationStep, MigrationStepId};
use type_bridge_contract::migration_data::{DataProgram, DataStep};
use type_bridge_contract::reserved::{JOURNAL_CONTROL_SCHEMA_TYPEQL, MANAGED_FENCE_SCHEMA_TYPEQL};
use type_bridge_contract::schema::{DeclaredSchema, DocumentId, SourcedSchemaFact};
use type_bridge_schema::ManagedDeltaContext;
use type_bridge_schema_compat::typeql_to_declared;
use type_bridge_schema_migration::{
    ArmBoundaryState, ArmProvenance, ArmSegment, ArmStepOrigin, ArmStepSource,
    MigrationGenerationOutcome, MigrationGenerationRequest, MigrationHistoryGraph,
    MigrationMergeRequest, SchemaMigrationDraft, VerifiedMigrationHistoryBundle,
    VerifiedSchemaMigrationManifest, build_verified_manifest, decode_verified_manifest,
    encode_verified_manifest, encode_verified_migration_history_bundle, generate_merge_migration,
    generate_next_migration, migration_runtime_capability_vocabulary, select_merge_heads,
    verified_manifest_digest,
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

/// The merged example schema: the join's target and its parents'.
const MERGED: &str = "entity person; entity company; entity team;";

/// `0001_person`, two branches `0002_company` and `0002_team`, and the merge
/// `0003_sync` of both, as `make` and `merge` author them: the first
/// manifest, the join, and the whole history.
fn example_history() -> (
    VerifiedSchemaMigrationManifest,
    VerifiedSchemaMigrationManifest,
    MigrationHistoryGraph,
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
    let mut manifests = vec![person.clone(), company, team];
    let graph = MigrationHistoryGraph::from_verified(manifests.clone()).unwrap();
    let heads = select_merge_heads(&graph, None).unwrap();
    let merge = generate_merge_migration(
        &graph,
        &MigrationMergeRequest {
            app_label: "example",
            base_name: "sync",
            heads: &heads,
            genesis_source: &schema(""),
            desired: &schema(MERGED),
            accepted_drops: &BTreeSet::new(),
            context: &context(),
        },
    )
    .unwrap();
    manifests.extend(merge.arms().iter().map(|arm| arm.manifest().clone()));
    manifests.push(merge.join().manifest().clone());
    let history = MigrationHistoryGraph::from_verified(manifests).unwrap();
    (person, merge.join().manifest().clone(), history)
}

/// Copy a donor's seed onto the receiver that already declares person.
fn example_arm(person: &VerifiedSchemaMigrationManifest) -> VerifiedSchemaMigrationManifest {
    let donor = MigrationId::new("example", "0002_seed").unwrap();
    let seed = MigrationStepId::new("seed").unwrap();
    let step = DataStep::new(
        MigrationStepId::new("t1-seed").unwrap(),
        DataProgram::Typeql {
            text: "insert $p isa person;".to_owned(),
        },
        None,
    )
    .unwrap();
    let draft = SchemaMigrationDraft::arm(
        MigrationId::new("example", "0003_sync-arm-1").unwrap(),
        person.id().clone(),
        vec![MigrationStep::Data(step)],
        ArmProvenance {
            segments: vec![ArmSegment {
                donor: donor.clone(),
                end: 1,
                state_after: ArmBoundaryState::from(person.target_state()),
            }],
            step_sources: vec![ArmStepSource::Copied {
                donor_step: seed.clone(),
                origin: ArmStepOrigin {
                    migration_id: donor,
                    step_id: seed,
                },
            }],
        },
    )
    .unwrap();
    build_verified_manifest(draft, (person.target_schema(), &context())).unwrap()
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
    let (person, join, _) = example_history();
    let arm = example_arm(&person);
    for (name, manifest) in [
        ("manifest-v1.json", &person),
        ("join-v2.json", &join),
        ("arm-v3.json", &arm),
    ] {
        let bytes = fs::read(fixtures().join(name)).unwrap();
        assert_eq!(bytes, encode_verified_manifest(manifest).unwrap(), "{name}");
    }
    let decoded = decode_verified_manifest(
        &fs::read(fixtures().join("manifest-v1.json")).unwrap(),
        (&schema(""), &context()),
    )
    .unwrap();
    assert_eq!(decoded, person);
    // A join decodes from its parents' target, the merged schema.
    let decoded = decode_verified_manifest(
        &fs::read(fixtures().join("join-v2.json")).unwrap(),
        (&schema(MERGED), &context()),
    )
    .unwrap();
    assert_eq!(
        encode_verified_manifest(&decoded).unwrap(),
        encode_verified_manifest(&join).unwrap()
    );

    assert_eq!(
        decode_verified_manifest(
            &fs::read(fixtures().join("arm-v3.json")).unwrap(),
            (person.target_schema(), &context())
        )
        .unwrap(),
        arm
    );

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
            "arm-v3.json",
            "merge-report.json",
            "merge-report-v2.json",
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
            "arm-v3.json" => Some(&arm),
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
    let (person, join, _) = example_history();
    fs::create_dir_all(fixtures()).unwrap();
    let arm = example_arm(&person);
    for (name, manifest) in [
        ("manifest-v1.json", &person),
        ("join-v2.json", &join),
        ("arm-v3.json", &arm),
    ] {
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

/// The text after `<!-- MARKER -->` in a fenced block of the reference.
fn fenced(marker: &str) -> String {
    let document = fs::read_to_string(root().join("docs/reference/migrations.md")).unwrap();
    let (_, rest) = document
        .split_once(&format!("<!-- {marker} -->\n"))
        .unwrap_or_else(|| panic!("{marker} is in the reference"));
    let (_, rest) = rest.split_once('\n').unwrap();
    let (block, _) = rest.split_once("\n```").unwrap();
    format!("{block}\n")
}

#[test]
fn documented_control_schemas_are_the_frozen_ones() {
    assert_eq!(
        fenced("migration-control-schema: journal"),
        JOURNAL_CONTROL_SCHEMA_TYPEQL
    );
    assert_eq!(
        fenced("migration-control-schema: managed"),
        MANAGED_FENCE_SCHEMA_TYPEQL
    );
}

#[test]
fn documented_bundle_shape_is_the_encoded_one() {
    let (_, _, history) = example_history();
    let bundle = encode_verified_migration_history_bundle(
        &VerifiedMigrationHistoryBundle::from_graph(&history).unwrap(),
    )
    .unwrap();
    let bundle: serde_json::Value = serde_json::from_slice(&bundle).unwrap();
    let keys = |value: &serde_json::Value| {
        value
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&bundle), ["content", "fingerprint", "format"]);
    assert_eq!(bundle["format"], "typebridge.migration-history-bundle/v1");
    assert_eq!(keys(&bundle["content"]), ["entries", "heads"]);
    let entries = bundle["content"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 6);
    for entry in entries {
        assert_eq!(
            keys(entry),
            [
                "manifest",
                "manifest_digest",
                "source_schema",
                "target_schema"
            ]
        );
    }
    assert_eq!(
        bundle["content"]["heads"],
        serde_json::json!([{"app_label": "example", "name": "0003_sync"}])
    );
    let document = fs::read_to_string(root().join("docs/reference/migrations.md")).unwrap();
    assert!(document.contains(
        r#"{"content":{"entries":[{"manifest":MANIFEST,"manifest_digest":H,"source_schema":DECLARED,"target_schema":DECLARED}],"heads":[ID]},"fingerprint":F,"format":"typebridge.migration-history-bundle/v1"}"#
    ));
}
