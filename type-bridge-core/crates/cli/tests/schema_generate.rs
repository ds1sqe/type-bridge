//! Offline `schema generate`: every configured projection lands on disk
//! deterministically through the shipped binary.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use type_bridge_contract::capability::CapabilityId;
use type_bridge_contract::schema::{decode_declared_schema, encode_declared_schema};
use type_bridge_schema::{
    decode_schema_authority, encode_schema_authority, schema_authority_capability_vocabulary,
};

fn run_cli(workspace: &Path, arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_type-bridge"))
        .current_dir(workspace)
        .args(arguments)
        .output()
        .expect("the type-bridge binary runs")
}

fn assert_success(output: &std::process::Output, step: &str) {
    assert!(
        output.status.success(),
        "{step} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        for entry in fs::read_dir(&directory).expect("output directory reads") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .expect("generated file confined to output root")
                    .to_string_lossy()
                    .into_owned();
                files.insert(relative, fs::read(&path).expect("generated file reads"));
            }
        }
    }
    files
}

fn contains_hex_bytes(source: &str, needle: &[u8]) -> bool {
    let encoded = needle
        .iter()
        .map(|byte| format!("0x{byte:02x}u, "))
        .collect::<String>();
    source.contains(&encoded)
}

#[test]
fn published_split_yaml_v1_fixture_passes_offline_schema_check() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/fixtures/split-yaml-v1");
    let output = run_cli(&fixture, &["schema", "check"]);
    assert_success(&output, "published split-YAML V1 fixture");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("schema sources are valid"),
        "schema check omitted its success contract: {}",
        String::from_utf8_lossy(&output.stdout),
    );
}

#[test]
fn documented_examples_complete_the_unchanged_offline_journey() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir(root.join("schema")).expect("schema directory");
    for relative in [
        "typebridge.yaml",
        "schema/schema.yaml",
        "schema/application.yaml",
    ] {
        fs::copy(source.join(relative), root.join(relative))
            .unwrap_or_else(|error| panic!("copy documented {relative}: {error}"));
    }

    for (step, arguments) in [
        ("schema check", vec!["schema", "check"]),
        ("schema generate", vec!["schema", "generate"]),
        (
            "migration make",
            vec!["migration", "make", "--name", "initial"],
        ),
        ("migration plan", vec!["migration", "plan"]),
    ] {
        let output = run_cli(root, &arguments);
        assert_success(&output, step);
        if step == "migration plan" {
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("examples/0001_initial"),
                "documented plan omitted the generated initial migration: {}",
                String::from_utf8_lossy(&output.stdout),
            );
        }
    }
    assert!(
        root.join("migrations/0001_initial.tbmigration.json")
            .is_file(),
        "migration make did not create the configured absent directory and manifest",
    );
    assert!(root.join("migrations/0001_initial.typeql").is_file());
}

