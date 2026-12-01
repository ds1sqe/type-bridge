//! Count independently observable effects along both entries of each old join.
use super::*;
use duplicate_effect_history::{copy_name, seed};
use type_bridge_contract::id::AttributeId;
use type_bridge_contract::reserved::{DATA_STEP_ENTITY, DATA_STEP_KEY};
use type_bridge_orm::session::backend::QueryResult;
use type_bridge_schema_migration::{
    BackfillExecutionDirection, ExecutionScope, MigrationBackfillObservation,
    verified_manifest_digest,
};
use type_bridge_schema_migration_typedb::{
    TypeDbExecutionBinding, TypeDbMigrationStore, VerifiedMigrationCatalog,
};

type Manifest = VerifiedSchemaMigrationManifest;

fn model_with_destination(entities: &str, destination: &str) -> DeclaredSchema {
    let definitions = format!(
        "define
        attribute uid, value string;
        attribute old-name, value string;
        attribute {destination}, value string;
        entity person, owns uid @key, owns old-name, owns {destination};
        attribute tag, value string;
        entity trace, owns tag;
        {entities}"
    );
    typeql_to_declared(DocumentId::new("cross.typeql").unwrap(), &definitions).unwrap()
}

fn model(entities: &str) -> DeclaredSchema {
    model_with_destination(entities, "new-name")
}

fn authored(name: &str, parent: Option<&Manifest>, to: &DeclaredSchema, tag: &str) -> Manifest {
    let empty = declared_facts(vec![]);
    let from = parent.map_or(&empty, Manifest::target_schema);
    let parents: Vec<_> = parent.iter().map(|m| m.id().clone()).collect();
    let mut steps = if from.declared_identity_fingerprint() == to.declared_identity_fingerprint() {
        vec![]
    } else {
        manifest_with_derived_assertions(name, parents.clone(), from, to, &context())
            .steps()
            .to_vec()
    };
    steps.push(seed(tag, "seed"));
    if tag == "team" {
        steps.push(copy_name(to, "new-name", &context()));
    }
    build_verified_manifest(
        SchemaMigrationDraft::new(migration_id(name), parents, steps).unwrap(),
        (from, &context()),
    )
    .unwrap()
}

fn merge(
    history: &[Manifest],
    heads: [&Manifest; 2],
    name: &str,
    desired: &DeclaredSchema,
) -> Vec<Manifest> {
    let graph = MigrationHistoryGraph::from_verified(history.iter().cloned()).unwrap();
    let result = generate_merge_migration(
        &graph,
        &MigrationMergeRequest {
            app_label: "live-runner",
            base_name: name,
            heads: &heads.map(|m| m.id().clone()),
            genesis_source: &declared_facts(vec![]),
            desired,
            accepted_drops: &BTreeSet::new(),
            context: &context(),
        },
    )
    .unwrap();
    result
        .arms()
        .iter()
        .chain([result.join()])
        .map(|file| file.manifest().clone())
        .collect()
}

async fn documents(db: &Database, query: &str) -> Vec<serde_json::Value> {
    let QueryResult::Documents(rows) = db.execute_raw(query, TxType::Read).await.unwrap() else {
        panic!("expected fetch documents")
    };
    rows
}

async fn apply(
    runner: &TypeDbMigrationRunner,
    dir: &Path,
    target: &Manifest,
    approvals: &[MigrationApplyApproval],
) -> Vec<MigrationBackfillObservation> {
    let outcome = runner
        .apply(
            dir,
            &MigrationApplyTarget::Explicit(BTreeSet::from([target.id().clone()])),
            &LeaseHolderId::new("cross").unwrap(),
            approvals,
        )
        .await
        .unwrap();
    let MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { backfills }) =
        outcome
    else {
        panic!("apply {outcome:?}")
    };
    backfills
}

