//! Re-derive the combined-base reference report with two independent local checkouts.
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn migration(root: &Path, args: &[&str], success: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_type-bridge"))
        .current_dir(root)
        .arg("migration")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        success,
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    if !success {
        assert!(String::from_utf8_lossy(&output.stderr).contains("migration_merge_dropped_change"));
    }
    String::from_utf8(output.stdout).unwrap()
}

fn entities(root: &Path, names: &[&str]) {
    let entities = names
        .iter()
        .map(|name| format!("{name}: {{}}"))
        .collect::<Vec<_>>()
        .join(", ");
    fs::write(
        root.join("schema/model.yaml"),
        format!("format: typebridge.schema/v2\nentities: {{{entities}}}\n"),
    )
    .unwrap();
}

fn branch(root: &Path, entity: &str, name: &str) {
    fs::create_dir_all(root.join("schema")).unwrap();
    fs::write(
        root.join("typebridge.yaml"),
        "format: typebridge.workspace/v1
schema:
  root: schema/schema.yaml
  ownership: exclusive
  managed-scope: example-schema
compatibility:
  semantic-profile: typedb-3.13.6/v1
migrations:
  directory: migrations/v2
  app-label: example
",
    )
    .unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    entities(root, &["person"]);
    migration(root, &["make", "--name", "person"], true);
    entities(root, &["person", entity]);
    migration(root, &["make", "--name", name], true);
}

fn copy_migrations(from: &Path, to: &Path, prefix: &str) {
    for entry in fs::read_dir(from.join("migrations/v2")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_str().unwrap().starts_with(prefix) {
            fs::copy(
                entry.path(),
                to.join("migrations/v2").join(entry.file_name()),
            )
            .unwrap();
        }
    }
}

fn reference_report() -> String {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let (left, right) = (left.path(), right.path());
    branch(left, "company", "company");
    branch(right, "team", "team");
    copy_migrations(left, right, "0002_company");
    copy_migrations(right, left, "0002_team");
    for (dir, name, addition) in [(left, "x", "office"), (right, "y", "league")] {
        entities(dir, &["person", "company", "team", addition]);
        migration(dir, &["merge", "--name", name], true);
    }
    copy_migrations(right, left, "0003_y");
    entities(left, &["person", "company", "office", "league"]);
    let merge = |output, success| {
        migration(
            left,
            &["merge", "--name", "sync", "--output", output],
            success,
        )
    };
    let text = merge("text", false);
    let blocked: Vec<_> = text
        .split("comparison: ")
        .skip(1)
        .filter(|group| group.contains("  dropped both: declaration team\n"))
        .map(|group| group.lines().next().unwrap())
        .collect();
    assert_eq!(blocked, ["example/0001_person", "example/0002_company"]);
    assert!(text.contains("blocking keys: declaration team"));
    assert!(!text.lines().any(|line| line.starts_with("from ")));
    let refusal: Value = serde_json::from_str(&merge("json", false)).unwrap();
    assert_eq!(refusal["format"], "typebridge.migration-merge-report/v2");
    assert_eq!(refusal["status"], "refused");
    assert!(refusal["join"].is_null());
    assert_eq!(refusal["arms"], json!([]));
    assert_eq!(refusal["blocking_keys"], json!(["declaration team"]));
    let mut blocking_bases = Vec::new();
    for comparison in refusal["comparisons"].as_array().unwrap() {
        for i in comparison["entries"].as_array().unwrap() {
            let entry = &refusal["entries"][i.as_u64().unwrap() as usize];
            if entry["key_text"] == "declaration team" && entry["outcome"]["kind"] == "dropped" {
                blocking_bases.push(&comparison["bases"]);
            }
        }
    }
    assert_eq!(
        json!(blocking_bases),
        json!([
            [{"kind":"migration","sources":["example/0001_person"]}],
            [{"kind":"migration","sources":["example/0002_company"]}]
        ])
    );
    assert!(!fs::read_dir(left.join("migrations/v2")).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_str()
            .unwrap()
            .starts_with("0004_")
    }));
    entities(left, &["person", "company", "team", "office", "league"]);
    copy_migrations(left, right, "0003_x");
    entities(right, &["person", "company", "team", "office", "league"]);
    let text = migration(right, &["merge", "--name", "sync"], true);
    for line in [
        "merged example/0003_x (ours) and example/0003_y (theirs); base combined example/0002_company and example/0002_team",
        "from example/0003_x apply example/0004_sync-arm-1 then example/0004_sync",
        "from example/0003_y apply example/0004_sync-arm-2 then example/0004_sync",
        "resolution example/0003_x: declaration office",
        "resolution example/0003_y: declaration league",
    ] {
        assert!(text.lines().any(|actual| actual == line), "{text}");
    }
    let report = merge("json", true);
    let success: Value = serde_json::from_str(&report).unwrap();
    assert_eq!(refusal["base"], success["base"]);
    assert_eq!(refusal["resolutions"], success["resolutions"]);
    report.strip_suffix('\n').unwrap().to_owned()
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/contracts/migration/merge-report-v2.json")
}

#[test]
fn combined_merge_reports_retain_the_blocking_comparisons_and_match_the_reference() {
    assert_eq!(reference_report(), fs::read_to_string(fixture()).unwrap());
}

#[test]
fn a_head_that_already_reaches_the_workspace_applies_only_the_join() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    branch(left.path(), "company", "company");
    branch(right.path(), "company", "employers");
    copy_migrations(right.path(), left.path(), "0002_employers");
    let text = migration(left.path(), &["merge", "--name", "sync"], true);
    for head in ["company", "employers"] {
        assert!(
            text.lines()
                .any(|line| line == format!("from example/0002_{head} apply example/0003_sync")),
            "{text}"
        );
    }
}

#[test]
#[ignore = "rewrites the combined merge report fixture; run explicitly and review the diff"]
fn regenerate_the_combined_merge_report() {
    fs::write(fixture(), reference_report()).unwrap();
}