#[test]
fn schema_generate_bindings_only_embed_authority_without_standalone_json() {
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("schema")).expect("schema directory");
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    fs::write(
        root.join("typebridge.yaml"),
        "format: typebridge.workspace/v1\n\
         schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: bindings-only\n\
         compatibility:\n  semantic-profile: typedb-3.13.6/v1\n\
         migrations:\n  directory: migrations/v2\n  app-label: bindingsonly\n\
         bindings:\n  python:\n    output: generated/python\n  typescript:\n    \
         output: generated/typescript\n  rust:\n    output: generated/rust\n  c:\n    output: generated/c\n",
    )
    .expect("manifest writes");
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [application.yaml]\n",
    )
    .expect("schema set writes");
    fs::write(
        root.join("schema/application.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  person-id: { value: string }\n  get: { value: integer }\n  where: { value: string }\n  replace-player: { value: string }\n\
         entities:\n  person:\n    owns:\n      person-id: { key: true }\n      get: { card: 1 }\n      where: { card: 1 }\n      replace-player: { card: 1 }\n",
    )
    .expect("schema writes");

    let output = run_cli(root, &["schema", "generate"]);
    assert_success(&output, "bindings-only schema generate");
    let messages = String::from_utf8_lossy(&output.stderr);
    let model = fs::read_to_string(root.join("generated/python/models/_models_0.py")).unwrap();
    let stub = fs::read_to_string(root.join("generated/python/models/_models_0.pyi")).unwrap();
    assert!(messages.contains("Python model Person: schema member where projects to where_"));
    assert!(model.contains("    where_:"));
    assert!(stub.contains("\n    where_: "));
    assert!(messages.contains("Python model models.Person: schema member get projects to get_"));
    assert!(messages.contains(
        "Python model models.Person: schema member replace-player projects to replace_player_"
    ));
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("generated schema authority at"),
        "bindings-only generation reported an unconfigured standalone authority: {}",
        String::from_utf8_lossy(&output.stdout),
    );

    let embedded_sources = [
        (
            "typescript",
            root.join("generated/typescript/src/authority.ts"),
            "export const SCHEMA_AUTHORITY_JSON = ",
        ),
        (
            "rust",
            root.join("generated/rust/src/schema.rs"),
            "pub(crate) const SCHEMA_AUTHORITY_JSON: &str = ",
        ),
    ];
    let available = schema_authority_capability_vocabulary();
    let canonical_authority =
        fs::read(root.join("generated/python/typebridge/authority.json")).unwrap();
    for (target, path, assignment) in embedded_sources {
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{target} embedded authority reads: {error}"));
        let literal = source
            .split_once(assignment)
            .unwrap_or_else(|| panic!("{target} output omitted its private authority assignment"))
            .1
            .trim_start();
        let embedded = serde_json::Deserializer::from_str(literal)
            .into_iter::<String>()
            .next()
            .unwrap_or_else(|| panic!("{target} output omitted its authority string"))
            .unwrap_or_else(|error| panic!("{target} authority string decodes: {error}"))
            .into_bytes();
        let authority = decode_schema_authority(&embedded, &available)
            .unwrap_or_else(|error| panic!("{target} embedded authority verifies: {error}"));
        assert_eq!(
            encode_schema_authority(&authority),
            embedded,
            "{target} did not embed canonical schema-authority bytes",
        );
        assert_eq!(
            embedded, canonical_authority,
            "{target} authority differs from Python"
        );
    }
    assert!(
        root.join("generated/c/include/tb_bindingsonly/models.h")
            .is_file(),
        "bindings-only generation omitted the configured C package",
    );

    assert!(
        !snapshot(&root.join("generated"))
            .keys()
            .any(|path| path.ends_with("schema-authority.json")),
        "bindings-only generation emitted a standalone schema-authority JSON",
    );
}