// Identify inserts by their distinguishable authored programs, then check each
// physical marker against its ledger entry and each backfill observation.
async fn check_state(
    managed: &Database,
    store: &TypeDbMigrationStore<'_>,
    graph: &MigrationHistoryGraph,
    path: &[&Manifest],
    tags: &[&str],
    fills: &[MigrationBackfillObservation],
) {
    let rows = store
        .load_applied_read_only(&ExecutionScope::new(context().scope_id().clone()))
        .await
        .unwrap();
    let ids: Vec<_> = rows.iter().map(|row| row.record().migration_id()).collect();
    assert_eq!(ids, path.iter().map(|m| m.id()).collect::<Vec<_>>());
    let mut expected_keys = Vec::new();
    let mut ledger_tags = Vec::new();
    let mut expected_fills = Vec::new();
    for row in rows {
        let m = graph.manifest(row.record().migration_id()).unwrap();
        assert_eq!(
            row.record().manifest_digest(),
            verified_manifest_digest(m).unwrap()
        );
        for (index, step) in m.steps().iter().enumerate() {
            if let Some(data) = step.as_data() {
                let tag = ["base", "company", "team", "x", "y"]
                    .into_iter()
                    .find(|tag| seed(tag, "seed").as_data().unwrap().forward() == data.forward())
                    .unwrap();
                assert_eq!(
                    seed(tag, "seed").as_data().unwrap().reverse(),
                    data.reverse()
                );
                ledger_tags.push(tag);
                expected_keys.push(vec![
                    "runner-live-scope".to_owned(),
                    "live-runner".into(),
                    m.id().name().as_str().into(),
                    step.id().as_str().into(),
                ]);
            }
            if let Some((_, plan)) = step.as_backfill() {
                assert_eq!(plan.destination(), &AttributeId::new("new-name").unwrap());
                expected_fills.push((m.id().clone(), index));
            }
        }
    }
    ledger_tags.sort();
    assert_eq!(ledger_tags, tags);
    expected_keys.sort();
    let marker_rows = documents(
        managed,
        &format!(
            "match $m isa {DATA_STEP_ENTITY}, has {DATA_STEP_KEY} $k; fetch {{ \"key\": $k }};"
        ),
    )
    .await;
    let mut keys: Vec<Vec<String>> = marker_rows
        .iter()
        .map(|d| serde_json::from_str(d["key"].as_str().unwrap()).unwrap())
        .collect();
    keys.sort();
    assert_eq!(keys, expected_keys);
    let data = documents(
        managed,
        "match $t isa trace, has tag $v; fetch { \"tag\": $v };",
    )
    .await;
    let mut actual: Vec<_> = data.iter().map(|r| r["tag"].as_str().unwrap()).collect();
    actual.sort();
    assert_eq!(actual, tags[1..]);
    assert_eq!(
        documents(managed, "match $p isa person; fetch { \"p\": { $p.* } };")
            .await
            .len(),
        1
    );
    assert_eq!(
        documents(
            managed,
            "match $p isa person, has new-name \"Ada\"; fetch { \"p\": { $p.* } };"
        )
        .await
        .len(),
        usize::from(tags.contains(&"team"))
    );
    let observed: Vec<_> = fills
        .iter()
        .map(|f| {
            assert_eq!(
                f.evidence().direction(),
                BackfillExecutionDirection::Forward
            );
            assert_eq!(f.evidence().counts().changed(), 1);
            (f.migration_id().clone(), f.manifest_step_index())
        })
        .collect();
    assert_eq!(expected_fills.len(), usize::from(tags.contains(&"team")));
    assert_eq!(observed, expected_fills);
    eprintln!(
        "{}: ledger inserts {ledger_tags:?}, markers {}, trace rows {actual:?}, backfills {observed:?}",
        managed.database_name(),
        keys.len()
    );
}

