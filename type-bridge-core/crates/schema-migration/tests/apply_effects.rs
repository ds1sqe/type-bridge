//! Physical effect counts on every reachable ledger of two data-only branches.
#[path = "../../../../tests/support/duplicate_effect_history.rs"]
mod duplicate_effect_history;
use duplicate_effect_history::{history, id};
use std::collections::{BTreeMap, BTreeSet};
use type_bridge_contract::{error_code::ErrorCode, migration::MigrationId};
use type_bridge_schema::ManagedDeltaContext;
use type_bridge_schema_migration::{
    MigrationHistoryGraph, migration_runtime_capability_vocabulary,
};

type Ids = BTreeSet<MigrationId>;

fn context() -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new("effects").unwrap(),
        type_bridge_contract::fingerprint::SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        migration_runtime_capability_vocabulary().unwrap(),
    )
}

fn graph(joins: &[&str]) -> MigrationHistoryGraph {
    history(&context(), joins, ["seed"; 3])
}

fn refuse(
    graph: &MigrationHistoryGraph,
    held: &Ids,
    targets: &[&str],
    origin: &str,
    step: &str,
    nodes: [&str; 2],
) {
    let error = graph
        .plan_apply(held, &targets.iter().map(|n| id(n)).collect())
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT);
    let source = format!("example/{origin}");
    let migrations = nodes.map(|n| format!("example/{n}"));
    assert_eq!(error.details()["origin"], source.clone().into());
    assert_eq!(error.details()["step"], step.into());
    assert_eq!(error.details()["migrations"], migrations.to_vec().into());
    for name in [source.as_str(), step, &migrations[0], &migrations[1]] {
        assert!(error.message().contains(name), "{error}");
    }
}

#[test]
fn data_only_arm_frontier_then_ordinary_target() {
    let graph = graph(&["x"]);
    let mut held: Ids = graph
        .plan_apply(&Ids::new(), &[id("0002_company")].into())
        .unwrap()
        .into_iter()
        .collect();
    let join = [id("0003_x")].into();
    held.extend(graph.plan_apply(&held, &join).unwrap());
    for removed in graph.plan_rollback(&held, &join).unwrap() {
        held.remove(&removed);
    }
    refuse(
        &graph,
        &held,
        &["0002_team"],
        "0002_team",
        "fill",
        ["0002_team", "0003_x-arm-1"],
    );
    // A ledger created by an older planner is checked even on a no-op.
    held.insert(id("0002_team"));
    refuse(
        &graph,
        &held,
        &[],
        "0002_team",
        "fill",
        ["0002_team", "0003_x-arm-1"],
    );
}

#[test]
fn explicit_pair_from_one_input() {
    let graph = graph(&["x"]);
    refuse(
        &graph,
        &Ids::new(),
        &["0002_team", "0003_x"],
        "0002_team",
        "fill",
        ["0002_team", "0003_x-arm-1"],
    );
    refuse(
        &graph,
        &[id("0001_base"), id("0002_team")].into(),
        &["0002_company", "0003_x"],
        "0002_company",
        "seed",
        ["0002_company", "0003_x-arm-2"],
    );
}

#[test]
fn explicit_two_joins() {
    refuse(
        &graph(&["x", "y"]),
        &Ids::new(),
        &["0003_x", "0003_y"],
        "0002_team",
        "fill",
        ["0003_x-arm-1", "0003_y-arm-1"],
    );
}

#[test]
fn an_arm_of_a_three_entry_join_supplies_the_other_inputs_union() {
    use type_bridge_schema_migration::{SchemaMigrationDraft, build_verified_manifest};
    let context = context();
    let graph = history(&context, &["x"], ["seed"; 3]);
    let old = graph.manifest(&id("0003_x")).unwrap();
    let third = build_verified_manifest(
        SchemaMigrationDraft::new(
            id("0002_third"),
            vec![id("0001_base")],
            vec![duplicate_effect_history::seed("third", "third-seed")],
        )
        .unwrap(),
        (old.source_schema(), &context),
    )
    .unwrap();
    let mut parents = old.parents().to_vec();
    parents.push(third.id().clone());
    let join = build_verified_manifest(
        SchemaMigrationDraft::join(old.id().clone(), parents).unwrap(),
        (old.source_schema(), &context),
    )
    .unwrap();
    let graph = MigrationHistoryGraph::from_verified(
        graph
            .manifests()
            .filter(|(n, _)| *n != old.id())
            .map(|(_, m)| m.clone())
            .chain([third, join]),
    )
    .unwrap();
    let held = [id("0001_base"), id("0002_company"), id("0003_x-arm-1")].into();
    refuse(
        &graph,
        &held,
        &["0002_third"],
        "0002_third",
        "third-seed",
        ["0002_third", "0003_x-arm-1"],
    );
}

fn check_physical_steps(graph: &MigrationHistoryGraph, held: &Ids) {
    let mut counts = BTreeMap::new();
    for node in held {
        for step in graph.manifest(node).unwrap().steps() {
            if step.as_data().is_none() && step.as_backfill().is_none() {
                continue;
            }
            let mut name = step.id().as_str();
            while let Some((prefix, rest)) = name.split_once('-')
                && prefix
                    .strip_prefix('t')
                    .is_some_and(|k| k.parse::<usize>().is_ok())
            {
                name = rest;
            }
            *counts.entry(name).or_insert(0) += 1;
        }
    }
    // In this fixture either arm completes both branches, even after the
    // join alone is rolled back. Each branch's local IDs are unique.
    let both = held.iter().any(|n| n.name().as_str().starts_with("0003_"));
    let company = both || held.contains(&id("0002_company"));
    let team = both || held.contains(&id("0002_team"));
    for (name, present) in [
        ("base-seed", !held.is_empty()),
        ("company-seed", company),
        ("team-seed", team),
        ("fill", team),
    ] {
        assert_eq!(
            counts.remove(name).unwrap_or(0),
            usize::from(present),
            "{name} in {held:?}"
        );
    }
    assert!(counts.is_empty());
}

#[test]
fn all_reachable_apply_outcomes_count_each_physical_effect_once() {
    for (joins, states) in [(&["x"][..], 9), (&["x", "y"], 13)] {
        let graph = history(
            &context(),
            joins,
            ["base-seed", "company-seed", "team-seed"],
        );
        let nodes = graph.topological_order();
        let subsets: Vec<Ids> = (0..1 << nodes.len())
            .map(|mask: usize| {
                nodes
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, id)| id.clone())
                    .collect()
            })
            .collect();
        let mut pending = vec![Ids::new()];
        let mut seen = BTreeSet::from([Ids::new()]);
        let mut requests = 0;
        while let Some(held) = pending.pop() {
            for targets in &subsets {
                requests += 1;
                let apply = graph
                    .plan_apply(&held, targets)
                    .ok()
                    .map(|plan| held.iter().cloned().chain(plan).collect());
                let rollback = graph
                    .plan_rollback(&held, targets)
                    .ok()
                    .map(|_| held.difference(targets).cloned().collect());
                for outcome in [apply, rollback].into_iter().flatten() {
                    check_physical_steps(&graph, &outcome);
                    if seen.insert(outcome.clone()) {
                        pending.push(outcome);
                    }
                }
            }
        }
        eprintln!(
            "{joins:?}: {} reachable states, {requests} explicit apply requests and {requests} rollback requests",
            seen.len()
        );
        assert_eq!(seen.len(), states);
        assert_eq!(requests, states * subsets.len());
    }
}