#[test]
fn schema_generate_emits_all_configured_projections_deterministically() {
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    fs::write(
        root.join("typebridge.yaml"),
        "format: typebridge.workspace/v1\n\
         schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: gen-smoke\n\
         compatibility:\n  semantic-profile: typedb-3.13.6/v1\n  require: [schema.transition.define]\n\
         migrations:\n  directory: migrations/v2\n  app-label: gen-smoke_v1\n\
         bindings:\n  python:\n    output: generated/python\n  typescript:\n    \
         output: generated/typescript\n  rust:\n    output: generated/rust\n  c:\n    output: generated/c\n\
         artifacts:\n  schema-authority:\n    output: generated/schema-authority.json\n",
    )
    .expect("manifest writes");
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  nickname: { value: string }\n  tag: { value: string }\n\
         entities:\n  person:\n    owns:\n      nickname: { card: { min: 0, max: 1 } }\n      tag: { card: { min: 0, max: 3 }, ordered: true, distinct: true }\n  employee: { sub: { type: person } }\n\
         relations:\n  membership:\n    relates:\n      member: { card: { min: 0, max: 3 }, ordered: true, distinct: true }\n\
         plays:\n  person:\n    membership:\n      member: { card: { min: 0, max: 1 } }\n",
    )
    .expect("schema writes");

    let first_output = run_cli(root, &["schema", "generate"]);
    assert_success(&first_output, "schema generate");
    assert!(
        String::from_utf8_lossy(&first_output.stdout).contains("for c into"),
        "schema generation did not report the C target by its stable spelling: {}",
        String::from_utf8_lossy(&first_output.stdout),
    );

    let mut snapshots = BTreeMap::new();
    for target in ["python", "typescript", "rust", "c"] {
        let output_root = root.join("generated").join(target);
        let files = snapshot(&output_root);
        assert!(
            !files.is_empty(),
            "{target} projection produced no files under {}",
            output_root.display(),
        );
        let projected_name = if target == "c" {
            "tb_gen_smoke_v1_employee"
        } else {
            "Employee"
        };
        assert!(
            files
                .values()
                .any(|contents| { String::from_utf8_lossy(contents).contains(projected_name) }),
            "{target} projection omitted the expanded-sub employee type",
        );
        assert!(
            files.values().any(|contents| {
                let source = String::from_utf8_lossy(contents);
                (source.contains("ordered_list") && source.contains("distinct"))
                    || (contains_hex_bytes(&source, b"ordered_list")
                        && contains_hex_bytes(&source, b"distinct"))
            }),
            "{target} projection omitted ordered-distinct collection authority",
        );
        snapshots.insert(target, files);
    }
    assert!(
        root.join("generated/c/include/tb_gen_smoke_v1/models.h")
            .is_file(),
        "C output path did not use the exact app-label-derived symbol prefix",
    );
    let authority_path = root.join("generated/schema-authority.json");
    let authority_bytes = fs::read(&authority_path).expect("generated authority artifact reads");
    let available = schema_authority_capability_vocabulary();
    let authority = decode_schema_authority(&authority_bytes, &available)
        .expect("generated authority artifact reconstructs without schema sources");
    assert!(
        authority.required_capabilities().contains(
            &CapabilityId::new("schema.transition.define")
                .expect("additive execution capability is canonical")
        ),
        "generated authority omitted the additive workspace requirement",
    );
    assert_eq!(
        encode_schema_authority(&authority),
        authority_bytes,
        "generated authority artifact must already use canonical bytes",
    );
    let authority_value: serde_json::Value =
        serde_json::from_slice(&authority_bytes).expect("authority is canonical JSON");
    let authority_digest = authority_value["authority_fingerprint"]["digest"]
        .as_str()
        .expect("authority fingerprint digest is a string");
    for target in ["python", "typescript", "rust"] {
        assert!(
            snapshots[target]
                .values()
                .any(|contents| { String::from_utf8_lossy(contents).contains(authority_digest) }),
            "{target} projection did not embed the generated server authority identity",
        );
    }

    // A second run must succeed over the existing outputs and reproduce
    // byte-identical files: generation is deterministic and atomic
    // overwrite leaves no temporary artifacts behind.
    assert_success(
        &run_cli(root, &["schema", "generate"]),
        "schema generate rerun",
    );
    for target in ["python", "typescript", "rust", "c"] {
        let files = snapshot(&root.join("generated").join(target));
        assert_eq!(
            &files, &snapshots[target],
            "{target} projection changed between identical runs",
        );
        assert!(
            files.keys().all(|path| !path.contains("typebridge-tmp")),
            "temporary files leaked into the {target} output",
        );
    }
    assert_eq!(
        fs::read(&authority_path).expect("generated authority artifact rereads"),
        authority_bytes,
        "authority artifact changed between identical generation runs",
    );

    let declared_path = root.join("generated/authority/declared-schema.json");
    assert_success(
        &run_cli(
            root,
            &[
                "schema",
                "export-declared",
                "--output",
                "generated/authority/declared-schema.json",
            ],
        ),
        "schema export-declared",
    );
    let first = fs::read(&declared_path).expect("declared artifact reads");
    let decoded = decode_declared_schema(&first).expect("declared artifact decodes");
    assert_eq!(
        encode_declared_schema(&decoded).expect("declared artifact re-encodes"),
        first,
        "CLI output must already be canonical low-level bytes",
    );
    assert_success(
        &run_cli(
            root,
            &[
                "schema",
                "export-declared",
                "--output",
                "generated/authority/declared-schema.json",
            ],
        ),
        "schema export-declared rerun",
    );
    assert_eq!(
        fs::read(&declared_path).expect("declared artifact rereads"),
        first,
        "declared artifact changed between identical runs",
    );

    let escaped = run_cli(
        root,
        &["schema", "export-declared", "--output", "../escaped.json"],
    );
    assert!(
        !escaped.status.success(),
        "escaping low-level output unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&escaped.stderr).contains("confined portable workspace path"),
        "escaping output did not return the stable confinement diagnostic: {}",
        String::from_utf8_lossy(&escaped.stderr),
    );
    assert!(!root.parent().unwrap().join("escaped.json").exists());
}

