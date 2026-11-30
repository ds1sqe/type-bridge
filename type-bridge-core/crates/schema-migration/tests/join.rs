//! Join manifests (format v2) and the history rules with joins.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::{FormatVersion, to_canonical_json};
use type_bridge_contract::fingerprint::{
    CanonicalizationVersion, Fingerprint, FingerprintDomain, SemanticProfileId,
};
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration::{
    MigrationFormat, MigrationId, MigrationManifestDigest, MigrationStep, MigrationStepId,
    SchemaDeltaStep,
};
use type_bridge_contract::schema::{
    DeclaredSchema, DocumentId, SchemaFact, SourceSpan, SourcedSchemaFact, TypeFact,
    encode_declared_schema,
};
use type_bridge_schema::{
    ManagedDeltaContext, SafetyClass, diff_managed, inverse_delta, managed_schema_state,
};
use type_bridge_schema_migration::{
    MIGRATION_HISTORY_BUNDLE_FINGERPRINT_CANONICALIZATION,
    MIGRATION_HISTORY_BUNDLE_FINGERPRINT_DOMAIN, MIGRATION_HISTORY_BUNDLE_V1,
    MigrationApplyPlanError, MigrationApplyTarget, MigrationCatalog, MigrationDriftFinding,
    MigrationHistoryGraph, MigrationSafetyPolicy, SchemaLoweringBinding, SchemaMigrationDraft,
    VerifiedMigrationHistoryBundle, VerifiedSchemaMigrationManifest, build_verified_manifest,
    build_verified_migration_apply_plan, build_verified_migration_apply_preview,
    build_verified_migration_rollback_preview, decode_verified_manifest,
    decode_verified_migration_history_bundle, discover_verified_migration_chain,
    encode_verified_manifest, encode_verified_migration_history_bundle,
    migration_runtime_capability_vocabulary, verify_migration_state,
};

fn declared(labels: &[&str]) -> DeclaredSchema {
    let facts = labels.iter().enumerate().map(|(index, label)| {
        let ordinal = u64::try_from(index).unwrap();
        let line = u32::try_from(index + 1).unwrap();
        SourcedSchemaFact::new(
            SchemaFact::Type(
                TypeFact::new(TypeId::new(TypeKind::Entity, *label).unwrap()).unwrap(),
            ),
            SourceSpan::new(
                DocumentId::new("join-fixture").unwrap(),
                ordinal,
                ordinal + 1,
                line,
                1,
                line,
                2,
            )
            .unwrap(),
        )
    });
    DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), facts).unwrap()
}

fn context() -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        ManagedScopeId::new("join-schema").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        migration_runtime_capability_vocabulary().unwrap(),
    )
}

fn id(name: &str) -> MigrationId {
    MigrationId::new("example", name).unwrap()
}

fn ids(names: &[&str]) -> BTreeSet<MigrationId> {
    names.iter().map(|name| id(name)).collect()
}

fn list(names: &[&str]) -> Vec<MigrationId> {
    names.iter().map(|name| id(name)).collect()
}

fn manifest(
    name: &str,
    parents: &[&str],
    source: &[&str],
    target: &[&str],
) -> VerifiedSchemaMigrationManifest {
    let (source, target, context) = (declared(source), declared(target), context());
    let delta = diff_managed(&source, &target, &context).unwrap();
    let reverse = inverse_delta(&delta).unwrap();
    let step = SchemaDeltaStep::new(
        MigrationStepId::new(format!("step-{name}")).unwrap(),
        delta,
        Some(reverse),
    )
    .unwrap();
    let draft = SchemaMigrationDraft::new(id(name), list(parents), vec![step]).unwrap();
    build_verified_manifest(draft, (&source, &context)).unwrap()
}

/// A join built from its first parent's target schema.
fn join(
    name: &str,
    parents: &[&VerifiedSchemaMigrationManifest],
) -> VerifiedSchemaMigrationManifest {
    let draft = SchemaMigrationDraft::join(
        id(name),
        parents.iter().map(|parent| parent.id().clone()).collect(),
    )
    .unwrap();
    let first = parents.iter().min_by_key(|parent| parent.id()).unwrap();
    build_verified_manifest(draft, (first.target_schema(), &context())).unwrap()
}

const W: &[&str] = &["company", "person", "team"];

/// base -> a (company) and base -> b (team), each with an arm to W, and
/// the join `0003_sync` of the two arms.
fn merged() -> Vec<VerifiedSchemaMigrationManifest> {
    let arm1 = manifest("0003_sync-arm-1", &["0002_a"], &["company", "person"], W);
    let arm2 = manifest("0003_sync-arm-2", &["0002_b"], &["person", "team"], W);
    let sync = join("0003_sync", &[&arm1, &arm2]);
    vec![
        manifest("0001_base", &[], &[], &["person"]),
        manifest(
            "0002_a",
            &["0001_base"],
            &["person"],
            &["company", "person"],
        ),
        manifest("0002_b", &["0001_base"], &["person"], &["person", "team"]),
        arm1,
        arm2,
        sync,
    ]
}

