//! The committed SDK administration history remains replayable through the shipped CLI.
//!
//! The committed workspace is a 2.x authority on the retired
//! `typedb-3.12.1/v1` profile. This release refuses to select that profile,
//! so every generated or planned copy moves to `typedb-3.13.6/v1`: either
//! with the bridge 2.3.x `migration upgrade-profile` authors, or natively
//! regenerated.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod support;

/// Semantic profiles with measured servers; the matrix keeps its shape for a later line.
const MEASURED_PROFILES: &[&str] = &["typedb-3.13.6/v1"];

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/contracts/sdk_conformance/administration/workspace")
}

fn run(arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_type-bridge"))
        .current_dir(fixture())
        .args(arguments)
        .output()
        .expect("the shipped CLI runs against SDK administration")
}

#[test]
fn committed_retired_workspace_is_refused_but_its_history_replays_once_bridged() {
    let check = run(&["schema", "check"]);
    assert!(!check.status.success(), "the retired profile must refuse");
    assert!(
        String::from_utf8_lossy(&check.stderr)
            .contains("workspace requires the frozen TypeDB 3.13.6 semantic profile"),
        "{}",
        String::from_utf8_lossy(&check.stderr),
    );

    let temporary = tempfile::tempdir().expect("isolated workspace creates");
    support::prepare_administration_workspace_for(temporary.path(), "typedb-3.13.6/v1");
    for arguments in [["schema", "check"], ["migration", "plan"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_type-bridge"))
            .current_dir(temporary.path())
            .args(arguments)
            .output()
            .expect("the shipped CLI runs");
        assert!(
            output.status.success(),
            "{arguments:?} failed: {}",
            String::from_utf8_lossy(&output.stderr),
        );
        if arguments[1] == "plan" {
            assert_eq!(
                String::from_utf8(output.stdout).expect("plan output is UTF-8"),
                "administration/0001_initial  safety=Conditional  reversible=true\n\
                 administration/0002_expand-display-name  safety=Additive  reversible=true\n\
                 administration/0003_backfill-display-name  safety=BackfillRequired  reversible=true\n\
                 administration/0004_contract-legacy-name  safety=Destructive  reversible=true\n\
                 administration/0005_profile_upgrade_typedb_3_13_6  safety=FormalOnly  reversible=false\n",
            );
        }
    }
}

#[test]
fn all_four_generated_packages_embed_identical_canonical_history() {
    let temporary = tempfile::tempdir().expect("isolated workspace creates");
    support::prepare_administration_native_workspace_for(temporary.path(), "typedb-3.13.6/v1");
    let output = Command::new(env!("CARGO_BIN_EXE_type-bridge"))
        .current_dir(temporary.path())
        .args(["schema", "generate"])
        .output()
        .expect("schema generation runs");
    assert!(
        output.status.success(),
        "schema generation failed: {}",
        String::from_utf8_lossy(&output.stderr),
    );

    let mut canonical = None;
    for binding in ["python", "typescript", "rust", "c"] {
        let bytes = fs::read(
            temporary
                .path()
                .join("generated")
                .join(binding)
                .join("typebridge/migration-history.json"),
        )
        .unwrap_or_else(|error| panic!("{binding} history resource reads: {error}"));
        if let Some(expected) = &canonical {
            assert_eq!(&bytes, expected, "{binding} embedded different history");
        } else {
            canonical = Some(bytes);
        }
    }
    let canonical = canonical.expect("one canonical history resource");
    let history: serde_json::Value =
        serde_json::from_slice(&canonical).expect("history resource is JSON");
    assert_eq!(
        history["fingerprint"]["digest"],
        support::format2_history_fingerprint("typedb-3.13.6/v1")
    );
}

#[test]
fn generated_rust_public_facade_observes_the_administration_catalog() {
    let temporary = tempfile::tempdir().expect("isolated workspace creates");
    support::prepare_administration_native_workspace_for(temporary.path(), "typedb-3.13.6/v1");
    let generation = Command::new(env!("CARGO_BIN_EXE_type-bridge"))
        .current_dir(temporary.path())
        .args(["schema", "generate"])
        .output()
        .expect("schema generation runs");
    assert!(generation.status.success());

    let package = temporary.path().join("generated/rust");
    let manifest = package.join("Cargo.toml");
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../rust")
        .canonicalize()
        .expect("local Rust runtime resolves");
    let source = fs::read_to_string(&manifest).expect("generated manifest reads");
    fs::write(
        &manifest,
        source.replace(
            "type-bridge = { version = \"=3.0.0\", default-features = false }",
            &format!(
                "type-bridge = {{ path = {:?}, default-features = false }}",
                runtime
            ),
        ),
    )
    .expect("consumer binds the in-tree public runtime");
    fs::create_dir_all(package.join("src/bin")).expect("consumer bin directory creates");
    fs::write(
        package.join("src/bin/observe.rs"),
        r#"use type_bridge_generated_schema::open_migration_catalog;

fn main() {
    let catalog = open_migration_catalog().expect("generated catalog opens");
    let applied = (0..catalog.len())
        .map(|index| catalog.entry(index).expect("catalog entry").id().clone())
        .collect::<Vec<_>>();
    let apply = catalog.preview_apply(Vec::new(), None).expect("apply preview");
    let rollback = catalog
        .preview_rollback(applied.clone(), applied)
        .expect("rollback preview");
    let apply_order = (0..apply.len())
        .map(|index| {
            let entry = apply.entry(index).expect("apply entry");
            format!("{}/{}", entry.id().app_label().as_str(), entry.id().name().as_str())
        })
        .collect::<Vec<_>>();
    let rollback_order = (0..rollback.len())
        .map(|index| {
            let entry = rollback.entry(index).expect("rollback entry");
            format!("{}/{}", entry.id().app_label().as_str(), entry.id().name().as_str())
        })
        .collect::<Vec<_>>();
    let backfills = (0..apply.len())
        .map(|index| apply.entry(index).expect("apply entry").backfill_count())
        .sum::<usize>();
    println!(
        "{}|{}|{}|{}|{}",
        catalog.len(),
        catalog.fingerprint().digest().to_hex(),
        apply_order.join(","),
        rollback_order.join(","),
        backfills,
    );
}
"#,
    )
    .expect("source-bound producer writes");
    let target = support::cargo_target();
    let observation = Command::new("cargo")
        .current_dir(&package)
        .env("CARGO_TARGET_DIR", target)
        .args(["run", "--quiet", "--bin", "observe"])
        .output()
        .expect("generated Rust producer runs");
    assert!(
        observation.status.success(),
        "producer failed: {}",
        String::from_utf8_lossy(&observation.stderr),
    );
    let fields = String::from_utf8(observation.stdout)
        .expect("observation is UTF-8")
        .trim()
        .split('|')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(fields.len(), 5);
    assert_eq!(fields[0], "4");
    assert_eq!(
        fields[1],
        support::format2_history_fingerprint("typedb-3.13.6/v1")
    );
    assert_eq!(
        fields[2],
        "administration/0001_initial,administration/0002_expand-display-name,administration/0003_backfill-display-name,administration/0004_contract-legacy-name",
    );
    assert_eq!(
        fields[3],
        "administration/0004_contract-legacy-name,administration/0003_backfill-display-name,administration/0002_expand-display-name,administration/0001_initial",
    );
    assert_eq!(fields[4], "1");
}

#[test]
fn per_run_copy_on_a_newer_profile_bridges_the_committed_history() {
    let committed = fs::read(fixture().join("typebridge.yaml")).expect("manifest reads");
    let temporary = tempfile::tempdir().expect("isolated workspace creates");
    support::prepare_administration_workspace_for(temporary.path(), "typedb-3.13.6/v1");
    assert_eq!(
        fs::read(fixture().join("typebridge.yaml")).expect("manifest reads"),
        committed,
        "the committed workspace stays byte-identical",
    );
    let plan = Command::new(env!("CARGO_BIN_EXE_type-bridge"))
        .current_dir(temporary.path())
        .args(["migration", "plan"])
        .output()
        .expect("migration plan runs");
    assert!(
        plan.status.success(),
        "migration plan failed: {}",
        String::from_utf8_lossy(&plan.stderr),
    );
    let stdout = String::from_utf8(plan.stdout).expect("plan output is UTF-8");
    assert!(
        stdout.ends_with(
            "administration/0004_contract-legacy-name  safety=Destructive  reversible=true\n\
             administration/0005_profile_upgrade_typedb_3_13_6  safety=FormalOnly  reversible=false\n"
        ),
        "{stdout}"
    );
}

#[test]
fn native_profile_copies_keep_four_reversible_migrations() {
    let committed = fs::read(fixture().join("typebridge.yaml")).expect("committed manifest");
    for profile in MEASURED_PROFILES.iter().copied() {
        let temporary = tempfile::tempdir().expect("native workspace");
        support::prepare_administration_native_workspace_for(temporary.path(), profile);
        let output = Command::new(env!("CARGO_BIN_EXE_type-bridge"))
            .current_dir(temporary.path())
            .args(["schema", "generate"])
            .output()
            .expect("native generation");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = fs::read(
            temporary
                .path()
                .join("generated/rust/typebridge/migration-history.json"),
        )
        .expect("native history");
        let history: serde_json::Value = serde_json::from_slice(&raw).expect("history JSON");
        let entries = history["content"]["entries"].as_array().expect("entries");
        assert_eq!(entries.len(), 4);
        for entry in entries {
            let manifest = &entry["manifest"];
            assert_eq!(manifest["safety"]["reversible"], true);
            assert_eq!(manifest["contract"]["semantic_profile"]["id"], profile);
        }
        assert_eq!(
            history["fingerprint"]["digest"],
            support::format2_history_fingerprint(profile)
        );
        let backfill = &entries[2]["manifest"]["steps"][0]["plan"];
        assert_eq!(backfill["mode"], "isa");
        assert_eq!(backfill["format"], 2);
    }
    assert_eq!(
        fs::read(fixture().join("typebridge.yaml")).unwrap(),
        committed
    );
}

/// Not a test: writes the format-2 administration workspace that the
/// standalone CLI artifact smoke applies with the shipped binary alone.
/// The historical format-1 fixture cannot execute its backfill as new work.
#[test]
#[ignore = "workspace writer; requires TYPE_BRIDGE_FORMAT2_ADMINISTRATION_WORKSPACE"]
fn write_format2_administration_workspace() {
    let destination = PathBuf::from(
        std::env::var_os("TYPE_BRIDGE_FORMAT2_ADMINISTRATION_WORKSPACE")
            .expect("TYPE_BRIDGE_FORMAT2_ADMINISTRATION_WORKSPACE names the output directory"),
    );
    assert!(
        !destination.exists(),
        "the format-2 workspace destination must not exist yet"
    );
    support::prepare_administration_native_workspace_for(&destination, "typedb-3.13.6/v1");
}

/// The committed native workspace the standalone CLI artifact smokes copy is
/// exactly what the native move to typedb-3.13.6/v1 writes.
#[test]
fn committed_native_workspace_is_the_native_move() {
    fn tree(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut files = std::collections::BTreeMap::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(&directory).expect("workspace directory reads") {
                let path = entry.expect("workspace entry reads").path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let relative = path.strip_prefix(root).unwrap().to_path_buf();
                    files.insert(relative, fs::read(&path).expect("workspace file reads"));
                }
            }
        }
        files
    }
    let temporary = tempfile::tempdir().expect("isolated workspace creates");
    let written = temporary.path().join("workspace");
    support::prepare_administration_native_workspace_for(&written, "typedb-3.13.6/v1");
    let committed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/contracts/sdk_conformance/administration/native-workspace");
    assert_eq!(tree(&written), tree(&committed));
}