pub(super) async fn run() {
    let g = authored("0001_base", None, &model(""), "base");
    let a = authored(
        "0002_company",
        Some(&g),
        &model("entity company;"),
        "company",
    );
    let b = authored("0002_team", Some(&g), &model("entity team;"), "team");
    let mut history = vec![g.clone(), a.clone(), b.clone()];
    let x_model = model("entity company; entity team; entity office;");
    let y_model = model("entity company; entity team; entity league;");
    let x = merge(&history, [&a, &b], "x", &x_model);
    let y = merge(&history, [&a, &b], "y", &y_model);
    let p = authored("0004_p", x.last(), &x_model, "x");
    let q = authored("0004_q", y.last(), &y_model, "y");
    history.extend(x.iter().chain(&y).chain([&p, &q]).cloned());
    let w = model("entity company; entity team; entity office; entity league;");
    let z = merge(&history, [&p, &q], "z", &w);
    history.extend(z.iter().cloned());
    let dir = TempDirectory::new();
    for m in &history {
        write_manifest(dir.path(), m);
    }
    let graph = MigrationHistoryGraph::from_verified(history.clone()).unwrap();
    let approvals = history
        .iter()
        .map(|m| MigrationApplyApproval::for_manifest(m).unwrap())
        .collect::<Vec<_>>();
    // Swap the earlier entry choices too. A fresh planner takes the lower parent at each join.
    for (route, branch, old, head, taken, follow_tag) in [
        ("A/company", &a, &x, &p, &z[0], "x"),
        ("B/team", &b, &y, &q, &z[1], "y"),
        ("A/team", &b, &x, &p, &z[0], "x"),
        ("B/company", &a, &y, &q, &z[1], "y"),
        ("fresh", &a, &x, &p, &z[0], "x"),
    ] {
        let (managed, journal) = databases().await;
        let runner = TypeDbMigrationRunner::new(
            managed.clone(),
            journal.clone(),
            declared_facts(vec![]),
            context(),
            SchemaLoweringBinding::for_context(&context()).unwrap(),
            MigrationSafetyPolicy::default_policy(),
        );
        let binding =
            TypeDbExecutionBinding::new(managed.clone(), journal.clone(), context()).unwrap();
        let store = TypeDbMigrationStore::new(
            &binding,
            VerifiedMigrationCatalog::new(history.iter()).unwrap(),
        )
        .unwrap();
        let old_arm = old
            .iter()
            .find(|m| m.parents() == [branch.id().clone()])
            .unwrap();
        let old_join = old.last().unwrap();
        let frontier = z.last().unwrap();
        let prefix = vec![&g, branch, old_arm, old_join, head];
        let mut tags = vec!["base", "company", "team", follow_tag];
        tags.sort();
        let mut fills = vec![];
        if route != "fresh" {
            fills.extend(apply(&runner, dir.path(), branch, &approvals).await);
            check_state(
                &managed,
                &store,
                &graph,
                &[&g, branch],
                &[
                    "base",
                    if branch.id() == a.id() {
                        "company"
                    } else {
                        "team"
                    },
                ],
                &fills,
            )
            .await;
            fills.extend(apply(&runner, dir.path(), head, &approvals).await);
            check_state(&managed, &store, &graph, &prefix, &tags, &fills).await;
        }
        fills.extend(apply(&runner, dir.path(), frontier, &approvals).await);
        let mut complete = prefix.clone();
        complete.extend([taken, frontier]);
        eprintln!("{route} joined");
        check_state(
            &managed,
            &store,
            &graph,
            &complete,
            &["base", "company", "team", "x", "y"],
            &fills,
        )
        .await;
        let report = runner.verify(dir.path(), Some(&w)).await.unwrap();
        assert!(report.is_clean(), "{:?}", report.findings());
        assert_eq!(report.applied_frontier(), [frontier.id().clone()]);
        let holder = LeaseHolderId::new("cross").unwrap();
        assert!(matches!(
            runner
                .apply(dir.path(), &MigrationApplyTarget::DefaultHead, &holder, &[])
                .await
                .unwrap(),
            MigrationDirectoryApplyOutcome::UpToDate
        ));
        let remove = BTreeSet::from([frontier.id().clone(), taken.id().clone()]);
        let rollback = runner
            .rollback(
                dir.path(),
                &remove,
                &holder,
                &[MigrationApplyApproval::for_rollback(taken, SafetyClass::Opaque).unwrap()],
            )
            .await
            .unwrap();
        assert!(matches!(
            rollback,
            MigrationDirectoryRollbackOutcome::Executed(
                MigrationRollbackOutcome::RolledBack { .. }
            )
        ));
        let report = runner.verify(dir.path(), Some(&w)).await.unwrap();
        assert_eq!(report.applied_frontier(), [head.id().clone()]);
        assert_eq!(
            report.observed_semantics(),
            Some(head.target_state().managed_semantic_schema())
        );
        assert_eq!(
            report.findings(),
            [MigrationDriftFinding::PendingMigrations {
                pending: vec![taken.id().clone(), frontier.id().clone()]
            }]
        );
        eprintln!("{route} rolled back");
        check_state(&managed, &store, &graph, &prefix, &tags, &fills).await;
        journal.delete_database().await.unwrap();
        managed.delete_database().await.unwrap();
    }
}