fn graph(manifests: Vec<VerifiedSchemaMigrationManifest>) -> MigrationHistoryGraph {
    MigrationHistoryGraph::from_verified(manifests).unwrap()
}

fn code<T: std::fmt::Debug>(
    result: Result<T, type_bridge_contract::diagnostic::Diagnostic>,
) -> String {
    result.unwrap_err().code().as_str().to_owned()
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("typebridge-join-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_join_is_a_step_free_v2_manifest_that_reencodes_byte_identically() {
    let manifests = merged();
    let (arm1, arm2, sync) = (&manifests[3], &manifests[4], &manifests[5]);
    assert!(sync.is_join());
    assert!(!arm1.is_join());
    assert_eq!(sync.format(), &MigrationFormat::V2);
    assert_eq!(
        sync.parents(),
        list(&["0003_sync-arm-1", "0003_sync-arm-2"])
    );
    assert!(sync.steps().is_empty());
    assert_eq!(sync.safety(), SafetyClass::FormalOnly);
    assert!(sync.reversible());
    assert_eq!(sync.source_state(), sync.target_state());
    assert_eq!(sync.target_state(), arm2.target_state());

    let bytes = encode_verified_manifest(sync).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["format"], "typebridge.migration/v2");
    assert_eq!(wire["steps"], json!([]));
    assert_eq!(wire["resources"], json!([]));
    assert_eq!(
        wire["safety"],
        json!({"classification": "formal_only", "reversible": true})
    );
    assert_eq!(
        wire["fingerprints"]["source"],
        wire["fingerprints"]["target"]
    );
    for absent in ["legacy_parents", "legacy_applied_set", "profile_bridge"] {
        assert!(wire.get(absent).is_none(), "{absent}");
    }
    // Any parent's target replays the join to the same bytes.
    for parent in [arm1, arm2] {
        let decoded =
            decode_verified_manifest(&bytes, (parent.target_schema(), &context())).unwrap();
        assert_eq!(encode_verified_manifest(&decoded).unwrap(), bytes);
        assert!(decoded.is_join());
    }
    // v1 bytes are unchanged by the format addition.
    let v1: Value = serde_json::from_slice(&encode_verified_manifest(arm1).unwrap()).unwrap();
    assert_eq!(v1["format"], "typebridge.migration/v1");
}

#[test]
fn the_join_shape_is_closed() {
    let manifests = merged();
    let (base, a, arm1, sync) = (&manifests[0], &manifests[1], &manifests[3], &manifests[5]);
    assert_eq!(
        code(SchemaMigrationDraft::join(
            id("0004_join"),
            list(&["0002_a"])
        )),
        "migration_manifest_join_shape"
    );
    assert_eq!(
        code(SchemaMigrationDraft::join(
            id("0004_join"),
            list(&["0002_a", "0002_a"])
        )),
        "migration_manifest_duplicate_parent"
    );
    assert_eq!(
        code(SchemaMigrationDraft::join(
            id("0004_join"),
            list(&["0004_join", "0002_a"])
        )),
        "migration_manifest_self_parent"
    );
    // A step-free v1 manifest with two parents is still not a join.
    let draft = SchemaMigrationDraft::new(
        id("0004_merge"),
        list(&["0002_a", "0002_b"]),
        Vec::<MigrationStep>::new(),
    )
    .unwrap();
    assert_eq!(
        code(build_verified_manifest(
            draft,
            (a.target_schema(), &context())
        )),
        "migration_manifest_empty_program"
    );

    let rewrite = |manifest: &VerifiedSchemaMigrationManifest, edit: &dyn Fn(&mut Value)| {
        let mut wire: Value =
            serde_json::from_slice(&encode_verified_manifest(manifest).unwrap()).unwrap();
        edit(&mut wire);
        to_canonical_json(&wire).unwrap()
    };
    // An ordinary migration relabelled v2 carries steps and one parent.
    let relabelled = rewrite(a, &|wire| wire["format"] = json!("typebridge.migration/v2"));
    assert_eq!(
        code(decode_verified_manifest(
            &relabelled,
            (base.target_schema(), &context())
        )),
        "migration_manifest_join_shape"
    );
    // Every derived claim is re-checked by re-encoding.
    let unsafe_claim = rewrite(sync, &|wire| {
        wire["safety"]["classification"] = json!("additive");
    });
    assert_eq!(
        code(decode_verified_manifest(
            &unsafe_claim,
            (arm1.target_schema(), &context())
        )),
        "migration_manifest_verification_mismatch"
    );
    let resolution_arm = rewrite(arm1, &|wire| {
        wire["format"] = json!("typebridge.migration/v3");
        wire["arm_provenance"] =
            json!({"segments": [], "step_sources": [{"derived": "resolution"}]});
    });
    assert_eq!(
        decode_verified_manifest(&resolution_arm, (a.target_schema(), &context()))
            .unwrap()
            .format(),
        &MigrationFormat::V3
    );
    let future = rewrite(sync, &|wire| {
        wire["format"] = json!("typebridge.migration/v4")
    });
    assert_eq!(
        code(decode_verified_manifest(
            &future,
            (arm1.target_schema(), &context())
        )),
        "unsupported_migration_format"
    );
}

