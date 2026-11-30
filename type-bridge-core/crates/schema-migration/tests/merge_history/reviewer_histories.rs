//! Small histories that distinguish physical copies, ordinary origins and
//! earlier schema resolutions when independently merged branches meet again.
use super::*;

fn insert(entity: &str) -> DataProgram {
    DataProgram::Typeql {
        text: format!("insert $p isa {entity};"),
    }
}

fn data_node(
    h: &mut History,
    parents: &[&str],
    name: &str,
    steps: &[(&str, DataProgram)],
) -> String {
    let source = h.target(parents[0]);
    let draft = SchemaMigrationDraft::new(
        id(name),
        parents.iter().map(|p| id(p)).collect(),
        steps
            .iter()
            .map(|(local, body)| {
                MigrationStep::Data(
                    DataStep::new(MigrationStepId::new(*local).unwrap(), body.clone(), None)
                        .unwrap(),
                )
            })
            .collect(),
    )
    .unwrap();
    h.push(build_verified_manifest(draft, (&source, &context())).unwrap())
}

#[test]
fn identical_inserts_keep_their_local_and_migration_identities() {
    let mut h = History::default();
    let g = h.make(None, "root", COMPANY);
    let seed = insert("company");
    let a = data_node(&mut h, &[&g], "0002_a", &[("red", seed.clone())]);
    let b = data_node(&mut h, &[&g], "0002_b", &[("blue", seed.clone())]);
    let x = join_pair(&mut h, &a, &b, "east", COMPANY);
    let y = join_pair(&mut h, &a, &b, "west", COMPANY);
    let p = data_node(
        &mut h,
        &[&x],
        "0004_p",
        &[("first", seed.clone()), ("second", seed)],
    );
    let merged = pair(&h, &y, &p, "final", COMPANY, &[]).unwrap();
    assert_routes(
        &h,
        &merged,
        [true, false],
        &[(&a, "red"), (&b, "blue"), (&p, "first"), (&p, "second")],
    );
    assert_eq!(
        step_ids(merged.arms()[0].manifest()),
        ["t1-first", "t1-second"]
    );
}

#[test]
fn a_rebased_insert_and_its_original_both_reach_the_new_join() {
    let mut h = History::default();
    let root = h.make(None, "root", COMPANY);
    let a = data_node(&mut h, &[&root], "0002_a", &[("a", insert("person"))]);
    let b = data_node(&mut h, &[&root], "0002_b", &[("b", insert("person"))]);
    let x = join_pair(&mut h, &a, &b, "east", COMPANY);
    let leaf = data_node(
        &mut h,
        &[&root],
        "0002_leaf",
        &[("seed", insert("company"))],
    );
    let rebase = h.rebase(&x, COMPANY, &[], &[]).unwrap();
    let [copy] = rebase.migrations() else {
        panic!("one rebased migration")
    };
    assert_eq!(copy.replaces(), &id(&leaf));
    let p = h.push(copy.migration().manifest().clone());
    let y = join_pair(&mut h, &a, &leaf, "west", COMPANY);
    let merged = pair(&h, &p, &y, "final", COMPANY, &[]).unwrap();
    for arm in merged.arms() {
        h.push(arm.manifest().clone());
    }
    let join = h.push(merged.join().manifest().clone());
    let graph = h.graph();
    // Each entry already has one of the two identical inserts. Its final
    // arm supplies the other. Inspect the programs actually planned.
    let count_seeds = |path: &[MigrationId]| {
        path.iter()
            .flat_map(|id| graph.manifest(id).unwrap().steps())
            .filter_map(MigrationStep::as_data)
            .filter(|d| *d.forward() == insert("company"))
            .count()
    };
    let target = BTreeSet::from([id(&join)]);
    assert_eq!(
        count_seeds(&graph.plan_apply(&BTreeSet::new(), &target).unwrap()),
        2
    );
    for head in [&p, &y] {
        for prefix in entries_to(&graph, &id(head)) {
            let applied = prefix.iter().cloned().collect();
            let tail = graph.plan_apply(&applied, &target).unwrap();
            assert_eq!(count_seeds(&prefix), 1);
            assert_eq!(count_seeds(&tail), 1);
        }
    }
}