// Both joins have two direct entries at the same schema. Only east's follow-up
// inserts a bonus and copies Ada. The final merge puts that work above west.
fn bonus_history() -> [Manifest; 8] {
    let base = model_with_destination("", "copy-0");
    let schema = model_with_destination("entity larch;", "copy-0");
    let root = authored("0001_root", None, &base, "base");
    let [birch, spruce] = ["0002_birch", "0002_spruce"].map(|name| {
        manifest_with_derived_assertions(name, vec![root.id().clone()], &base, &schema, &context())
    });
    let mut history = vec![root.clone(), birch.clone(), spruce.clone()];
    let [east, west] = ["east", "west"].map(|name| {
        let [join]: [Manifest; 1] = merge(&history, [&birch, &spruce], name, &schema)
            .try_into()
            .unwrap();
        join
    });
    let bonus = build_verified_manifest(
        SchemaMigrationDraft::new(
            migration_id("0004_bonus"),
            vec![east.id().clone()],
            vec![
                seed("bonus", "seed"),
                copy_name(&schema, "copy-0", &context()),
            ],
        )
        .unwrap(),
        (&schema, &context()),
    )
    .unwrap();
    history.extend([east.clone(), west.clone(), bonus.clone()]);
    let [arm, join]: [Manifest; 2] = merge(&history, [&west, &bonus], "cross", &schema)
        .try_into()
        .unwrap();
    [root, birch, spruce, east, west, bonus, arm, join]
}

#[test]
fn rolling_back_an_explicit_arm_makes_the_private_branch_join_reachable_again() {
    let inner = bonus_history();
    let [_, _, _, _, west, _, arm, cross] = &inner;
    let private = authored("0005_private", Some(west), west.target_schema(), "private");
    let mut history = inner.to_vec();
    history.push(private.clone());
    let sync = merge(&history, [cross, &private], "sync", west.target_schema());
    history.extend(sync);
    let graph = MigrationHistoryGraph::from_verified(history).unwrap();
    let held = graph
        .plan_apply(&BTreeSet::new(), &[private.id().clone()].into())
        .unwrap()
        .into_iter()
        .collect();
    let recovery_route = graph.plan_apply_to_default_head(&held).unwrap();
    let target = [arm.id().clone()].into();
    let route = graph.plan_apply(&held, &target).unwrap();
    assert_eq!(route, [arm.id().clone()]);
    let mut applied = held.clone();
    applied.extend(route);

    let effects: Vec<_> = applied
        .iter()
        .flat_map(|id| {
            graph
                .manifest(id)
                .unwrap()
                .steps()
                .iter()
                .filter(|s| s.as_data().is_some() || s.as_backfill().is_some())
                .map(|s| (id.name().as_str(), s.id().as_str()))
        })
        .collect();
    assert_eq!(
        effects,
        [
            ("0001_root", "seed"),
            ("0005_cross-arm-1", "t1-seed"),
            ("0005_cross-arm-1", "t1-fill"),
            ("0005_private", "seed"),
        ]
    );
    let report = type_bridge_schema_migration::verify_migration_state(
        &graph,
        &applied,
        &declared_facts(vec![]),
        None,
        None,
        &context(),
    )
    .unwrap();
    let [MigrationDriftFinding::AppliedLedger { diagnostic }] = report.findings() else {
        panic!("expected an unreachable join: {:?}", report.findings());
    };
    assert_eq!(
        diagnostic.code(),
        ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE
    );
    assert_eq!(
        diagnostic.details()["migration_id"],
        "live-runner/0006_sync".into()
    );

    let rollback = graph.plan_rollback(&applied, &target).unwrap();
    assert_eq!(rollback, [arm.id().clone()]);
    for id in rollback {
        applied.remove(&id);
    }
    assert_eq!(applied, held);
    assert_eq!(
        graph.plan_apply_to_default_head(&applied).unwrap(),
        recovery_route
    );
}