#[test]
fn schema_generate_supports_a_root_level_schema_set_and_json_authority() {
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    fs::write(
        root.join("typebridge.yaml"),
        "format: typebridge.workspace/v1\n\
         schema:\n  root: schema.yaml\n  ownership: exclusive\n  managed-scope: root-smoke\n\
         compatibility:\n  semantic-profile: typedb-3.13.6/v1\n\
         migrations:\n  directory: migrations/v2\n  app-label: rootsmoke\n\
         bindings:\n  python:\n    output: generated/python\n\
         artifacts:\n  schema-authority:\n    output: generated/schema-authority.json\n",
    )
    .expect("workspace manifest writes");
    fs::write(
        root.join("schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .expect("root schema set writes");
    fs::write(
        root.join("model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n\
         entities:\n  person: { owns: [name] }\n",
    )
    .expect("root schema source writes");

    assert_success(
        &run_cli(root, &["schema", "generate"]),
        "root-level schema generate",
    );
    let authority = root.join("generated/schema-authority.json");
    assert!(authority.is_file(), "schema authority was not emitted");
    assert!(root.join("generated/python/_authority.py").is_file());
}

#[cfg(unix)]
#[test]
fn schema_generate_rejects_symlinked_output_directory() {
    use std::os::unix::fs::symlink;

    let workspace = tempfile::tempdir().expect("workspace directory");
    let outside = tempfile::tempdir().expect("outside directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    fs::create_dir(root.join("generated")).expect("generated parent");
    symlink(outside.path(), root.join("generated/python")).expect("output symlink");
    fs::write(
        root.join("typebridge.yaml"),
        "format: typebridge.workspace/v1\n\
         schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: gen-link\n\
         compatibility:\n  semantic-profile: typedb-3.13.6/v1\n\
         migrations:\n  directory: migrations/v2\n  app-label: genlink\n\
         bindings:\n  python:\n    output: generated/python\n",
    )
    .expect("manifest writes");
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n\
         entities:\n  person: { owns: [name] }\n",
    )
    .expect("schema writes");

    let output = run_cli(root, &["schema", "generate"]);
    assert!(
        !output.status.success(),
        "symlinked output unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("real directory, not a link"),
        "unexpected diagnostic: {}",
        String::from_utf8_lossy(&output.stderr),
    );
    assert_eq!(
        fs::read_dir(outside.path()).expect("outside reads").count(),
        0,
        "generation escaped into the symlink target",
    );

    let declared = run_cli(
        root,
        &[
            "schema",
            "export-declared",
            "--output",
            "generated/python/declared-schema.json",
        ],
    );
    assert!(
        !declared.status.success(),
        "declared-schema export through a symlink unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&declared.stderr).contains("real directory, not a link"),
        "unexpected declared-schema diagnostic: {}",
        String::from_utf8_lossy(&declared.stderr),
    );
    assert_eq!(
        fs::read_dir(outside.path()).expect("outside reads").count(),
        0,
        "declared-schema export escaped into the symlink target",
    );

    fs::remove_file(root.join("generated/python")).expect("remove directory symlink");
    fs::create_dir(root.join("generated/python")).expect("real output directory");
    let outside_file = outside.path().join("victim.py");
    fs::write(&outside_file, b"untouched").expect("outside file writes");
    symlink(&outside_file, root.join("generated/python/_models.py")).expect("final output symlink");

    let output = run_cli(root, &["schema", "generate"]);
    assert!(
        !output.status.success(),
        "symlinked final output unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("regular file"),
        "unexpected final-output diagnostic: {}",
        String::from_utf8_lossy(&output.stderr),
    );
    assert_eq!(
        fs::read(&outside_file).expect("outside file reads"),
        b"untouched",
        "generation followed the final output symlink",
    );
}

#[test]
fn schema_generate_rejects_hostile_c_target_before_publishing_any_new_output() {
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    fs::write(
        root.join("typebridge.yaml"),
        "format: typebridge.workspace/v1\n\
         schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: gen-batch\n\
         compatibility:\n  semantic-profile: typedb-3.13.6/v1\n\
         migrations:\n  directory: migrations/v2\n  app-label: genbatch\n\
         bindings:\n  python:\n    output: generated/python\n",
    )
    .expect("initial manifest writes");
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n\
         entities:\n  person: { owns: [name] }\n",
    )
    .expect("initial schema writes");
    assert_success(
        &run_cli(root, &["schema", "generate"]),
        "initial Python generation",
    );
    let accepted_python = snapshot(&root.join("generated/python"));

    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  nickname: { value: string }\n\
         entities:\n  person: { owns: [nickname] }\n  company: { owns: [nickname] }\n",
    )
    .expect("changed schema writes");
    fs::write(
        root.join("typebridge.yaml"),
        "format: typebridge.workspace/v1\n\
         schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: gen-batch\n\
         compatibility:\n  semantic-profile: typedb-3.13.6/v1\n\
         migrations:\n  directory: migrations/v2\n  app-label: genbatch\n\
         bindings:\n  python:\n    output: generated/python\n  c:\n    output: generated/c\n\
         artifacts:\n  schema-authority:\n    output: generated/schema-authority.json\n",
    )
    .expect("expanded manifest writes");
    fs::create_dir_all(root.join("generated/c/src/models.c"))
        .expect("hostile C final directory creates");

    let output = run_cli(root, &["schema", "generate"]);
    assert!(
        !output.status.success(),
        "generation with a hostile later target unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("regular file, not a link or special entry"),
        "unexpected hostile-target diagnostic: {}",
        String::from_utf8_lossy(&output.stderr),
    );
    assert_eq!(
        snapshot(&root.join("generated/python")),
        accepted_python,
        "the earlier accepted Python generation changed before the C target rejected",
    );
    assert!(
        !root.join("generated/c/CMakeLists.txt").exists()
            && !root.join("generated/c/include").exists(),
        "part of the C package was published before its hostile target rejected",
    );
    assert!(
        snapshot(&root.join("generated")).keys().all(|path| {
            !path.contains("typebridge-tmp")
                && !path.contains("typebridge-backup")
                && !path.contains("typebridge-rollback")
        }),
        "generation leaked a temporary or backup after prevalidation rejection",
    );
    assert!(
        !root.join("generated/schema-authority.json").exists(),
        "schema authority was published despite an earlier batch rejection",
    );
}

#[test]
fn structs_refuse_migration_authoring_and_migration_enabled_schema_check() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(root.join("schema/model.yaml"), "format: typebridge.schema/v2\nstructs:\n  stats:\n    fields: [{name: wins, type: integer}]\n").unwrap();
    let manifest = "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: struct-check\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: structs\nenvironments:\n  dev:\n    database: unused\n    uri: localhost:1730\n    migrate: 'false'\n    credential:\n      username: env:UNRESOLVED_USERNAME\n      password: env:UNRESOLVED_PASSWORD\n";
    fs::write(root.join("typebridge.yaml"), manifest).unwrap();
    assert_success(
        &run_cli(root, &["schema", "check"]),
        "struct-only schema remains valid",
    );
    let output = run_cli(root, &["migration", "make", "--name", "initial"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unsupported_struct_migration"));
    fs::write(
        root.join("typebridge.yaml"),
        manifest.replace("migrate: 'false'", "migrate: 'true'"),
    )
    .unwrap();
    assert!(!run_cli(root, &["schema", "check"]).status.success());
}

#[test]
fn abstract_attribute_ownership_refusal_is_scoped_to_configured_codegen() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(
        root.join("schema/model.yaml"),
        include_str!("../../schema-codegen/tests/fixtures/abstract-owned-attribute.yaml"),
    )
    .unwrap();
    let manifest = "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: abstract-check\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: abstractcheck\n";
    fs::write(root.join("typebridge.yaml"), manifest).unwrap();
    assert_success(
        &run_cli(root, &["schema", "check"]),
        "schema-only abstract ownership",
    );
    fs::write(
        root.join("typebridge.yaml"),
        format!("{manifest}bindings:\n  python:\n    output: generated/python\n"),
    )
    .unwrap();
    let output = run_cli(root, &["schema", "check"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("projection_abstract_attribute_ownership"),
        "{error}"
    );
    assert!(error.contains("model.yaml:10:"), "{error}");
    assert!(error.contains("thing") && error.contains("tag"), "{error}");
    assert!(!root.join("generated").exists());
    assert_success(
        &run_cli(root, &["migration", "make", "--name", "initial"]),
        "valid abstract ownership remains migratable",
    );
    assert!(!run_cli(root, &["schema", "generate"]).status.success());
    assert!(!root.join("generated").exists());
}

#[test]
fn c_generation_reports_projection_and_token_collisions() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(root.join("typebridge.yaml"), "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: shop\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: shop\nbindings:\n  c: {output: generated/c}\n").unwrap();
    for declarations in [
        "  order-line: {}\n  order_line: {}",
        "  order_line: {}\n  order-line: {}",
    ] {
        fs::write(root.join("schema/model.yaml"), format!(
            "format: typebridge.schema/v2\nattributes:\n  code: {{value: string}}\n  item-code: {{value: string}}\nentities:\n  item: {{}}\n  item-model: {{}}\n  item-match: {{}}\n  item-insert: {{}}\n  item-manager: {{}}\n  item-insert-batch-builder: {{}}\n  item-query-exact-binding: {{}}\n  item-plan-view-t: {{}}\n  item-where: {{}}\n  line: {{owns: [item-code]}}\n  line-item: {{owns: [code]}}\n{declarations}\n"
        )).unwrap();
        let output = run_cli(root, &["schema", "generate"]);
        assert_success(&output, "C collision generation");
        let messages = String::from_utf8(output.stderr).unwrap();
        for name in [
            "tb_shop_item_match_2",
            "tb_shop_item_insert_2",
            "tb_shop_item_manager_2",
            "tb_shop_item_insert_batch_builder_2",
            "tb_shop_item_query_exact_binding_2",
            "tb_shop_item_plan_view_t_2",
            "tb_shop_item_where_2",
            "tb_shop_order_line_2",
            "tb_shop_code_2",
            "tb_shop_item_model_2",
        ] {
            assert!(
                messages.contains(&format!("projects to {name}")),
                "{messages}"
            );
        }
        let header = fs::read_to_string(root.join("generated/c/include/tb_shop/models.h")).unwrap();
        for name in [
            "tb_shop_item_model_2",
            "tb_shop_line_item_code_field",
            "tb_shop_line_item_code_2_field",
        ] {
            assert!(
                header.contains(&format!(
                    "static const type_bridge_projected_token_v1_t {name} = TB_SHOP_PROJECTED_TOKEN("
                )),
                "{name}"
            );
        }
        assert!(!header.contains("projected_model_token_"));
    }
}

/// Generate a C-only workspace and return every `tb_my_` identifier it emits.
fn generated_c_identifiers(app_label: &str, entity: &str, c_binding: &str) -> BTreeSet<String> {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(
        root.join("schema/model.yaml"),
        format!("format: typebridge.schema/v2\nentities:\n  {entity}: {{}}\n"),
    )
    .unwrap();
    fs::write(root.join("typebridge.yaml"), format!("format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: {app_label}\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: {app_label}\nbindings:\n  c:\n    output: generated/c\n{c_binding}")).unwrap();
    assert_success(&run_cli(root, &["schema", "generate"]), app_label);
    let mut identifiers = BTreeSet::new();
    for contents in snapshot(&root.join("generated/c")).values() {
        let source = String::from_utf8_lossy(contents);
        for (start, _) in source.match_indices("tb_my_") {
            if source[..start]
                .bytes()
                .next_back()
                .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
            {
                continue;
            }
            let length = source[start..]
                .bytes()
                .take_while(|byte| *byte == b'_' || byte.is_ascii_alphanumeric())
                .count();
            identifiers.insert(source[start..start + length].to_owned());
        }
    }
    identifiers
}

#[test]
fn c_runtime_helper_collision_names_the_symbol_and_c_prefix_resolves_it() {
    // App label `integer-64` derives `tb_integer_64`, the runtime helper family,
    // so entity `add` would emit the runtime's `tb_integer_64_add`.
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(
        root.join("schema/model.yaml"),
        "format: typebridge.schema/v2\nentities:\n  add: {}\n",
    )
    .unwrap();
    let manifest = |c_binding: &str| {
        format!(
            "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: integer-64\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: integer-64\nbindings:\n  c:\n    output: generated/c\n{c_binding}"
        )
    };
    fs::write(root.join("typebridge.yaml"), manifest("")).unwrap();
    let output = run_cli(root, &["schema", "generate"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("c_emitter_generated_symbol_collision"),
        "{stderr}"
    );
    assert!(
        stderr
            .contains("generated C name tb_integer_64_add collides with a runtime plan identifier"),
        "{stderr}"
    );
    assert!(stderr.contains("bindings.c.prefix"), "{stderr}");

    fs::write(
        root.join("typebridge.yaml"),
        manifest("    prefix: tb_counter\n"),
    )
    .unwrap();
    assert_success(
        &run_cli(root, &["schema", "generate"]),
        "prefixed generation",
    );
    assert!(
        root.join("generated/c/include/tb_counter/models.h")
            .is_file()
    );
}

#[test]
fn c_prefix_and_type_name_overrides_resolve_cross_package_clashes() {
    // Prefixes are the plain snake-cased app label, so apps `my-shop` and
    // `my_shop` share every package symbol; the linker would report them.
    let other = generated_c_identifiers("my-shop", "item", "");
    assert!(
        other.contains("tb_my_shop_schema_package_open"),
        "{other:?}"
    );
    let same_prefix = generated_c_identifiers("my_shop", "item", "");
    assert!(
        same_prefix.contains("tb_my_shop_schema_package_open"),
        "{same_prefix:?}"
    );
    let prefixed = generated_c_identifiers("my_shop", "item", "    prefix: tb_my_shop2\n");
    assert!(
        prefixed.contains("tb_my_shop2_schema_package_open"),
        "{prefixed:?}"
    );
    assert_eq!(prefixed.intersection(&other).count(), 0, "{prefixed:?}");

    // App `my` with entity `shop-item` meets app `my-shop` with entity `item`
    // at `tb_my_shop_item`; a model-name override resolves that clash.
    let clashing = generated_c_identifiers("my", "shop-item", "");
    let shared = clashing.intersection(&other).collect::<Vec<_>>();
    assert!(
        shared.iter().any(|name| *name == "tb_my_shop_item_model"),
        "{shared:?}"
    );
    let renamed = generated_c_identifiers(
        "my",
        "shop-item",
        "    type-names:\n      entity:\n        shop-item: tb_my_stock_item\n",
    );
    assert!(renamed.contains("tb_my_stock_item_model"), "{renamed:?}");
    assert_eq!(renamed.intersection(&other).count(), 0, "{renamed:?}");
}

#[test]
fn reserved_member_names_check_and_generate_for_all_configured_targets() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(
        root.join("schema/model.yaml"),
        include_str!("../../schema-codegen/tests/fixtures/reserved-member-names.yaml"),
    )
    .unwrap();
    fs::write(root.join("typebridge.yaml"), "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: reserved-check\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: reservedcheck\nbindings:\n  python: {output: generated/python}\n  typescript: {output: generated/typescript}\n  rust: {output: generated/rust}\n  c: {output: generated/c}\n").unwrap();
    assert_success(
        &run_cli(root, &["schema", "check"]),
        "reserved names schema check",
    );
    assert!(!root.join("generated").exists());
    let output = run_cli(root, &["schema", "generate"]);
    assert_success(&output, "reserved names generation");
    let messages = String::from_utf8(output.stderr).unwrap();
    for notice in [
        "TypeScript model Sample: schema member kind projects to kind_",
        "TypeScript model Shared: schema member select projects to select_",
        "TypeScript model Shared: schema member select projects to select__2",
        "TypeScript model Shared: schema member x projects to x_2",
        "Python model Sample: schema member is-collection projects to is_collection_",
        "Python model Sample: schema member selected-model projects to selected_model_",
        "Python model Shared: schema member select projects to select_",
        "Python model Shared: schema member select projects to select__2",
        "Python model Shared: schema member x projects to x_2",
        "Rust model Sample: schema member binding-key projects to binding_key_",
    ] {
        assert!(
            messages.contains(notice),
            "missing {notice:?} in {messages}"
        );
    }
    assert!(root.join("generated/python/_models.py").is_file());
    assert!(root.join("generated/typescript/src/models.ts").is_file());
    assert!(root.join("generated/rust/src/read.rs").is_file());
    assert!(root.join("generated/c/src/models.c").is_file());

    fs::write(
        root.join("schema/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: {value: string}\n  name_: {value: string}\nentities:\n  sample:\n    owns: [name, name_]\n",
    )
    .unwrap();
    let config = fs::read_to_string(root.join("typebridge.yaml")).unwrap();
    let (workspace, _) = config.split_once("bindings:").unwrap();
    fs::write(
        root.join("typebridge.yaml"),
        format!("{workspace}bindings: {{typescript: {{output: generated/typescript}}}}\n"),
    )
    .unwrap();
    let collision = run_cli(root, &["schema", "generate"]);
    assert!(!collision.status.success());
    let error = String::from_utf8_lossy(&collision.stderr);
    assert!(
        error.contains("projection_name_collision") && error.contains("name_"),
        "{error}"
    );
}

#[test]
fn invalid_schema_diagnostics_keep_code_file_line_and_reason() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(
        root.join("schema/model.yaml"),
        "format: typebridge.schema/v2\nentities:\n  person:\n    owns: [missing-score]\n",
    )
    .unwrap();
    fs::write(root.join("typebridge.yaml"), "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: diagnostics-check\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: diagnosticscheck\n").unwrap();
    for args in [
        vec!["schema", "check"],
        vec!["schema", "generate"],
        vec!["migration", "make", "--name", "initial"],
    ] {
        let output = run_cli(root, &args);
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("model.yaml:4:"), "{error}");
        assert!(error.contains("unknown_schema_fact_reference"), "{error}");
        assert!(
            error.contains("references a declaration that does not exist"),
            "{error}"
        );
        assert!(
            error.contains("["),
            "stable diagnostic code missing: {error}"
        );
        assert!(
            !error.contains("workspace schema source or semantics are invalid"),
            "{error}"
        );
    }
    assert!(!root.join("generated").exists());
    assert!(!root.join("migrations").exists());
}