#[test]
fn a_shared_checkpoint_with_an_old_duplicate_adds_only_the_private_steps() {
    let mut h = History::default();
    let root = h.make(None, "root", COMPANY);
    let a = data_node(&mut h, &[&root], "0002_a", &[("first", insert("company"))]);
    let b = data_node(&mut h, &[&root], "0002_b", &[("second", insert("person"))]);
    let x = join_pair(&mut h, &a, &b, "east", COMPANY);
    let y = join_pair(&mut h, &a, &b, "west", COMPANY);
    let checkpoint = data_node(
        &mut h,
        &[&x, &y],
        "0004_both",
        &[("checkpoint", insert("person"))],
    );
    let p = data_node(&mut h, &[&checkpoint], "0005_p", &[("p", insert("person"))]);
    let q = data_node(
        &mut h,
        &[&checkpoint],
        "0005_q",
        &[("q", insert("company"))],
    );
    let merged = pair(&h, &p, &q, "final", COMPANY, &[]).unwrap();
    let [left, right] = merged.arms() else {
        panic!("each head needs the other's private insert")
    };
    assert_eq!(step_ids(left.manifest()), ["t0-q"]);
    assert_eq!(step_ids(right.manifest()), ["t0-p"]);
    let graph = h.graph();
    let path = graph
        .plan_apply(&BTreeSet::new(), &BTreeSet::from([id(&checkpoint)]))
        .unwrap();
    let copies = path
        .iter()
        .flat_map(|id| graph.manifest(id).unwrap().steps())
        .filter(|s| s.id().as_str().ends_with("-second"))
        .count();
    assert_eq!(
        copies, 2,
        "the duplicate was already in the common checkpoint"
    );
}

#[test]
fn requiring_two_data_parents_only_copies_the_missing_parent_and_followup() {
    let mut h = History::default();
    let root = h.make(None, "root", COMPANY);
    let a = data_node(&mut h, &[&root], "0002_a", &[("a", insert("company"))]);
    let b = data_node(&mut h, &[&root], "0002_b", &[("b", insert("company"))]);
    let required = data_node(
        &mut h,
        &[&a, &b],
        "0003_required",
        &[("both", insert("company"))],
    );
    let c = data_node(&mut h, &[&a], "0003_c", &[("c", insert("company"))]);
    let z = pair(&h, &c, &required, "final", COMPANY, &[]).unwrap();
    let [left, right] = z.arms() else {
        panic!("two private continuations")
    };
    assert_eq!(step_ids(left.manifest()), ["t0-b", "t1-both"]);
    assert_eq!(step_ids(right.manifest()), ["t0-c"]);
}

#[test]
fn losing_the_inserted_type_refuses_a_plan_but_reports_an_opaque_copy() {
    const ARCHIVE: &str = "entity person; entity archive;";
    let mut h = History::default();
    let root = h.make(None, "root", ARCHIVE);
    let a = data_node(&mut h, &[&root], "0002_a", &[("a", insert("person"))]);
    let b = data_node(&mut h, &[&root], "0002_b", &[("b", insert("person"))]);
    let drop = join_pair(&mut h, &a, &b, "drop", "entity person;");
    let keep = join_pair(&mut h, &a, &b, "keep", ARCHIVE);
    let plan = DataProgram::Plan {
        plan: Box::new(insert_plan(&schema(ARCHIVE), "archive").0),
    };
    let typed = data_node(&mut h, &[&keep], "0004_typed", &[("resident", plan)]);
    let raw = data_node(
        &mut h,
        &[&keep],
        "0004_raw",
        &[("resident", insert("archive"))],
    );
    let e = pair(&h, &drop, &typed, "final", "entity person;", &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&e), "migration_merge_step_unbindable");
    assert_eq!(
        e.details().get("migration_id"),
        Some(&DiagnosticDetailValue::Text(format!("example/{typed}")))
    );
    let z = pair(&h, &drop, &raw, "final", "entity person;", &[]).unwrap();
    let arm = z
        .arms()
        .iter()
        .map(|a| a.manifest())
        .find(|a| a.parents() == [id(&drop)])
        .unwrap();
    assert_eq!(
        z.opaque_transplants(),
        [(
            arm.id().clone(),
            MigrationStepId::new("t1-resident").unwrap()
        )]
    );
    let kept = pair(&h, &drop, &raw, "final", ARCHIVE, &["declaration archive"]).unwrap();
    let [arm] = kept.arms() else {
        panic!("only the drop entry needs work")
    };
    assert_eq!(
        step_ids(arm.manifest()),
        ["t0-resolve-schema-delta", "t1-resident"]
    );
}