#[test]
fn a_join_with_an_applied_parent_skips_the_bonus_arm() {
    let history = bonus_history();
    let [_, _, _, _, west, bonus, arm, join] = &history;
    let graph = MigrationHistoryGraph::from_verified(history.iter().cloned()).unwrap();
    let target = BTreeSet::from([join.id().clone()]);
    let both = BTreeSet::from([west.id().clone(), bonus.id().clone()]);
    let arm_target = BTreeSet::from([migration_id("0004_bonus"), migration_id("0005_cross-arm-1")]);
    let err = graph.plan_apply(&BTreeSet::new(), &arm_target).unwrap_err();
    assert_eq!(err.code(), ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT);
    assert_eq!(err.details()["origin"], "live-runner/0004_bonus".into());
    let held = graph
        .plan_apply(&BTreeSet::new(), &both)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(
        graph.plan_apply(&held, &target).unwrap(),
        [join.id().clone()]
    );
    let done = held.union(&target).cloned().collect();
    assert_eq!(graph.applied_frontier(&done).unwrap(), [join.id().clone()]);
    assert_eq!(
        graph.plan_rollback(&done, &target).unwrap(),
        [join.id().clone()]
    );
    // The west arm already copied bonus. Its ledger contains an applied
    // parent of east, but east cannot continue this frontier. Entering east
    // on that old parent would let the ordinary bonus run a second time.
    let on_west_arm = graph
        .plan_apply(&BTreeSet::new(), &[arm.id().clone()].into())
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(
        graph
            .plan_apply(&on_west_arm, &BTreeSet::from([bonus.id().clone()]))
            .unwrap_err()
            .code(),
        ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE
    );
    // A ledger-free preview picks a representative entry; it never infers an
    // arm removal just because the caller requested the join.
    let basis = graph.rollback_preview_basis(&target).unwrap();
    assert!(basis.contains(bonus.id()) && !basis.contains(arm.id()));
    assert_eq!(
        graph.plan_rollback(&basis, &target).unwrap(),
        [join.id().clone()]
    );
}

#[test]
fn a_split_frontier_cannot_reach_the_join_and_each_arm_duplicates_an_effect() {
    let history = bonus_history();
    let [_, _, _, _, west, bonus, _, _] = &history;
    let mut input = history[..6].to_vec();
    let follow = authored("0004_private", Some(west), west.target_schema(), "private");
    input.push(follow.clone());
    let [first, second, join]: [Manifest; 3] =
        merge(&input, [bonus, &follow], "both", west.target_schema())
            .try_into()
            .unwrap();
    // A second independent join has different physical arms. If the ledger
    // stops on an earlier arm, only its own join continues that frontier.
    let parallel = merge(&input, [bonus, &follow], "again", west.target_schema());
    let final_join = build_verified_manifest(
        SchemaMigrationDraft::join(
            migration_id("0006_all"),
            vec![join.id().clone(), parallel.last().unwrap().id().clone()],
        )
        .unwrap(),
        (west.target_schema(), &context()),
    )
    .unwrap();
    input.extend(parallel.iter().cloned());
    input.extend([
        first.clone(),
        second.clone(),
        join.clone(),
        final_join.clone(),
    ]);
    let graph = MigrationHistoryGraph::from_verified(input).unwrap();
    let plan_to = |names: &[&Manifest]| {
        graph
            .plan_apply(
                &BTreeSet::new(),
                &names.iter().map(|m| m.id().clone()).collect(),
            )
            .unwrap()
            .into_iter()
            .collect::<BTreeSet<_>>()
    };
    // Neither arm is applied. Each would copy the other head's private work.
    let held = plan_to(&[bonus, &follow]);
    for (target, code) in [
        (&join, ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE),
        (&first, ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT),
        (&second, ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT),
    ] {
        let diagnostic = graph
            .plan_apply(&held, &[target.id().clone()].into())
            .unwrap_err();
        assert_eq!(diagnostic.code(), code);
    }
    let on_arm = plan_to(&[&first]);
    assert_eq!(
        graph
            .plan_apply(&on_arm, &BTreeSet::from([final_join.id().clone()]))
            .unwrap(),
        [join.id().clone(), final_join.id().clone()]
    );
    assert_eq!(
        graph
            .plan_apply(
                &on_arm,
                &BTreeSet::from([parallel.last().unwrap().id().clone()])
            )
            .unwrap_err()
            .code(),
        ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE
    );
    // Older ledgers can hold both the arm and the head it copied.
    for arm in [&first, &second] {
        let mut duplicated = held.clone();
        duplicated.insert(arm.id().clone());
        assert_eq!(
            graph
                .plan_apply(&duplicated, &[join.id().clone()].into())
                .unwrap_err()
                .code(),
            ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT
        );
    }
}