#[test]
fn unexportable_regex_quote_refuses_before_generating_or_authoring() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    fs::write(
        root.join("schema/model.yaml"),
        r#"format: typebridge.schema/v2
attributes:
  code: {value: {type: string, regex: 'a\"b'}}
"#,
    )
    .unwrap();
    fs::write(root.join("typebridge.yaml"), "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: quote-check\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: quotecheck\n").unwrap();
    for args in [
        vec!["schema", "check"],
        vec!["schema", "generate"],
        vec!["migration", "make", "--name", "initial"],
    ] {
        let output = run_cli(root, &args);
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("unsupported_regex_escaped_quote"), "{error}");
        assert!(error.contains("model.yaml:3:"), "{error}");
        assert!(error.contains("post-commit observation"), "{error}");
        assert!(error.contains("redundant backslash"), "{error}");
    }
    assert!(!root.join("migrations").exists());
    assert!(!root.join("generated").exists());
}

#[test]
fn base_cli_workspace_previews_regenerate_without_manifest_or_plan_changes() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy-previews");
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for (relative, bytes) in snapshot(&fixture) {
        if relative == "README.md" {
            continue;
        }
        let target = root.join(relative);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, bytes).unwrap();
    }
    let original = snapshot(root);
    let plan = run_cli(root, &["migration", "plan"]);
    assert!(!plan.status.success());
    assert!(String::from_utf8_lossy(&plan.stderr).contains("migration regenerate-previews"));
    let checked = run_cli(root, &["migration", "regenerate-previews", "--check"]);
    assert!(!checked.status.success());
    let differences = String::from_utf8_lossy(&checked.stdout);
    assert!(differences.contains("0001_initial.typeql"), "{differences}");
    assert!(
        differences.contains("0002_copy-name.typeql"),
        "{differences}"
    );
    assert_eq!(snapshot(root), original, "--check is read-only");
    assert_success(
        &run_cli(root, &["migration", "regenerate-previews"]),
        "regenerate derived previews",
    );
    let regenerated = snapshot(root);
    for (relative, bytes) in &original {
        if !relative.ends_with(".typeql") {
            assert_eq!(
                regenerated.get(relative),
                Some(bytes),
                "canonical or source file changed: {relative}"
            );
        }
    }
    assert_success(
        &run_cli(root, &["migration", "plan"]),
        "plan regenerated base history",
    );
    assert_success(
        &run_cli(root, &["migration", "regenerate-previews", "--check"]),
        "idempotent preview check",
    );
    assert_eq!(snapshot(root), regenerated);
    fs::write(
        root.join("migrations/v2/0002_copy-name.tbmigration.json"),
        b"{}",
    )
    .unwrap();
    let invalid = snapshot(root);
    for args in [
        vec!["migration", "regenerate-previews"],
        vec!["migration", "regenerate-previews", "--check"],
    ] {
        let output = run_cli(root, &args);
        assert!(!output.status.success());
        assert_eq!(
            snapshot(root),
            invalid,
            "invalid manifests never derive previews"
        );
    }
}