#[test]
fn discovery_reads_joins_and_refuses_parents_at_different_states() {
    let directory = TempDirectory::new("discovery");
    for manifest in merged() {
        fs::write(
            directory.0.join(format!(
                "{}.tbmigration.json",
                manifest.id().name().as_str()
            )),
            encode_verified_manifest(&manifest).unwrap(),
        )
        .unwrap();
    }
    let discovered =
        discover_verified_migration_chain(&directory.0, &declared(&[]), &context()).unwrap();
    assert_eq!(discovered.heads(), list(&["0003_sync"]));
    assert!(discovered.manifest(&id("0003_sync")).unwrap().is_join());
    assert_eq!(
        discovered.topological_order(),
        graph(merged()).topological_order()
    );

    // arm-2 now stops short of W, so the join's parents diverge.
    let short = manifest(
        "0003_sync-arm-2",
        &["0002_b"],
        &["person", "team"],
        &["person", "team", "x"],
    );
    fs::write(
        directory.0.join("0003_sync-arm-2.tbmigration.json"),
        encode_verified_manifest(&short).unwrap(),
    )
    .unwrap();
    assert_eq!(
        code(discover_verified_migration_chain(
            &directory.0,
            &declared(&[]),
            &context()
        )),
        "migration_discovery_divergent_merge_sources"
    );
}

#[test]
fn every_edge_must_continue_its_parents_target() {
    let base = manifest("0001_base", &[], &[], &["person"]);
    let detached = manifest(
        "0002_detached",
        &["0001_base"],
        &["company"],
        &["company", "team"],
    );
    let error = MigrationHistoryGraph::from_verified([base.clone(), detached]).unwrap_err();
    assert_eq!(
        error.code().as_str(),
        "migration_history_parent_state_mismatch"
    );

    // A join whose second parent stops elsewhere.
    let mut manifests = merged();
    manifests[4] = manifest(
        "0003_sync-arm-2",
        &["0002_b"],
        &["person", "team"],
        &["person", "team", "x"],
    );
    assert_eq!(
        code(MigrationHistoryGraph::from_verified(manifests)),
        "migration_history_parent_state_mismatch"
    );
}

#[test]
fn an_applied_join_needs_one_applied_parent_and_covers_the_other_branch() {
    let history = graph(merged());
    let via_a = ids(&["0001_base", "0002_a", "0003_sync-arm-1", "0003_sync"]);
    let via_b = ids(&["0001_base", "0002_b", "0003_sync-arm-2", "0003_sync"]);
    history.validate_applied(&via_a).unwrap();
    history.validate_applied(&via_b).unwrap();
    assert_eq!(
        history.applied_frontier(&via_a).unwrap(),
        list(&["0003_sync"])
    );
    assert_eq!(
        code(history.validate_applied(&ids(&["0001_base", "0002_a", "0003_sync"]))),
        "migration_history_join_without_applied_parent"
    );
    // An arm still needs its own parent.
    assert_eq!(
        code(history.validate_applied(&ids(&["0001_base", "0003_sync-arm-1"]))),
        "migration_history_applied_not_downward_closed"
    );
    let all = merged()
        .iter()
        .map(|manifest| manifest.id().clone())
        .collect::<BTreeSet<_>>();
    assert_eq!(history.covered(&via_a).unwrap(), all);
    // Without an applied join the covered set is the applied set.
    let at_a = ids(&["0001_base", "0002_a"]);
    assert_eq!(history.covered(&at_a).unwrap(), at_a);
}