async fn bonus_counts(db: &Database) -> [usize; 3] {
    let markers = documents(
        db,
        &format!(
            "match $m isa {DATA_STEP_ENTITY}, has {DATA_STEP_KEY} $k; fetch {{ \"key\": $k }};"
        ),
    )
    .await;
    let bonus = documents(
        db,
        "match $t isa trace, has tag \"bonus\"; fetch { \"t\": { $t.* } };",
    )
    .await;
    let copied = documents(
        db,
        "match $p isa person, has copy-0 \"Ada\"; fetch { \"p\": { $p.* } };",
    )
    .await;
    [markers.len(), bonus.len(), copied.len()]
}

pub(super) async fn bonus_routes() {
    let history = bonus_history();
    let [_, _, _, _, west, bonus, arm, join] = &history;
    let approvals = history
        .iter()
        .map(|m| MigrationApplyApproval::for_manifest(m).unwrap())
        .collect::<Vec<_>>();
    let holder = LeaseHolderId::new("bonus-routes").unwrap();
    for (route, heads, before, undo_arm) in [
        (
            "both heads",
            vec![west.id().clone(), bonus.id().clone()],
            [2, 1, 1],
            false,
        ),
        ("follow-up", vec![bonus.id().clone()], [2, 1, 1], false),
        ("west", vec![west.id().clone()], [1, 0, 0], true),
        ("empty", vec![], [0, 0, 0], false),
    ] {
        let dir = TempDirectory::new();
        for manifest in &history[..6] {
            write_manifest(dir.path(), manifest);
        }
        let (managed, journal) = databases().await;
        let runner = TypeDbMigrationRunner::new(
            managed.clone(),
            journal.clone(),
            declared_facts(vec![]),
            context(),
            SchemaLoweringBinding::for_context(&context()).unwrap(),
            MigrationSafetyPolicy::default_policy(),
        );
        if heads.is_empty() {
            // There are no marker, trace or person types in a fresh database.
            let schema = managed.schema_text().await.unwrap();
            for entity in [DATA_STEP_ENTITY, "trace", "person"] {
                assert!(!schema.contains(&format!("entity {entity}")), "{schema}");
            }
        } else {
            runner
                .apply(
                    dir.path(),
                    &MigrationApplyTarget::Explicit(heads.iter().cloned().collect()),
                    &holder,
                    &approvals,
                )
                .await
                .unwrap();
            assert_eq!(bonus_counts(&managed).await, before, "{route} before");
        }
        for manifest in [arm, join] {
            write_manifest(dir.path(), manifest);
        }
        let expected_fills = usize::from(heads.is_empty() || undo_arm);
        let mut fills = Vec::new();
        if undo_arm {
            fills = apply(&runner, dir.path(), arm, &approvals).await;
            let partial = runner
                .verify(dir.path(), Some(join.target_schema()))
                .await
                .unwrap();
            assert_eq!(
                partial.findings(),
                &[MigrationDriftFinding::PendingMigrations {
                    pending: vec![join.id().clone()]
                }]
            );
        }
        fills.extend(apply(&runner, dir.path(), join, &approvals).await);
        let joined = bonus_counts(&managed).await;
        eprintln!("{route}: before {before:?}, joined {joined:?}");
        assert_eq!(joined, [2, 1, 1], "{route} joined");
        assert_eq!(fills.len(), expected_fills);
        let report = runner
            .verify(dir.path(), Some(join.target_schema()))
            .await
            .unwrap();
        assert!(report.is_clean(), "{:?}", report.findings());
        assert_eq!(report.applied_frontier(), [join.id().clone()]);
        let mut removals = BTreeSet::from([join.id().clone()]);
        let mut reverse = vec![];
        if undo_arm {
            removals.insert(arm.id().clone());
            reverse.push(MigrationApplyApproval::for_rollback(arm, SafetyClass::Opaque).unwrap());
        }
        runner
            .rollback(dir.path(), &removals, &holder, &reverse)
            .await
            .unwrap();
        let rollback = bonus_counts(&managed).await;
        assert_eq!(
            rollback,
            if undo_arm { [1, 0, 0] } else { [2, 1, 1] },
            "{route} rolled back"
        );
        let report = runner
            .verify(dir.path(), Some(join.target_schema()))
            .await
            .unwrap();
        let expected_frontier = if heads.is_empty() {
            vec![bonus.id().clone()]
        } else {
            heads
        };
        assert_eq!(report.applied_frontier(), expected_frontier);
        let fills = apply(&runner, dir.path(), join, &approvals).await;
        assert_eq!(fills.len(), usize::from(undo_arm));
        let reapplied = bonus_counts(&managed).await;
        assert_eq!(reapplied, [2, 1, 1], "{route} reapplied");
        eprintln!("{route}: rolled back {rollback:?}, reapplied {reapplied:?}");
        journal.delete_database().await.unwrap();
        managed.delete_database().await.unwrap();
    }
}