#[test]
fn names_that_collide_after_target_conversion_or_escaping_refuse_at_schema_check() {
    for (target, left, right) in [
        ("rust", "where", "where_"),
        ("python", "value", "value_"),
        ("rust", "self", "self_"),
        ("python", "class", "class_"),
        ("python", "my-name", "my_name"),
        ("python", "Person", "person"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("schema")).unwrap();
        fs::write(
            root.join("schema/schema.yaml"),
            "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
        )
        .unwrap();
        fs::write(root.join("schema/model.yaml"), format!("format: typebridge.schema/v2\nattributes:\n  {left}: {{value: string}}\n  {right}: {{value: string}}\nentities:\n  item: {{owns: [{left}, {right}]}}\n")).unwrap();
        fs::write(root.join("typebridge.yaml"), format!("format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: collisions\ncompatibility:\n  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: collisions\nbindings:\n  {target}: {{output: generated}}\n")).unwrap();
        let output = run_cli(root, &["schema", "check"]);
        assert!(!output.status.success(), "{target}: {left}/{right}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("projection_name_collision"),
            "{left}/{right}: {error}"
        );
        assert!(!root.join("generated").exists());
    }
}

#[test]
fn generation_reports_the_shared_role_escape_in_either_declaration_order() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    fs::write(root.join("typebridge.yaml"), "format: typebridge.workspace/v1\nschema: { root: schema.yaml, ownership: exclusive, managed-scope: names }\ncompatibility: { semantic-profile: typedb-3.13.6/v1 }\nmigrations: { directory: migrations, app-label: names }\nbindings: { python: { output: generated/python }, typescript: { output: generated/typescript }, rust: { output: generated/rust } }\n").unwrap();
    fs::write(
        root.join("schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [shared.yaml]\n",
    )
    .unwrap();
    for members in ["owns: [x], relates: [x]", "relates: [x], owns: [x]"] {
        fs::write(root.join("shared.yaml"), format!("format: typebridge.schema/v2\nattributes: {{ x: {{ value: string }} }}\nrelations: {{ shared: {{ {members} }} }}\nplays: {{ shared: {{ shared: [x] }} }}\n")).unwrap();
        let output = run_cli(root, &["schema", "generate"]);
        assert_success(&output, "generate Python, TypeScript and Rust");
        let messages = String::from_utf8_lossy(&output.stderr);
        for language in ["Python", "TypeScript", "Rust"] {
            let notice = format!("{language} model Shared: schema member x projects to x_2");
            assert!(
                messages.contains(&notice),
                "missing {notice:?} in {messages}"
            );
        }
    }
}