#[test]
fn apply_takes_the_arm_above_the_frontier() {
    let history = graph(merged());
    let to_join = ids(&["0003_sync"]);
    let cases: [(&[&str], &[&str]); 5] = [
        (&["0001_base", "0002_a"], &["0003_sync-arm-1", "0003_sync"]),
        (&["0001_base", "0002_b"], &["0003_sync-arm-2", "0003_sync"]),
        // A fresh database, or one at the fork point, takes the smallest arm.
        (
            &[],
            &["0001_base", "0002_a", "0003_sync-arm-1", "0003_sync"],
        ),
        (&["0001_base"], &["0002_a", "0003_sync-arm-1", "0003_sync"]),
        // A database that rolled the join back keeps its arm.
        (&["0001_base", "0002_b", "0003_sync-arm-2"], &["0003_sync"]),
    ];
    for (applied, planned) in cases {
        assert_eq!(
            history.plan_apply(&ids(applied), &to_join).unwrap(),
            list(planned)
        );
        assert_eq!(
            history.plan_apply_to_default_head(&ids(applied)).unwrap(),
            list(planned)
        );
    }
    let done = ids(&["0001_base", "0002_b", "0003_sync-arm-2", "0003_sync"]);
    assert!(
        history
            .plan_apply_to_default_head(&done)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_second_merge_on_a_joined_history_follows_each_database_path() {
    const W2: &[&str] = &["company", "person", "team", "x", "y"];
    let mut manifests = merged();
    let sync = manifests[5].clone();
    let c = manifest(
        "0004_c",
        &["0003_sync"],
        W,
        &["company", "person", "team", "x"],
    );
    let d = manifest(
        "0004_d",
        &["0003_sync"],
        W,
        &["company", "person", "team", "y"],
    );
    let arm1 = manifest(
        "0005_sync-arm-1",
        &["0004_c"],
        &["company", "person", "team", "x"],
        W2,
    );
    let arm2 = manifest(
        "0005_sync-arm-2",
        &["0004_d"],
        &["company", "person", "team", "y"],
        W2,
    );
    let second = join("0005_sync", &[&arm1, &arm2]);
    assert!(sync.is_join() && second.is_join());
    manifests.extend([c, d, arm1, arm2, second]);
    let history = graph(manifests);
    assert_eq!(history.heads(), list(&["0005_sync"]));
    let target = ids(&["0005_sync"]);
    let cases: [(&[&str], &[&str]); 3] = [
        // Each database keeps the arm it took through the first join.
        (
            &[
                "0001_base",
                "0002_b",
                "0003_sync-arm-2",
                "0003_sync",
                "0004_c",
            ],
            &["0005_sync-arm-1", "0005_sync"],
        ),
        (
            &[
                "0001_base",
                "0002_a",
                "0003_sync-arm-1",
                "0003_sync",
                "0004_d",
            ],
            &["0005_sync-arm-2", "0005_sync"],
        ),
        (
            &[],
            &[
                "0001_base",
                "0002_a",
                "0003_sync-arm-1",
                "0003_sync",
                "0004_c",
                "0005_sync-arm-1",
                "0005_sync",
            ],
        ),
    ];
    for (applied, planned) in cases {
        let applied = ids(applied);
        let plan = history.plan_apply(&applied, &target).unwrap();
        assert_eq!(plan, list(planned));
        let done = applied.into_iter().chain(plan).collect();
        history.validate_applied(&done).unwrap();
        assert_eq!(
            history.applied_frontier(&done).unwrap(),
            list(&["0005_sync"])
        );
    }
}

#[test]
fn a_join_may_name_a_join_as_a_parent() {
    let mut manifests = merged();
    let first = manifests[5].clone();
    let e = manifest("0002_e", &["0001_base"], &["person"], &["person", "zone"]);
    let arm = manifest("0004_all-arm-2", &["0002_e"], &["person", "zone"], W);
    let second = join("0004_all", &[&first, &arm]);
    assert_eq!(second.parents(), list(&["0003_sync", "0004_all-arm-2"]));
    manifests.extend([e, arm, second]);
    let history = graph(manifests);
    assert_eq!(history.heads(), list(&["0004_all"]));
    let target = ids(&["0004_all"]);
    let cases: [(&[&str], &[&str]); 3] = [
        // A database at the first join applies the second directly.
        (
            &["0001_base", "0002_b", "0003_sync-arm-2", "0003_sync"],
            &["0004_all"],
        ),
        (&["0001_base", "0002_e"], &["0004_all-arm-2", "0004_all"]),
        // A fresh database goes through the first join's smallest arm.
        (
            &[],
            &[
                "0001_base",
                "0002_a",
                "0003_sync-arm-1",
                "0003_sync",
                "0004_all",
            ],
        ),
    ];
    for (applied, planned) in cases {
        let applied = ids(applied);
        let plan = history.plan_apply(&applied, &target).unwrap();
        assert_eq!(plan, list(planned));
        let done = applied.into_iter().chain(plan).collect();
        history.validate_applied(&done).unwrap();
    }
    // Rolling back the second join from the first leaves the first applied.
    let at_first = ids(&[
        "0001_base",
        "0002_a",
        "0003_sync-arm-1",
        "0003_sync",
        "0004_all",
    ]);
    assert_eq!(
        history
            .plan_rollback(&at_first, &ids(&["0004_all"]))
            .unwrap(),
        list(&["0004_all"])
    );
}

#[test]
fn a_superseded_branch_and_an_unreachable_join_are_refused() {
    let via_a = ids(&["0001_base", "0002_a", "0003_sync-arm-1", "0003_sync"]);
    let history = graph(merged());
    for target in ["0002_b", "0003_sync-arm-2"] {
        assert_eq!(
            code(history.plan_apply(&via_a, &ids(&[target]))),
            "migration_apply_target_superseded"
        );
    }
    // A database that moved past head a on a branch no arm continues.
    let mut manifests = merged();
    manifests.push(manifest(
        "0003_c",
        &["0002_a"],
        &["company", "person"],
        &["company", "person", "x"],
    ));
    let history = graph(manifests);
    assert_eq!(
        code(history.plan_apply(
            &ids(&["0001_base", "0002_a", "0003_c"]),
            &ids(&["0003_sync"])
        )),
        "migration_apply_join_unreachable"
    );
}

#[test]
fn a_converged_join_applies_directly_when_both_heads_are_applied() {
    // Two heads at one state: no arms, the join names the heads.
    let left = manifest(
        "0002_left",
        &["0001_base"],
        &["person"],
        &["company", "person"],
    );
    let right = manifest(
        "0002_right",
        &["0001_base"],
        &["person"],
        &["company", "person"],
    );
    let sync = join("0003_sync", &[&left, &right]);
    let history = graph(vec![
        manifest("0001_base", &[], &[], &["person"]),
        left,
        right,
        sync,
    ]);
    let to_join = ids(&["0003_sync"]);
    for applied in [
        ids(&["0001_base", "0002_left", "0002_right"]),
        ids(&["0001_base", "0002_right"]),
    ] {
        assert_eq!(
            history.plan_apply(&applied, &to_join).unwrap(),
            list(&["0003_sync"])
        );
    }
}

#[test]
fn apply_plans_from_either_head_reach_the_join_and_reauthorize_identically() {
    let history = graph(merged());
    let context = context();
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let w = managed_schema_state(&declared(W), &context).unwrap();
    for (applied, arm) in [
        (ids(&["0001_base", "0002_a"]), "0003_sync-arm-1"),
        (ids(&["0001_base", "0002_b"]), "0003_sync-arm-2"),
    ] {
        let preview = build_verified_migration_apply_preview(
            &history,
            &applied,
            &MigrationApplyTarget::DefaultHead,
            &context,
            &lowering,
        )
        .unwrap();
        let planned = |plan: &type_bridge_schema_migration::VerifiedMigrationApplyPlan| {
            plan.migrations()
                .iter()
                .map(|entry| entry.manifest().id().clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(planned(&preview), list(&[arm, "0003_sync"]));
        assert_eq!(preview.target_frontier(), list(&["0003_sync"]));
        assert_eq!(preview.target_state(), Some(&w));
        assert!(preview.migrations()[1].transaction_groups().is_empty());
        // The SDK re-plans with the preview's target frontier.
        let authorized = build_verified_migration_apply_plan(
            &history,
            &applied,
            &MigrationApplyTarget::Explicit(preview.target_frontier().iter().cloned().collect()),
            &context,
            &lowering,
            &MigrationSafetyPolicy::default_policy(),
            &[],
        )
        .unwrap();
        assert_eq!(planned(&authorized), planned(&preview));
    }
}

#[test]
fn verify_follows_the_join_walk() {
    let history = graph(merged());
    let context = context();
    let w = managed_schema_state(&declared(W), &context).unwrap();
    let genesis = declared(&[]);
    let via_b = ids(&["0001_base", "0002_b", "0003_sync-arm-2", "0003_sync"]);
    let report = verify_migration_state(
        &history,
        &via_b,
        &genesis,
        Some(&declared(W)),
        Some(&w),
        &context,
    )
    .unwrap();
    assert!(report.is_clean(), "{:?}", report.findings());
    assert_eq!(report.applied_frontier(), list(&["0003_sync"]));

    let at_b = ids(&["0001_base", "0002_b"]);
    let report = verify_migration_state(
        &history,
        &at_b,
        &genesis,
        Some(&declared(W)),
        None,
        &context,
    )
    .unwrap();
    assert_eq!(
        report.findings(),
        [MigrationDriftFinding::PendingMigrations {
            pending: list(&["0003_sync-arm-2", "0003_sync"])
        }]
    );

    // A v1 merge of the join and a direct path to W: a database on that
    // path cannot reach the join, which is ledger drift, not an error.
    let mut manifests = merged();
    manifests.push(manifest("0002_c", &["0001_base"], &["person"], W));
    manifests.push(manifest(
        "0004_after",
        &["0002_c", "0003_sync"],
        W,
        &["company", "person", "team", "x"],
    ));
    let history = graph(manifests);
    let report = verify_migration_state(
        &history,
        &ids(&["0001_base", "0002_c"]),
        &genesis,
        None,
        None,
        &context,
    )
    .unwrap();
    let [MigrationDriftFinding::AppliedLedger { diagnostic }] = report.findings() else {
        panic!(
            "expected one applied-ledger finding: {:?}",
            report.findings()
        );
    };
    assert_eq!(
        diagnostic.code().as_str(),
        "migration_apply_join_unreachable"
    );
}

#[test]
fn rolling_back_a_join_and_its_arm_returns_to_the_head() {
    let history = graph(merged());
    let context = context();
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let via_a = ids(&["0001_base", "0002_a", "0003_sync-arm-1", "0003_sync"]);
    let removals = ids(&["0003_sync", "0003_sync-arm-1"]);
    assert_eq!(
        history.plan_rollback(&via_a, &removals).unwrap(),
        list(&["0003_sync", "0003_sync-arm-1"])
    );
    let plan =
        build_verified_migration_rollback_preview(&history, &via_a, &removals, &context, &lowering)
            .unwrap();
    assert_eq!(plan.remaining_applied(), list(&["0001_base", "0002_a"]));
    assert_eq!(
        plan.target_state(),
        history.manifest(&id("0002_a")).unwrap().target_state()
    );
    assert_eq!(
        code(history.plan_rollback(&via_a, &ids(&["0003_sync-arm-1"]))),
        "migration_history_remaining_applied_descendant"
    );
    let join_only = build_verified_migration_rollback_preview(
        &history,
        &via_a,
        &ids(&["0003_sync"]),
        &context,
        &lowering,
    )
    .unwrap();
    assert!(join_only.rollbacks()[0].steps().is_empty());
    assert_eq!(
        history
            .applied_frontier(&join_only.remaining_applied().iter().cloned().collect())
            .unwrap(),
        list(&["0003_sync-arm-1"])
    );
}

#[test]
fn the_rollback_preview_basis_is_the_removals_own_path() {
    // Two heads before any merge: the whole history has no single frontier.
    let two_heads = graph(merged().into_iter().take(3).collect());
    let context = context();
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let everything = ids(&["0001_base", "0002_a", "0002_b"]);
    // The basis of 3.0 (every committed manifest) has no coherent frontier.
    let Err(MigrationApplyPlanError::Contract(error)) = build_verified_migration_rollback_preview(
        &two_heads,
        &everything,
        &ids(&["0002_b"]),
        &context,
        &lowering,
    ) else {
        panic!("the whole two-head history is not one database's applied set");
    };
    assert_eq!(error.code().as_str(), "migration_apply_divergent_frontier");
    let basis = two_heads.rollback_preview_basis(&ids(&["0002_b"])).unwrap();
    assert_eq!(basis, ids(&["0001_base", "0002_b"]));
    build_verified_migration_rollback_preview(
        &two_heads,
        &basis,
        &ids(&["0002_b"]),
        &context,
        &lowering,
    )
    .unwrap();

    let history = graph(merged());
    let cases: [(&[&str], &[&str]); 4] = [
        (
            &["0003_sync", "0003_sync-arm-2"],
            &["0001_base", "0002_b", "0003_sync-arm-2", "0003_sync"],
        ),
        (
            &["0003_sync", "0003_sync-arm-1"],
            &["0001_base", "0002_a", "0003_sync-arm-1", "0003_sync"],
        ),
        // Without a removal under the join, the smallest arm.
        (
            &["0003_sync"],
            &["0001_base", "0002_a", "0003_sync-arm-1", "0003_sync"],
        ),
        // A removal deeper in a branch selects that branch's arm.
        (
            &["0002_b"],
            &["0001_base", "0002_b", "0003_sync-arm-2", "0003_sync"],
        ),
    ];
    for (removals, basis) in cases {
        assert_eq!(
            history.rollback_preview_basis(&ids(removals)).unwrap(),
            ids(basis)
        );
    }
    // With one head and no joins the basis is the whole history.
    let chain = graph(merged().into_iter().take(2).collect());
    assert_eq!(
        chain.rollback_preview_basis(&ids(&["0002_a"])).unwrap(),
        ids(&["0001_base", "0002_a"])
    );
    assert_eq!(
        code(history.rollback_preview_basis(&ids(&["9999_absent"]))),
        "migration_history_unknown_rollback_target"
    );
}

#[test]
fn history_bundles_carry_joins_and_the_graph_rules() {
    let context = context();
    let history = graph(merged());
    let bundle = VerifiedMigrationHistoryBundle::from_graph(&history).unwrap();
    let bytes = encode_verified_migration_history_bundle(&bundle).unwrap();
    let decoded = decode_verified_migration_history_bundle(&bytes, &context).unwrap();
    assert_eq!(
        encode_verified_migration_history_bundle(&decoded).unwrap(),
        bytes
    );
    let catalog = MigrationCatalog::open(&bytes, &context).unwrap();
    let at_b = ids(&["0001_base", "0002_b"]);
    let preview = catalog
        .preview_apply(&at_b, &MigrationApplyTarget::DefaultHead)
        .unwrap();
    let authorized = catalog
        .authorize_apply(
            &at_b,
            &MigrationApplyTarget::Explicit(preview.target_frontier().iter().cloned().collect()),
            &MigrationSafetyPolicy::default_policy(),
            &[],
        )
        .unwrap();
    for plan in [&preview, &authorized] {
        assert_eq!(
            plan.migrations()
                .iter()
                .map(|entry| entry.manifest().id().clone())
                .collect::<Vec<_>>(),
            list(&["0003_sync-arm-2", "0003_sync"])
        );
    }

    // A bundle entry replays from its own bundled source schema; the graph
    // refuses one that does not start where its parent ended.
    let base = manifest("0001_base", &[], &[], &["person"]);
    let detached = manifest(
        "0002_detached",
        &["0001_base"],
        &["company"],
        &["company", "team"],
    );
    let entry = |manifest: &VerifiedSchemaMigrationManifest| {
        let bytes = encode_verified_manifest(manifest).unwrap();
        json!({
            "manifest": serde_json::from_slice::<Value>(&bytes).unwrap(),
            "manifest_digest": MigrationManifestDigest::compute(&bytes).to_hex(),
            "source_schema": serde_json::from_slice::<Value>(
                &encode_declared_schema(manifest.source_schema()).unwrap()).unwrap(),
            "target_schema": serde_json::from_slice::<Value>(
                &encode_declared_schema(manifest.target_schema()).unwrap()).unwrap(),
        })
    };
    let content = json!({
        "entries": [entry(&base), entry(&detached)],
        "heads": [{"app_label": "example", "name": "0002_detached"}],
    });
    let fingerprint = Fingerprint::compute(
        FingerprintDomain::new(MIGRATION_HISTORY_BUNDLE_FINGERPRINT_DOMAIN).unwrap(),
        CanonicalizationVersion::new(MIGRATION_HISTORY_BUNDLE_FINGERPRINT_CANONICALIZATION)
            .unwrap(),
        None,
        &to_canonical_json(&content).unwrap(),
    );
    let tampered = to_canonical_json(&json!({
        "content": content,
        "fingerprint": fingerprint,
        "format": MIGRATION_HISTORY_BUNDLE_V1,
    }))
    .unwrap();
    assert_eq!(
        code(decode_verified_migration_history_bundle(
            &tampered, &context
        )),
        "migration_history_parent_state_mismatch"
    );
}

#[test]
fn mixed_format_history_discovers_bundles_applies_and_rolls_back_both_arms() {
    use type_bridge_schema_migration::{ArmProvenance, ArmSegment, ArmStepOrigin, ArmStepSource};

    // Keep B's 07.22 v1 arm byte-for-byte. Give A's arm the record of
    // copying B's schema delta. Both still terminate at the same v2 join.
    let mut manifests = merged();
    let old_arm = &manifests[3];
    let donor = &manifests[2];
    let donor_step = donor.steps()[0].id().clone();
    let draft = SchemaMigrationDraft::arm(
        old_arm.id().clone(),
        old_arm.parents()[0].clone(),
        old_arm.steps().to_vec(),
        ArmProvenance {
            segments: vec![ArmSegment {
                donor: donor.id().clone(),
                end: 1,
                state_after: old_arm.target_state().into(),
            }],
            step_sources: vec![ArmStepSource::Copied {
                donor_step: donor_step.clone(),
                origin: ArmStepOrigin {
                    migration_id: donor.id().clone(),
                    step_id: donor_step,
                },
            }],
        },
    )
    .unwrap();
    manifests[3] = build_verified_manifest(draft, (old_arm.source_schema(), &context())).unwrap();
    let directory = TempDirectory::new("mixed-formats");
    for manifest in &manifests {
        fs::write(
            directory
                .0
                .join(format!("{}.tbmigration.json", manifest.id().name())),
            encode_verified_manifest(manifest).unwrap(),
        )
        .unwrap();
    }
    let ctx = context();
    let history = discover_verified_migration_chain(&directory.0, &declared(&[]), &ctx).unwrap();
    let bundle = VerifiedMigrationHistoryBundle::from_graph(&history).unwrap();
    let bytes = encode_verified_migration_history_bundle(&bundle).unwrap();
    let decoded = decode_verified_migration_history_bundle(&bytes, &ctx).unwrap();
    assert_eq!(
        bytes,
        encode_verified_migration_history_bundle(&decoded).unwrap()
    );

    let history = decoded.history_graph().unwrap();
    for entry in decoded.entries() {
        let original = manifests
            .iter()
            .find(|m| m.id() == entry.manifest().id())
            .unwrap();
        assert_eq!(
            entry.manifest_digest(),
            type_bridge_schema_migration::verified_manifest_digest(original).unwrap()
        );
        assert_eq!(entry.manifest().arm_provenance(), original.arm_provenance());
        assert_eq!(
            entry.manifest().plan_fingerprint(),
            original.plan_fingerprint()
        );
    }

    let lowering = SchemaLoweringBinding::for_context(&ctx).unwrap();
    for (head, arm, format) in [
        ("0002_a", "0003_sync-arm-1", MigrationFormat::V3),
        ("0002_b", "0003_sync-arm-2", MigrationFormat::V1),
    ] {
        let before = ids(&["0001_base", head]);
        let applied = build_verified_migration_apply_plan(
            &history,
            &before,
            &MigrationApplyTarget::DefaultHead,
            &ctx,
            &lowering,
            &MigrationSafetyPolicy::default_policy(),
            &[],
        )
        .unwrap();
        let route: Vec<_> = applied
            .migrations()
            .iter()
            .map(|entry| entry.manifest().id().clone())
            .collect();
        assert_eq!(route, list(&[arm, "0003_sync"]));
        assert_eq!(applied.migrations()[0].manifest().format(), &format);
        let after = before
            .iter()
            .cloned()
            .chain(route.iter().cloned())
            .collect();
        let rollback = build_verified_migration_rollback_preview(
            &history,
            &after,
            &route.into_iter().collect(),
            &ctx,
            &lowering,
        )
        .unwrap();
        assert_eq!(
            rollback.target_state(),
            history.manifest(&id(head)).unwrap().target_state()
        );
        assert_eq!(rollback.remaining_applied(), list(&["0001_base", head]));
    }
}

#[test]
fn discovery_checks_all_three_intermediate_digests_even_at_repeated_offsets() {
    use type_bridge_schema_migration::{ArmDerivedStep, ArmProvenance, ArmSegment, ArmStepSource};

    let directory = TempDirectory::new("v3-boundaries");
    let parent = manifest("0001_base", &[], &[], &["person"]);
    let company = manifest(
        "0002_company",
        &["0001_base"],
        &["person"],
        &["company", "person"],
    );
    let team = manifest("0003_team", &["0002_company"], &["company", "person"], W);
    let provenance = ArmProvenance {
        segments: vec![
            ArmSegment {
                donor: id("0002_zero"),
                end: 0,
                state_after: parent.target_state().into(),
            },
            ArmSegment {
                donor: company.id().clone(),
                end: 1,
                state_after: company.target_state().into(),
            },
            ArmSegment {
                donor: id("0003_zero"),
                end: 1,
                state_after: company.target_state().into(),
            },
        ],
        // One resolution projected from a donor, then the arm's final resolution.
        step_sources: vec![
            ArmStepSource::Derived {
                derived: ArmDerivedStep::Resolution
            };
            2
        ],
    };
    let draft = SchemaMigrationDraft::arm(
        id("0004_sync-arm-1"),
        parent.id().clone(),
        vec![company.steps()[0].clone(), team.steps()[0].clone()],
        provenance,
    )
    .unwrap();
    let arm = build_verified_manifest(draft, (parent.target_schema(), &context())).unwrap();
    fs::write(
        directory.0.join("0001_base.tbmigration.json"),
        encode_verified_manifest(&parent).unwrap(),
    )
    .unwrap();
    let path = directory.0.join("0004_sync-arm-1.tbmigration.json");
    let bytes = encode_verified_manifest(&arm).unwrap();
    fs::write(&path, &bytes).unwrap();
    let discover = || discover_verified_migration_chain(&directory.0, &declared(&[]), &context());
    discover().unwrap();
    let original: Value = serde_json::from_slice(&bytes).unwrap();
    for offset in 0..3 {
        for key in ["declared_identity", "resolution_identity", "semantics"] {
            let mut forged = original.clone();
            forged["arm_provenance"]["segments"][offset]["state_after"][key] =
                original["fingerprints"]["target"][key]["digest"].clone();
            fs::write(&path, to_canonical_json(&forged).unwrap()).unwrap();
            assert_eq!(
                code(discover()),
                "migration_manifest_arm_boundary_state",
                "{offset} {key}"
            );
        }
    }
    let mut two_final_resolutions = original.clone();
    two_final_resolutions["arm_provenance"]["segments"] = json!([]);
    fs::write(&path, to_canonical_json(&two_final_resolutions).unwrap()).unwrap();
    assert_eq!(code(discover()), "migration_manifest_arm_step_source");

    let mut reversed = original;
    reversed["arm_provenance"]["segments"][2]["end"] = json!(0);
    fs::write(path, to_canonical_json(&reversed).unwrap()).unwrap();
    assert_eq!(code(discover()), "migration_manifest_arm_boundary");
}