/// The merged history every SDK producer opens beside its package history
/// plans, offline, exactly what `merged-history-oracle.json` freezes.
#[test]
fn the_merged_administration_history_matches_its_frozen_oracle() {
    use std::collections::BTreeSet;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::managed_scope::ManagedScopeId;
    use type_bridge_contract::migration::MigrationId;
    use type_bridge_schema::ManagedDeltaContext;
    use type_bridge_schema_migration::{MigrationApplyTarget, MigrationCatalog};

    let profile = support::sdk_profile_matrix::requested("administration").semantic_profile;
    let oracles: serde_json::Value = serde_json::from_slice(
        &fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../../tests/contracts/sdk_conformance/administration/merged-history-oracle.json",
        ))
        .expect("merged-history oracle reads"),
    )
    .expect("merged-history oracle is JSON");
    let oracle = &oracles[profile.as_str()];
    let context = ManagedDeltaContext::new(
        ManagedScopeId::new("administration").unwrap(),
        SemanticProfileId::new(profile.as_str()).unwrap(),
        type_bridge_schema_migration::migration_runtime_capability_vocabulary().unwrap(),
    );
    let catalog = MigrationCatalog::open(&support::merged_administration_history(), &context)
        .expect("the merged bundle opens like a package history");
    let text = |id: &MigrationId| format!("{}/{}", id.app_label().as_str(), id.name().as_str());
    let order = |applied: &[&str]| {
        let applied = applied
            .iter()
            .map(|name| MigrationId::new("administration", *name).unwrap())
            .collect::<BTreeSet<_>>();
        catalog
            .preview_apply(&applied, &MigrationApplyTarget::DefaultHead)
            .unwrap()
            .migrations()
            .iter()
            .map(|migration| text(migration.manifest().id()))
            .collect::<Vec<_>>()
    };
    let join_order = order(&["0001_site", "0002_south"]);
    let observed = serde_json::json!({
        "catalog_entries": catalog.entries().len(),
        "catalog_fingerprint": catalog.fingerprint().digest().to_hex(),
        "fresh_order": order(&[]),
        "join_order": join_order,
        "join_status": "applied",
        "remaining": order(&["0001_site", "0002_south", "0003_sync-arm-2", "0003_sync"]).len(),
    });
    assert_eq!(&observed, oracle);
    assert_eq!(
        catalog.heads().iter().map(text).collect::<Vec<_>>(),
        ["administration/0003_sync"]
    );
}