// Both databases store their rows and markers as entities. Include every
// entity's IID and attributes so a lease or journal update is visible too.
async fn snapshot(db: &Database) -> (String, Vec<serde_json::Value>) {
    let schema = db.schema_text().await.unwrap();
    let mut rows = if schema.contains("entity ") {
        documents(db, r#"match entity $t; $e isa! $t; fetch { "id": iid($e), "type": label($t), "attributes": { $e.* } };"#).await
    } else {
        vec![]
    };
    rows.sort_by(|a, b| a["id"].as_str().unwrap().cmp(b["id"].as_str().unwrap()));
    (schema, rows)
}

pub(super) enum Applied {
    Empty,
    Team,
    TeamBeforeImport,
    CompanyAfterJoinRollback,
}

pub(super) async fn refuse_duplicate(start: Applied, targets: &[&str]) {
    use duplicate_effect_history::{history, id};
    let joins = if targets.contains(&"0003_y") {
        &["x", "y"][..]
    } else {
        &["x"][..]
    };
    let graph = history(&context(), joins, ["seed"; 3]);
    let dir = TempDirectory::new();
    let mut approvals = vec![];
    for (_, m) in graph.manifests() {
        write_manifest(dir.path(), m);
        approvals.push(MigrationApplyApproval::for_manifest(m).unwrap());
    }
    let (managed, journal) = databases().await;
    let runner = TypeDbMigrationRunner::new(
        managed.clone(),
        journal.clone(),
        declared_facts(vec![]),
        context(),
        SchemaLoweringBinding::for_context(&context()).unwrap(),
        MigrationSafetyPolicy::default_policy(),
    );
    let pre = match start {
        Applied::Empty => &[][..],
        Applied::Team | Applied::TeamBeforeImport => &["0002_team"],
        Applied::CompanyAfterJoinRollback => &["0002_company", "0003_x"][..],
    };
    for name in pre {
        apply(
            &runner,
            dir.path(),
            graph.manifest(&id(name)).unwrap(),
            &approvals,
        )
        .await;
    }
    let holder = LeaseHolderId::new("refusal").unwrap();
    if matches!(start, Applied::CompanyAfterJoinRollback) {
        runner
            .rollback(dir.path(), &[id("0003_x")].into(), &holder, &[])
            .await
            .unwrap();
    }
    let old = managed.derived_legacy_journal_database();
    let frozen = if matches!(start, Applied::TeamBeforeImport) {
        let held = ["0001_base", "0002_team"].map(|name| graph.manifest(&id(name)).unwrap());
        adopted_history::seed_frozen_journal(&managed, &context(), &held).await;
        journal.delete_database().await.unwrap();
        journal.create_database().await.unwrap();
        Some(snapshot(&old).await)
    } else {
        None
    };
    let before = (snapshot(&managed).await, snapshot(&journal).await);
    let target = MigrationApplyTarget::Explicit(targets.iter().map(|n| id(n)).collect());
    let result = runner.apply(dir.path(), &target, &holder, &approvals).await;
    let after = (snapshot(&managed).await, snapshot(&journal).await);
    let frozen_after = if frozen.is_some() {
        let rows = snapshot(&old).await;
        old.delete_database().await.unwrap();
        Some(rows)
    } else {
        None
    };
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
    let Err(MigrationDirectoryApplyError::Diagnostic(error)) = result else {
        panic!("{result:?}")
    };
    assert_eq!(error.code(), ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT);
    assert_eq!(frozen_after, frozen);
    assert_eq!(after, before);
    let ((_, data), (_, journal)) = before;
    let count = |label: &str| data.iter().filter(|r| r["type"] == label).count();
    let markers = count(DATA_STEP_ENTITY);
    let traces = count("trace");
    assert_eq!(traces, pre.len());
    assert_eq!(markers, traces + usize::from(!pre.is_empty()));
    assert_eq!(
        journal.is_empty(),
        matches!(start, Applied::Empty | Applied::TeamBeforeImport)
    );
    eprintln!(
        "{targets:?} refused: {markers} markers, {traces} trace rows, {} journal entities unchanged",
        journal.len()
    );
}
