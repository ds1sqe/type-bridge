//! Count independently observable effects along both entries of each old join.
use super::*;
use type_bridge_contract::id::AttributeId;
use type_bridge_contract::migration_backfill::{
    AttributeBackfillPlan, BackfillPartition, BackfillReverseProgram,
};
use type_bridge_contract::migration_data::{DataProgram, DataStep};
use type_bridge_contract::query_plan::TypeMatchMode;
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

fn model(entities: &str) -> DeclaredSchema {
    let definitions = format!(
        "define
        attribute uid, value string;
        attribute old-name, value string;
        attribute new-name, value string;
        entity person, owns uid @key, owns old-name, owns new-name;
        attribute tag, value string;
        entity trace, owns tag;
        {entities}"
    );
    typeql_to_declared(DocumentId::new("cross.typeql").unwrap(), &definitions).unwrap()
}

fn seed(tag: &str) -> MigrationStep {
    let (insert, delete) = if tag == "base" {
        (
            "insert $p isa person, has uid \"1\", has old-name \"Ada\";".into(),
            "match $p isa person; delete $p;".into(),
        )
    } else {
        (
            format!("insert $t isa trace, has tag \"{tag}\";"),
            format!("match $t isa trace, has tag \"{tag}\"; delete $t;"),
        )
    };
    MigrationStep::Data(
        DataStep::new(
            MigrationStepId::new("seed").unwrap(),
            DataProgram::Typeql { text: insert },
            Some(DataProgram::Typeql { text: delete }),
        )
        .unwrap(),
    )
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
    steps.push(seed(tag));
    if tag == "team" {
        let plan = AttributeBackfillPlan::new(
            entity_id("person"),
            AttributeId::new("old-name").unwrap(),
            AttributeId::new("new-name").unwrap(),
            TypeMatchMode::Isa,
            BackfillPartition::new(1, AttributeId::new("uid").unwrap()).unwrap(),
            managed_schema_state(to, &context())
                .unwrap()
                .managed_semantic_schema()
                .clone(),
            Some(BackfillReverseProgram::RemoveEqualCopiedDestination),
        )
        .unwrap();
        steps.push(MigrationStep::backfill(MigrationStepId::new("fill").unwrap(), plan).unwrap());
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

fn assert_origin(manifest: &Manifest, index: usize, migration: &str, step: &str) {
    let physical = &manifest.steps()[index];
    let (migration_id, step_id) = match manifest.arm_provenance() {
        None => (manifest.id(), physical.id()),
        Some(records) => {
            let type_bridge_schema_migration::ArmStepSource::Copied { origin, .. } =
                &records.step_sources[index]
            else {
                panic!("a data step or backfill must have an ordinary origin");
            };
            (&origin.migration_id, &origin.step_id)
        }
    };
    assert_eq!(migration_id, &super::migration_id(migration));
    assert_eq!(step_id.as_str(), step);
}

// The oracle identifies a copied insert by its distinguishable authored program,
// independently of the arm's origin labels. It checks the full marker multiset.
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
                let (tag, author) = [
                    ("base", "0001_base"),
                    ("company", "0002_company"),
                    ("team", "0002_team"),
                    ("x", "0004_p"),
                    ("y", "0004_q"),
                ]
                .into_iter()
                .find(|(tag, _)| seed(tag).as_data().unwrap().forward() == data.forward())
                .unwrap();
                assert_origin(m, index, author, "seed");
                ledger_tags.push(tag);
                expected_keys.push(vec![
                    "runner-live-scope".to_owned(),
                    "live-runner".into(),
                    m.id().name().as_str().into(),
                    step.id().as_str().into(),
                ]);
            }
            if step.as_backfill().is_some() {
                assert_origin(m, index, "0002_team", "fill");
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