#[test]
fn competing_join_resolutions_classify_the_lost_owner_or_ownership_as_structural() {
    const G: &str = "entity person; entity archive; attribute tag, value string;";
    const DROP: &str = "entity person; attribute tag, value string;";
    const KEEP: &str = "entity person; entity archive, owns tag; attribute tag, value string;";
    let mut h = History::default();
    let root = h.make(None, "root", G);
    let a = data_node(&mut h, &[&root], "0002_a", &[("a", insert("person"))]);
    let b = data_node(&mut h, &[&root], "0002_b", &[("b", insert("person"))]);
    let x = join_pair(&mut h, &a, &b, "drop", DROP);
    let y = join_pair(&mut h, &a, &b, "owner", KEEP);
    for (w, key, arms) in [
        (DROP, "owns entity archive.tag", [false, true]),
        (KEEP, "declaration archive", [true, false]),
    ] {
        let z = pair(&h, &x, &y, "final", w, &[]).unwrap();
        assert!(
            z.migration_report()
                .entries()
                .iter()
                .any(|e| e.key().to_string() == key
                    && matches!(e.outcome(), SchemaMergeOutcome::Structural { .. }))
        );
        assert_routes(&h, &z, arms, &[(&a, "a"), (&b, "b")]);
    }
}

#[test]
fn interleaved_inserts_and_backfills_keep_their_order_from_intermediate_entries() {
    let (mut h, root, a, b) = two_effect_branches();
    // A inserts, fills, then inserts again. B fills first, then inserts.
    for manifest in &mut h.0 {
        if manifest.id() == &id(&a) || manifest.id() == &id(&b) {
            let mut steps = manifest.steps().to_vec();
            if manifest.id() == &id(&b) {
                let fill = steps.pop().unwrap();
                assert!(fill.as_backfill().is_some());
                let before_insert = steps.len() - 1;
                steps.insert(before_insert, fill);
            } else {
                steps.push(MigrationStep::Data(
                    DataStep::new(
                        MigrationStepId::new("tail").unwrap(),
                        insert("person"),
                        None,
                    )
                    .unwrap(),
                ));
            }
            *manifest = with_steps(manifest, steps);
        }
    }
    let w = fixture_schema("company team");
    let x = join_pair(&mut h, &a, &b, "east", &w);
    let y = join_pair(&mut h, &a, &b, "west", &w);
    let p = h.make(Some(&x), "add-elm", &fixture_schema("company team elm"));
    let q = h.make(Some(&y), "add-oak", &fixture_schema("company team oak"));
    let z = pair(
        &h,
        &p,
        &q,
        "final",
        &fixture_schema("company team elm oak"),
        &[],
    )
    .unwrap();
    assert_routes(
        &h,
        &z,
        [true, true],
        &[
            (&a, "seed"),
            (&a, "fill"),
            (&a, "tail"),
            (&b, "fill"),
            (&b, "seed"),
        ],
    );
    for arm in z.arms() {
        // Donor zero projects an already-held join schema and emits nothing.
        assert_eq!(step_ids(arm.manifest()), ["t1-schema-delta"]);
        h.push(arm.manifest().clone());
    }
    let final_id = id(&h.push(z.join().manifest().clone()));
    let graph = h.graph();
    let routes = entries_to(&graph, &final_id);
    for start in [&root, &a, &b, &x, &y] {
        for mut prefix in entries_to(&graph, &id(start)) {
            let applied = prefix.iter().cloned().collect();
            prefix.extend(
                graph
                    .plan_apply(&applied, &BTreeSet::from([final_id.clone()]))
                    .unwrap(),
            );
            assert!(
                routes.contains(&prefix),
                "unverified continuation from {start}"
            );
        }
    }
}
