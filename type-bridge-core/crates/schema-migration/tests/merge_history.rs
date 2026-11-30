//! `migration merge` in the library: transplanting each head's branch onto
//! the other (backfills and data steps included), the join, head selection,
//! the join preview and the two-head refusal hint.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticDetailValue};
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration::{
    MigrationFormat, MigrationId, MigrationStep, MigrationStepId,
};
use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
use type_bridge_contract::migration_backfill::{
    AttributeBackfillPlan, BackfillPartition, BackfillReverseProgram,
};
use type_bridge_contract::migration_data::{DataProgram, DataStep};
use type_bridge_contract::query_plan::{
    InsertThing, Operation, PlanSpec, QueryOutput, QueryPlan, Stage, TypeMatchMode, WriteReturns,
};
use type_bridge_contract::schema::{DeclaredSchema, DocumentId, SourcedSchemaFact};
use type_bridge_schema::{ManagedDeltaContext, SafetyClass, managed_schema_state};
use type_bridge_schema_compat::typeql_to_declared;
use type_bridge_schema_migration::{
    ArmBoundaryState, ArmDerivedStep, ArmProvenance, ArmSegment, ArmStepOrigin, ArmStepSource,
    BackfillMigrationGenerationRequest, GeneratedMerge, GeneratedRebase, MigrationApplyTarget,
    MigrationGenerationOutcome, MigrationGenerationRequest, MigrationHistoryGraph,
    MigrationMergeBase, MigrationMergeError, MigrationMergeRequest, MigrationRebaseRequest,
    SchemaConflictKind, SchemaLoweringBinding, SchemaMergeOutcome, SchemaMergeSide,
    SchemaMigrationDraft, VerifiedSchemaMigrationManifest, build_verified_manifest,
    build_verified_migration_apply_preview, build_verified_migration_rollback_preview,
    discover_verified_migration_chain, encode_verified_manifest, generate_backfill_migration,
    generate_data_migration, generate_merge_migration, generate_next_migration, generate_rebase,
    migration_runtime_capability_vocabulary, render_join_preview, select_merge_heads,
    select_rebase_branch,
};

fn context() -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        ManagedScopeId::new("merge-schema").unwrap(),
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
        DocumentId::new("merge-history.tql").unwrap(),
        &format!("define {text}"),
    )
    .unwrap_or_else(|error| panic!("fixture schema `{text}`: {error}"))
}

fn id(name: &str) -> MigrationId {
    MigrationId::new("example", name).unwrap()
}

/// A history authored the way `migration make` authors it, one branch at a time.
#[derive(Default)]
struct History(Vec<VerifiedSchemaMigrationManifest>);

impl History {
    fn graph(&self) -> MigrationHistoryGraph {
        MigrationHistoryGraph::from_verified(self.0.clone()).unwrap()
    }

    /// The graph of `head` and its ancestors, whose sole head is `head`.
    fn branch(&self, head: Option<&str>) -> MigrationHistoryGraph {
        let mut keep = BTreeSet::new();
        let mut pending = head.map(id).into_iter().collect::<Vec<_>>();
        while let Some(next) = pending.pop() {
            if !keep.insert(next.clone()) {
                continue;
            }
            let manifest = self.0.iter().find(|m| m.id() == &next).unwrap();
            pending.extend(manifest.parents().iter().cloned());
        }
        MigrationHistoryGraph::from_verified(
            self.0.iter().filter(|m| keep.contains(m.id())).cloned(),
        )
        .unwrap()
    }

    fn target(&self, name: &str) -> DeclaredSchema {
        let graph = self.graph();
        graph.manifest(&id(name)).unwrap().target_schema().clone()
    }

    fn make(&mut self, parent: Option<&str>, name: &str, target: &str) -> String {
        let MigrationGenerationOutcome::Generated(generated) = generate_next_migration(
            &self.branch(parent),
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
        self.push(generated.manifest().clone())
    }

    fn push(&mut self, manifest: VerifiedSchemaMigrationManifest) -> String {
        let name = manifest.id().name().as_str().to_owned();
        self.0.push(manifest);
        name
    }

    fn rebase(
        &self,
        onto: &str,
        workspace: &str,
        environments: &[(&str, &BTreeSet<MigrationId>)],
        accepted: &[&str],
    ) -> Result<GeneratedRebase, MigrationMergeError> {
        let graph = self.graph();
        let branch = select_rebase_branch(&graph, &id(onto), None).unwrap();
        generate_rebase(
            &graph,
            &MigrationRebaseRequest {
                app_label: "example",
                onto: &id(onto),
                branch: &branch,
                environments,
                genesis_source: &schema(""),
                desired: &schema(workspace),
                accepted_drops: &accepted.iter().map(|key| (*key).to_owned()).collect(),
                context: &context(),
            },
        )
    }

    fn merge(
        &self,
        workspace: &str,
        accepted: &[&str],
    ) -> Result<GeneratedMerge, MigrationMergeError> {
        let graph = self.graph();
        let heads = select_merge_heads(&graph, None).unwrap();
        generate_merge_migration(
            &graph,
            &MigrationMergeRequest {
                app_label: "example",
                base_name: "sync",
                heads: &heads,
                genesis_source: &schema(""),
                desired: &schema(workspace),
                accepted_drops: &accepted.iter().map(|key| (*key).to_owned()).collect(),
                context: &context(),
            },
        )
    }
}

const BASE: &str = "entity person, owns person-id @key, owns name; \
    attribute person-id, value string; attribute name, value string;";
const OURS: &str = "entity person, owns person-id @key, owns name, owns nickname @card(0..1); \
    entity company, owns name; attribute person-id, value string; \
    attribute name, value string; attribute nickname, value string;";
const EXPAND: &str = "entity person, owns person-id @key, owns name, owns full-name, \
    owns nickname @card(0..3); attribute person-id, value string; attribute name, value string; \
    attribute full-name, value string; attribute nickname, value string;";
const CONTRACT: &str = "entity person, owns person-id @key, owns full-name, \
    owns nickname @card(0..3); attribute person-id, value string; \
    attribute full-name, value string; attribute nickname, value string;";
/// Both sides kept; `name` stays because `company` owns it, and the
/// nickname cardinality both sides added differently is resolved.
/// Theirs' removal of `name`'s value type cannot be proven impossible (an
/// ownership's value-type path is not intrinsic), so merging into `MERGED`
/// accepts it as dropped: [`KEEP_NAME`].
const KEEP_NAME: &str = "value name";
const MERGED: &str = "entity person, owns person-id @key, owns full-name, \
    owns nickname @card(0..2); entity company, owns name; attribute person-id, value string; \
    attribute name, value string; attribute full-name, value string; \
    attribute nickname, value string;";

/// base -> ours (company, nickname); base -> theirs: expand (full-name),
/// backfill (name -> full-name), contract (drop name).
fn diverged() -> History {
    let mut history = History::default();
    let base = history.make(None, "initial", BASE);
    history.make(Some(&base), "company", OURS);
    let expand = history.make(Some(&base), "full-name", EXPAND);
    let backfill = copy_name_backfill(&mut history, &expand);
    history.make(Some(&backfill), "drop-name", CONTRACT);
    history
}

fn copy_name_backfill(history: &mut History, expand: &str) -> String {
    let semantics = managed_schema_state(&history.target(expand), &context())
        .unwrap()
        .managed_semantic_schema()
        .clone();
    let plan = AttributeBackfillPlan::new(
        TypeId::new(TypeKind::Entity, "person").unwrap(),
        AttributeId::new("name").unwrap(),
        AttributeId::new("full-name").unwrap(),
        TypeMatchMode::Isa,
        BackfillPartition::new(128, AttributeId::new("person-id").unwrap()).unwrap(),
        semantics,
        Some(BackfillReverseProgram::RemoveEqualCopiedDestination),
    )
    .unwrap();
    let backfill = generate_backfill_migration(
        &history.branch(Some(expand)),
        &BackfillMigrationGenerationRequest {
            app_label: "example",
            base_name: "copy-name",
            genesis_source: &schema(""),
            desired: &schema(EXPAND),
            plan: &plan,
            context: &context(),
        },
    )
    .unwrap();
    history.push(backfill.manifest().clone())
}

fn step_ids(manifest: &VerifiedSchemaMigrationManifest) -> Vec<String> {
    manifest
        .steps()
        .iter()
        .map(|step| step.id().as_str().to_owned())
        .collect()
}

fn provenance(arm: &VerifiedSchemaMigrationManifest) -> &ArmProvenance {
    assert_eq!(arm.format(), &MigrationFormat::V3);
    arm.arm_provenance().unwrap()
}

fn copied(donor_step: &str, ordinary: &str, original_step: &str) -> ArmStepSource {
    ArmStepSource::Copied {
        donor_step: MigrationStepId::new(donor_step).unwrap(),
        origin: ArmStepOrigin {
            migration_id: id(ordinary),
            step_id: MigrationStepId::new(original_step).unwrap(),
        },
    }
}

fn segment(donor: &str, end: usize, state_after: ArmBoundaryState) -> ArmSegment {
    ArmSegment {
        donor: id(donor),
        end,
        state_after,
    }
}

fn code(diagnostic: &Diagnostic) -> &str {
    diagnostic.code().as_str()
}

#[test]
fn each_head_gets_an_arm_that_transplants_the_other_branch_step_by_step() {
    let history = diverged();
    let merge = history
        .merge(MERGED, &[KEEP_NAME])
        .expect("the merged workspace keeps both sides");
    assert_eq!(merge.heads(), &[id("0002_company"), id("0004_drop-name")]);
    assert_eq!(
        merge.base(),
        &MigrationMergeBase::Migration(id("0001_initial"))
    );
    let [arm1, arm2] = merge.arms() else {
        panic!("both heads need an arm");
    };

    // Head 1 replays expand, backfill and contract: the backfill is re-bound
    // to the arm's schema between the two deltas.
    let arm1 = arm1.manifest();
    assert_eq!(arm1.id(), &id("0005_sync-arm-1"));
    assert_eq!(arm1.parents(), [id("0002_company")]);
    assert_eq!(
        step_ids(arm1),
        ["t0-schema-delta", "t1-backfill", "t2-schema-delta"]
    );
    let expanded = arm1.steps()[0]
        .as_schema_delta()
        .unwrap()
        .delta()
        .target()
        .into();
    assert_eq!(
        provenance(arm1).segments,
        [
            segment("0002_full-name", 1, expanded),
            segment("0003_copy-name", 2, expanded),
            segment("0004_drop-name", 3, arm1.target_state().into()),
        ]
    );
    assert_eq!(
        provenance(arm1).step_sources,
        [
            copied("schema-delta", "0002_full-name", "schema-delta"),
            copied("backfill", "0003_copy-name", "backfill"),
            copied("schema-delta", "0004_drop-name", "schema-delta"),
        ]
    );
    // The verified arm proves the plan binds its exact intermediate schema,
    // which is neither the original branch's nor the arm's source.
    let (_, plan) = arm1.steps()[1].as_backfill().unwrap();
    let graph = history.graph();
    let original = graph.manifest(&id("0003_copy-name")).unwrap();
    let (_, original) = original.steps()[0].as_backfill().unwrap();
    assert_eq!(
        (plan.owner(), plan.source(), plan.destination()),
        (original.owner(), original.source(), original.destination())
    );
    assert_ne!(plan.managed_semantics(), original.managed_semantics());
    assert_ne!(
        plan.managed_semantics(),
        arm1.source_state().managed_semantic_schema()
    );
    assert_eq!(arm1.safety(), SafetyClass::Destructive);

    // Head 2 replays the other side's one migration; narrowing the conflicting
    // cardinality to the workspace's value re-derives its own assertion.
    let arm2 = arm2.manifest();
    assert_eq!(arm2.parents(), [id("0004_drop-name")]);
    let ids = step_ids(arm2);
    assert_eq!(ids.last().map(String::as_str), Some("t0-schema-delta"));
    assert!(
        ids[..ids.len() - 1]
            .iter()
            .all(|id| id.starts_with("t0-schema-delta-assert-")),
        "{ids:?}"
    );
    assert!(
        ids.len() > 1,
        "the narrowed cardinality is asserted: {ids:?}"
    );

    assert_eq!(
        provenance(arm2).segments,
        [segment(
            "0002_company",
            ids.len(),
            arm2.target_state().into()
        )]
    );
    let (delta, assertions) = provenance(arm2).step_sources.split_last().unwrap();
    assert_eq!(
        delta,
        &copied("schema-delta", "0002_company", "schema-delta")
    );
    assert_eq!(
        assertions,
        vec![
            ArmStepSource::Derived {
                derived: ArmDerivedStep::Assertion
            };
            ids.len() - 1
        ]
    );

    let workspace = managed_schema_state(&schema(MERGED), &context()).unwrap();
    for arm in [arm1, arm2] {
        assert_eq!(arm.target_state(), &workspace);
    }
    let join = merge.join().manifest();
    assert!(join.is_join());
    assert_eq!(join.id(), &id("0005_sync"));
    assert_eq!(
        join.parents(),
        [id("0005_sync-arm-1"), id("0005_sync-arm-2")]
    );
    assert_eq!(join.target_state(), &workspace);
    assert!(merge.opaque_transplants().is_empty());

    // One conflict and one structural case are reported, nothing dropped.
    let outcomes = merge
        .report()
        .entries()
        .iter()
        .map(|entry| entry.outcome().clone())
        .collect::<Vec<_>>();
    assert!(outcomes.contains(&SchemaMergeOutcome::Conflict(SchemaConflictKind::AddAdd)));
    assert!(outcomes.iter().any(|outcome| matches!(
        outcome,
        SchemaMergeOutcome::Structural {
            side: SchemaMergeSide::Theirs,
            ..
        }
    )));
}

#[test]
fn the_merged_history_is_discovered_and_each_head_applies_its_own_arm() {
    let history = diverged();
    let merge = history.merge(MERGED, &[KEEP_NAME]).unwrap();
    let directory = tempfile::tempdir().unwrap();
    for manifest in history
        .0
        .iter()
        .chain(merge.arms().iter().map(|arm| arm.manifest()))
        .chain([merge.join().manifest()])
    {
        fs::write(
            directory.path().join(format!(
                "{}.tbmigration.json",
                manifest.id().name().as_str()
            )),
            encode_verified_manifest(manifest).unwrap(),
        )
        .unwrap();
    }
    let graph = discover_verified_migration_chain(directory.path(), &schema(""), &context())
        .expect("arms and join re-verify from their exact sources");
    assert_eq!(graph.heads(), [id("0005_sync")]);
    for generated in merge.arms() {
        let written = generated.manifest();
        let read = graph.manifest(written.id()).unwrap();
        assert_eq!(provenance(read), provenance(written));
        assert_eq!(
            encode_verified_manifest(read).unwrap(),
            encode_verified_manifest(written).unwrap()
        );
    }
    let target = BTreeSet::from([id("0005_sync")]);
    for (head, arm) in [
        ("0002_company", "0005_sync-arm-1"),
        ("0004_drop-name", "0005_sync-arm-2"),
    ] {
        let applied = graph
            .plan_apply(&BTreeSet::new(), &BTreeSet::from([id(head)]))
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(
            graph.plan_apply(&applied, &target).unwrap(),
            [id(arm), id("0005_sync")]
        );
    }

    // The join preview is the comment preview, re-rendered from history
    // alone: the template is pinned, and no merge report is stored.
    let preview = render_join_preview(&graph, &id("0005_sync")).unwrap();
    assert_eq!(preview, merge.join_preview());
    assert_eq!(
        preview,
        "-- join example/0005_sync: no steps; a database applies one parent, then the join\n\
         -- base: example/0001_initial\n\
         -- ours: example/0002_company\n\
         -- theirs: example/0004_drop-name\n\
         -- arm example/0005_sync-arm-1 brings example/0002_company to the merged schema\n\
         -- arm example/0005_sync-arm-2 brings example/0004_drop-name to the merged schema\n"
    );
    // The report stays with `migration merge`.
    let report = merge.report().to_string();
    for expected in [
        "conflict add_add: ",
        "structural theirs (",
        "accepted undecided theirs (schema_delta_missing_dependency): value name",
    ] {
        assert!(report.contains(expected), "{expected}\n{report}");
    }

    // Try to split a generated assertion group, then try recording the donor's
    // schema instead of the receiver's. Discovery must reject both files.
    let arm = merge.arms()[1].manifest();
    let path = directory
        .path()
        .join(format!("{}.tbmigration.json", arm.id().name()));
    let bytes = encode_verified_manifest(arm).unwrap();
    let mut split: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    split["arm_provenance"]["segments"][0]["end"] = serde_json::json!(1);
    let mut wrong_state: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let donor = graph.manifest(&id("0002_company")).unwrap();
    wrong_state["arm_provenance"]["segments"][0]["state_after"] =
        serde_json::json!(ArmBoundaryState::from(donor.target_state()));
    for (wire, refusal) in [
        (split, "migration_manifest_arm_boundary"),
        (wrong_state, "migration_manifest_arm_boundary_state"),
    ] {
        fs::write(&path, serde_json::to_vec(&wire).unwrap()).unwrap();
        let error = discover_verified_migration_chain(directory.path(), &schema(""), &context())
            .unwrap_err();
        assert_eq!(code(&error), refusal);
    }
}

#[test]
fn a_workspace_that_kept_one_side_is_refused_with_its_dropped_changes() {
    let history = diverged();
    let Err(MigrationMergeError::Refused(report)) = history.merge(OURS, &[]) else {
        panic!("keeping only ours drops theirs");
    };
    let dropped = report
        .entries()
        .iter()
        .filter(|entry| entry.outcome() == &SchemaMergeOutcome::Dropped(SchemaMergeSide::Theirs))
        .count();
    assert!(dropped > 0);
    // The report's canonical JSON: one object per entry, tagged values.
    let json: serde_json::Value =
        serde_json::from_slice(&report.canonical_json().unwrap()).unwrap();
    let entry = json
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| {
            entry["key"] == serde_json::json!({"kind": "declaration", "value": "full-name"})
        })
        .expect("the dropped full-name declaration");
    assert_eq!(
        entry["outcome"],
        serde_json::json!({"kind": "dropped", "value": "theirs"})
    );
    assert_eq!(entry["base"], serde_json::Value::Null);
    assert_eq!(entry["workspace"], serde_json::Value::Null);
    assert_eq!(entry["theirs"]["kind"], "fact");
    assert_eq!(entry["theirs"]["value"]["kind"], "type");
    assert_eq!(
        code(&MigrationMergeError::Refused(report).diagnostic()),
        "migration_merge_dropped_change"
    );
}

#[test]
fn a_head_already_at_the_merged_schema_gets_no_arm_unless_the_other_side_has_data() {
    let mut history = History::default();
    let base = history.make(None, "initial", "entity person;");
    history.make(Some(&base), "a", "entity person; entity company;");
    history.make(
        Some(&base),
        "b",
        "entity person; entity company; entity team;",
    );
    let merge = history
        .merge("entity person; entity company; entity team;", &[])
        .unwrap();
    let [arm] = merge.arms() else {
        panic!("only head a needs work");
    };
    assert_eq!(arm.manifest().parents(), [id("0002_a")]);
    assert_eq!(
        provenance(arm.manifest()).step_sources,
        [copied("schema-delta", "0002_b", "schema-delta")]
    );
    assert_eq!(
        merge.join().manifest().parents(),
        [id("0002_b"), id("0003_sync-arm-1")]
    );
    assert!(
        merge
            .join_preview()
            .contains("-- head example/0002_b is already at the merged schema\n")
    );

    // The other side's data step must still run on databases at head a.
    let mut history = History::default();
    let base = history.make(None, "initial", "entity person;");
    history.make(Some(&base), "a", "entity person; entity company;");
    let (plan, _) = insert_plan(&history.target(&base), "person");
    let data = generate_data_migration(
        &history.branch(Some(&base)),
        &MigrationGenerationRequest {
            app_label: "example",
            base_name: "seed",
            genesis_source: &schema(""),
            desired: &schema("entity person;"),
            context: &context(),
        },
        &[
            DataStep::new(
                MigrationStepId::new("plan").unwrap(),
                DataProgram::Plan {
                    plan: Box::new(plan),
                },
                None,
            )
            .unwrap(),
            DataStep::new(
                MigrationStepId::new("raw").unwrap(),
                DataProgram::Typeql {
                    text: "insert $p isa person;".to_owned(),
                },
                None,
            )
            .unwrap(),
        ],
    )
    .unwrap();
    history.push(data.manifest().clone());
    let merge = history
        .merge("entity person; entity company;", &[])
        .unwrap();
    let [arm1, arm2] = merge.arms() else {
        panic!("head a is at the merged schema, but must run the seed");
    };
    let arm1 = arm1.manifest();
    assert_eq!(arm1.parents(), [id("0002_a")]);
    assert_eq!(step_ids(arm1), ["t0-plan", "t0-raw"]);
    assert_eq!(
        provenance(arm1).step_sources,
        [
            copied("plan", "0002_seed", "plan"),
            copied("raw", "0002_seed", "raw")
        ]
    );
    assert_eq!(
        provenance(arm1).segments,
        [segment("0002_seed", 2, arm1.source_state().into())]
    );
    assert_eq!(arm1.safety(), SafetyClass::Opaque);
    // The query plan is re-bound to the arm's schema; TypeQL is copied.
    let DataProgram::Plan { plan } = arm1.steps()[0].as_data().unwrap().forward() else {
        panic!("a plan program stays a plan program");
    };
    assert_eq!(
        plan.managed_semantics(),
        arm1.source_state().managed_semantic_schema()
    );
    assert_eq!(
        merge.opaque_transplants(),
        [(
            id("0003_sync-arm-1"),
            MigrationStepId::new("t0-raw").unwrap()
        )]
    );
    assert_eq!(step_ids(arm2.manifest()), ["t0-schema-delta"]);
}

#[test]
fn heads_are_selected_or_refused_by_count_and_membership() {
    let mut history = History::default();
    let base = history.make(None, "initial", "entity person;");
    let single = history.graph();
    let error = select_merge_heads(&single, None).unwrap_err();
    assert_eq!(code(&error), "migration_merge_not_divergent");

    for (name, target) in [
        ("a", "entity person; entity a;"),
        ("b", "entity person; entity b;"),
        ("c", "entity person; entity c;"),
    ] {
        history.make(Some(&base), name, target);
    }
    let graph = history.graph();
    let error = select_merge_heads(&graph, None).unwrap_err();
    assert_eq!(code(&error), "migration_merge_heads_required");
    assert!(matches!(
        error.details().get("heads"),
        Some(DiagnosticDetailValue::TextList(heads)) if heads.len() == 3
    ));
    assert_eq!(
        select_merge_heads(&graph, Some(&[id("0002_c"), id("0002_a")])).unwrap(),
        [id("0002_a"), id("0002_c")]
    );
    for (pair, expected) in [
        (
            [id("0002_a"), id("0002_a")],
            "migration_merge_heads_required",
        ),
        (
            [id("0001_initial"), id("0002_a")],
            "migration_merge_heads_required",
        ),
        (
            [id("0009_absent"), id("0002_a")],
            "migration_merge_unknown_head",
        ),
    ] {
        assert_eq!(
            code(&select_merge_heads(&graph, Some(&pair)).unwrap_err()),
            expected
        );
    }
}

#[test]
fn the_two_head_refusal_names_the_heads_and_the_commands_that_join_them() {
    let mut history = History::default();
    let base = history.make(None, "initial", "entity person;");
    history.make(Some(&base), "a", "entity person; entity a;");
    history.make(Some(&base), "b", "entity person; entity b;");
    let error = history.graph().default_head().unwrap_err();
    assert_eq!(code(&error), "migration_history_ambiguous_default_head");
    assert!(matches!(
        error.details().get("heads"),
        Some(DiagnosticDetailValue::TextList(heads))
            if heads == &["example/0002_a".to_owned(), "example/0002_b".to_owned()]
    ));
    let Some(DiagnosticDetailValue::Text(hint)) = error.details().get("hint") else {
        panic!("the refusal carries a hint");
    };
    assert!(hint.contains("migration merge --name <name>"), "{hint}");
    assert!(hint.contains("migration rebase --onto <head>"), "{hint}");
}

/// A plan program inserting one entity of the given type, bound to `schema`.
fn insert_plan(schema: &DeclaredSchema, entity: &str) -> (QueryPlan, BindingId) {
    let binding = BindingId::new(0).unwrap();
    let plan = QueryPlan::new(
        PlanSpec {
            bindings: vec![AssertionBinding::new(
                binding,
                QueryVariable::new(entity).unwrap(),
            )],
            inputs: vec![],
            given_rows: None,
            operation: Operation::Write {
                returns: WriteReturns::Matched,
            },
            pipeline: vec![Stage::Insert {
                things: vec![InsertThing {
                    binding,
                    type_id: TypeId::new(TypeKind::Entity, entity).unwrap(),
                    fields: vec![],
                    players: vec![],
                }],
            }],
            output: QueryOutput::Rows { columns: vec![] },
            managed_semantics: managed_schema_state(schema, &context())
                .unwrap()
                .managed_semantic_schema()
                .clone(),
            functions: vec![],
        },
        schema,
    )
    .unwrap();
    (plan, binding)
}

#[test]
fn a_second_merge_transplants_only_the_other_side_of_an_earlier_join() {
    // base -> a (email) and b (company) -> seed (TypeQL); the first merge
    // joins a and seed; then c follows the join and d follows seed.
    const JOINED: &str = "entity person, owns email; attribute email, value string; \
                          entity company;";
    let mut history = History::default();
    let base = history.make(None, "initial", "entity person;");
    history.make(
        Some(&base),
        "a",
        "entity person, owns email; attribute email, value string;",
    );
    let b = history.make(Some(&base), "b", "entity person; entity company;");
    let seed = generate_data_migration(
        &history.branch(Some(&b)),
        &MigrationGenerationRequest {
            app_label: "example",
            base_name: "seed",
            genesis_source: &schema(""),
            desired: &schema("entity person; entity company;"),
            context: &context(),
        },
        &[DataStep::new(
            MigrationStepId::new("raw").unwrap(),
            DataProgram::Typeql {
                text: "insert $c isa company;".to_owned(),
            },
            None,
        )
        .unwrap()],
    )
    .unwrap();
    let seed = history.push(seed.manifest().clone());
    let first = history.merge(JOINED, &[]).unwrap();
    for arm in first.arms() {
        history.push(arm.manifest().clone());
    }
    let join = history.push(first.join().manifest().clone());
    assert_eq!(join, "0004_sync");
    history.make(Some(&join), "c", &format!("{JOINED} entity x;"));
    history.make(Some(&seed), "d", "entity person; entity company; entity y;");

    let second = history
        .merge(&format!("{JOINED} entity x; entity y;"), &[])
        .expect("the second merge keeps both sides");
    assert_eq!(second.heads(), &[id("0004_d"), id("0005_c")]);
    assert_eq!(
        second.base(),
        &MigrationMergeBase::Migration(id("0003_seed"))
    );
    let [arm_d, arm_c] = second.arms() else {
        panic!("both heads need an arm");
    };
    // Head d already holds b's company and seed: its arm replays only the
    // first join's arm for seed (email), the join and c (x).
    let arm_d = arm_d.manifest();
    assert_eq!(arm_d.parents(), [id("0004_d")]);
    assert_eq!(step_ids(arm_d), ["t0-t0-schema-delta", "t2-schema-delta"]);
    let intermediate = arm_d.steps()[0]
        .as_schema_delta()
        .unwrap()
        .delta()
        .target()
        .into();
    assert_eq!(
        provenance(arm_d).segments,
        [
            segment("0004_sync-arm-2", 1, intermediate),
            segment("0004_sync", 1, intermediate),
            segment("0005_c", 2, arm_d.target_state().into()),
        ]
    );
    assert_eq!(
        provenance(arm_d).step_sources,
        [
            copied("t0-schema-delta", "0002_a", "schema-delta"),
            copied("schema-delta", "0005_c", "schema-delta")
        ]
    );
    assert!(arm_d.steps().iter().all(|step| step.as_data().is_none()));
    let preview =
        type_bridge_schema_migration::render_migration_preview(arm_d, &context()).unwrap();
    assert!(!preview.contains("undefine"), "{preview}");
    assert!(!preview.contains("insert"), "{preview}");
    assert_eq!(step_ids(arm_c.manifest()), ["t0-schema-delta"]);
    assert!(second.opaque_transplants().is_empty());
}

const COMPANY: &str = "entity person; entity company;";
const COMPANY_TEAM: &str = "entity person; entity company; entity team;";
const COMPANY_TEAM_SITE: &str = "entity person; entity company; entity team; entity site;";

/// A and B independently add company; B then seeds it. Their merge adds team
/// in the final resolution. A second branch forks from A and needs both steps.
fn nested_seed_history() -> History {
    let mut history = History::default();
    let base = history.make(None, "initial", "entity person;");
    let a = history.make(Some(&base), "a", COMPANY);
    let b = history.make(Some(&base), "b", COMPANY);
    let seed = generate_data_migration(
        &history.branch(Some(&b)),
        &MigrationGenerationRequest {
            app_label: "example",
            base_name: "seed",
            genesis_source: &schema(""),
            desired: &schema(COMPANY),
            context: &context(),
        },
        &[DataStep::new(
            MigrationStepId::new("seed").unwrap(),
            DataProgram::Typeql {
                text: "insert $c isa company;".to_owned(),
            },
            None,
        )
        .unwrap()],
    )
    .unwrap();
    history.push(seed.manifest().clone());
    let first = history.merge(COMPANY_TEAM, &[]).unwrap();
    for arm in first.arms() {
        history.push(arm.manifest().clone());
    }
    history.push(first.join().manifest().clone());
    history.make(
        Some(&a),
        "site",
        "entity person; entity company; entity site;",
    );
    history
}

#[test]
fn nested_arm_keeps_the_seeds_ordinary_origin_and_reauthors_the_inner_resolution() {
    let mut history = nested_seed_history();
    let graph = history.graph();
    let inner = graph.manifest(&id("0004_sync-arm-1")).unwrap();
    let company = inner.source_state().into();
    assert_eq!(
        provenance(inner).segments,
        [
            segment("0002_b", 0, company),
            segment("0003_seed", 1, company)
        ]
    );
    let resolution = ArmStepSource::Derived {
        derived: ArmDerivedStep::Resolution,
    };
    assert_eq!(
        provenance(inner).step_sources,
        [copied("seed", "0003_seed", "seed"), resolution.clone()]
    );
    let merged = history.merge(COMPANY_TEAM_SITE, &[]).unwrap();
    let outer = merged.arms()[0].manifest();
    assert_eq!(outer.parents(), [id("0003_site")]);
    assert_eq!(step_ids(outer), ["t0-t1-seed", "t0-resolve-schema-delta"]);
    assert_eq!(
        provenance(outer).step_sources,
        [copied("t1-seed", "0003_seed", "seed"), resolution]
    );
    let reached = outer.target_state().into();
    assert_eq!(
        provenance(outer).segments,
        [
            segment("0004_sync-arm-1", 2, reached),
            segment("0004_sync", 2, reached)
        ]
    );
    // Independently merge the same heads again. Proving the outer arm now
    // reads its copied copy and must recognize the seed on every old entry.
    let sibling = join_pair(
        &mut history,
        "0003_site",
        "0004_sync",
        "other",
        COMPANY_TEAM_SITE,
    );
    for arm in merged.arms() {
        history.push(arm.manifest().clone());
    }
    let head = history.push(merged.join().manifest().clone());
    let final_merge = pair(&history, &head, &sibling, "z", COMPANY_TEAM_SITE, &[]).unwrap();
    assert_routes(
        &history,
        &final_merge,
        [false, false],
        &[("0003_seed", "seed")],
    );
}

#[test]
fn nesting_a_v1_arm_carries_the_ordinary_seed() {
    let mut h = nested_seed_history();
    let m =
        h.0.iter_mut()
            .find(|m| m.id() == &id("0004_sync-arm-1"))
            .unwrap();
    *m = as_v1(m, m.steps().to_vec());
    let merge = h.merge(COMPANY_TEAM_SITE, &[]).unwrap();
    let outer = merge.arms()[0].manifest();
    assert_eq!(step_ids(outer), ["t0-t1-seed", "t0-resolve-schema-delta"]);
    assert_eq!(
        provenance(outer).step_sources[0],
        copied("t1-seed", "0003_seed", "seed")
    );
}

fn as_v1(
    m: &VerifiedSchemaMigrationManifest,
    steps: Vec<MigrationStep>,
) -> VerifiedSchemaMigrationManifest {
    build_verified_manifest(
        SchemaMigrationDraft::new(m.id().clone(), m.parents().to_vec(), steps).unwrap(),
        (m.source_schema(), &context()),
    )
    .unwrap()
}

#[test]
fn a_rebase_replays_each_branch_migration_onto_the_other_head() {
    let history = diverged();
    let none = BTreeSet::new();
    let rebase = history
        .rebase("0002_company", MERGED, &[("local", &none)], &[KEEP_NAME])
        .expect("the merged workspace keeps both sides");
    assert_eq!(rebase.branch(), &id("0004_drop-name"));
    assert_eq!(
        rebase.base(),
        &MigrationMergeBase::Migration(id("0001_initial"))
    );
    assert_eq!(
        rebase.removed(),
        [
            id("0002_full-name"),
            id("0003_copy-name"),
            id("0004_drop-name")
        ]
    );
    // New ordinals after the whole history; base names and step ids kept.
    let rebased = rebase
        .migrations()
        .iter()
        .map(|rebased| {
            let manifest = rebased.migration().manifest();
            assert_eq!(manifest.format(), &MigrationFormat::V1);
            assert!(manifest.arm_provenance().is_none());
            (
                manifest.id().name().as_str().to_owned(),
                manifest.parents()[0].name().as_str().to_owned(),
                rebased.replaces().name().as_str().to_owned(),
                step_ids(manifest).last().cloned().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let row = |name: &str, parent: &str, replaces: &str, last: &str| {
        (
            name.to_owned(),
            parent.to_owned(),
            replaces.to_owned(),
            last.to_owned(),
        )
    };
    assert_eq!(
        rebased,
        [
            row(
                "0005_full-name",
                "0002_company",
                "0002_full-name",
                "schema-delta"
            ),
            row(
                "0006_copy-name",
                "0005_full-name",
                "0003_copy-name",
                "backfill"
            ),
            row(
                "0007_drop-name",
                "0006_copy-name",
                "0004_drop-name",
                "schema-delta"
            ),
        ]
    );
    assert!(rebase.skipped().is_empty());
    assert!(rebase.reaches_workspace());
    let workspace = managed_schema_state(&schema(MERGED), &context()).unwrap();
    assert_eq!(
        rebase.migrations()[2].migration().manifest().target_state(),
        &workspace
    );

    // The rebased directory is discovered with one head.
    let directory = tempfile::tempdir().unwrap();
    for manifest in history
        .0
        .iter()
        .filter(|manifest| !rebase.removed().contains(manifest.id()))
        .chain(
            rebase
                .migrations()
                .iter()
                .map(|rebased| rebased.migration().manifest()),
        )
    {
        fs::write(
            directory.path().join(format!(
                "{}.tbmigration.json",
                manifest.id().name().as_str()
            )),
            encode_verified_manifest(manifest).unwrap(),
        )
        .unwrap();
    }
    let graph = discover_verified_migration_chain(directory.path(), &schema(""), &context())
        .expect("the rebased history re-verifies");
    assert_eq!(graph.heads(), [id("0007_drop-name")]);
}

#[test]
fn a_rebase_is_refused_while_an_environment_holds_the_branch() {
    let history = diverged();
    let none = BTreeSet::new();
    let local = BTreeSet::from([id("0001_initial"), id("0002_full-name")]);
    let Err(MigrationMergeError::Contract(error)) = history.rebase(
        "0002_company",
        MERGED,
        &[("a", &none), ("local", &local)],
        &[KEEP_NAME],
    ) else {
        panic!("the local database holds the branch");
    };
    assert_eq!(code(&error), "migration_rebase_branch_applied");
    assert_eq!(
        error.details().get("environment"),
        Some(&DiagnosticDetailValue::Text("local".to_owned()))
    );
    assert_eq!(
        error.details().get("migrations"),
        Some(&DiagnosticDetailValue::TextList(vec![
            "example/0002_full-name".to_owned()
        ]))
    );
    // A workspace that kept only the other side drops the branch's changes.
    assert!(matches!(
        history.rebase("0002_company", OURS, &[("local", &none)], &[]),
        Err(MigrationMergeError::Refused(_))
    ));
}

#[test]
fn a_branch_migration_the_other_head_already_made_is_skipped() {
    let mut history = History::default();
    let base = history.make(None, "initial", "entity person;");
    history.make(Some(&base), "a", "entity person; entity company;");
    let b = history.make(Some(&base), "b", "entity person; entity company;");
    history.make(Some(&b), "c", "entity person; entity company; entity team;");
    let rebase = history
        .rebase(
            "0002_a",
            "entity person; entity company; entity team;",
            &[],
            &[],
        )
        .unwrap();
    assert_eq!(rebase.skipped(), [id("0002_b")]);
    let [rebased] = rebase.migrations() else {
        panic!("only c replays a change");
    };
    assert_eq!(rebased.migration().manifest().id(), &id("0004_c"));
    assert_eq!(rebased.migration().manifest().parents(), [id("0002_a")]);
}

#[test]
fn rebase_heads_are_selected_and_branches_must_be_linear() {
    let history = diverged();
    let graph = history.graph();
    assert_eq!(
        select_rebase_branch(&graph, &id("0002_company"), None).unwrap(),
        id("0004_drop-name")
    );
    for (onto, branch, expected) in [
        ("0001_initial", None, "migration_rebase_heads_required"),
        ("0009_absent", None, "migration_rebase_unknown_migration"),
        (
            "0002_company",
            Some("0002_company"),
            "migration_rebase_heads_required",
        ),
        (
            "0002_company",
            Some("0003_copy-name"),
            "migration_rebase_heads_required",
        ),
    ] {
        let branch = branch.map(id);
        assert_eq!(
            code(&select_rebase_branch(&graph, &id(onto), branch.as_ref()).unwrap_err()),
            expected
        );
    }

    // A branch that holds a join is not a chain.
    let merge = history.merge(MERGED, &[KEEP_NAME]).unwrap();
    let mut joined = History(history.0.clone());
    for arm in merge.arms() {
        joined.push(arm.manifest().clone());
    }
    joined.push(merge.join().manifest().clone());
    let tip = joined.make(Some("0005_sync"), "tip", &format!("{MERGED} entity tip;"));
    let other = joined.make(
        Some("0001_initial"),
        "other",
        &format!("{BASE} entity other;"),
    );
    let graph = joined.graph();
    let error = generate_rebase(
        &graph,
        &MigrationRebaseRequest {
            app_label: "example",
            onto: &id(&other),
            branch: &id(&tip),
            environments: &[],
            genesis_source: &schema(""),
            desired: &schema(MERGED),
            accepted_drops: &BTreeSet::new(),
            context: &context(),
        },
    );
    let Err(MigrationMergeError::Contract(error)) = error else {
        panic!("a joined branch is refused");
    };
    assert_eq!(code(&error), "migration_rebase_nonlinear_branch");
}

/// Enumerate physical prefixes independently of the planner. A database
/// takes exactly one parent at each join, including joins nested in a parent.
fn entries_to(graph: &MigrationHistoryGraph, head: &MigrationId) -> Vec<Vec<MigrationId>> {
    let parents = graph.manifest(head).unwrap().parents();
    let mut paths = if parents.is_empty() {
        vec![vec![]]
    } else {
        parents
            .iter()
            .flat_map(|parent| entries_to(graph, parent))
            .collect()
    };
    for path in &mut paths {
        path.push(head.clone());
    }
    paths
}

/// Check every entry, the deterministic fresh entry, and removal of just the
/// new manifests. The expected effects come from the authored branch fixtures.
fn assert_routes(
    history: &History,
    merged: &GeneratedMerge,
    needs_arm: [bool; 2],
    expected: &[(&str, &str)],
) {
    assert_routes_with_legacy_arms(history, merged, needs_arm, expected, &[]);
}

/// The fixture identifies the ordinary donor of each old single-donor arm.
/// This counts legacy copies independently of the merge implementation.
fn assert_routes_with_legacy_arms(
    history: &History,
    merged: &GeneratedMerge,
    needs_arm: [bool; 2],
    expected: &[(&str, &str)],
    legacy_arms: &[(&str, &str)],
) {
    let join = merged.join().manifest();
    let graph = MigrationHistoryGraph::from_verified(
        history
            .0
            .iter()
            .cloned()
            .chain(merged.arms().iter().map(|a| a.manifest().clone()))
            .chain([join.clone()]),
    )
    .unwrap();
    let target = BTreeSet::from([join.id().clone()]);
    let expected_effects = expected
        .iter()
        .map(|(m, s)| (id(m), MigrationStepId::new(*s).unwrap()))
        .collect::<BTreeSet<_>>();
    let check_effects = |path: &[MigrationId]| {
        let mut seen = BTreeSet::new();
        let mut ordered = BTreeMap::<_, Vec<_>>::new();
        for m in path.iter().map(|id| graph.manifest(id).unwrap()) {
            for (i, s) in m
                .steps()
                .iter()
                .enumerate()
                .filter(|(_, s)| s.as_data().is_some() || s.as_backfill().is_some())
            {
                let origin = if let Some((_, donor)) = legacy_arms
                    .iter()
                    .find(|(arm, _)| *arm == m.id().name().as_str())
                {
                    assert_eq!(*m.format(), MigrationFormat::V1);
                    (
                        id(donor),
                        MigrationStepId::new(s.id().as_str().strip_prefix("t0-").unwrap()).unwrap(),
                    )
                } else if let Some(records) = m.arm_provenance() {
                    let ArmStepSource::Copied { origin, .. } = &records.step_sources[i] else {
                        panic!("effect needs an origin")
                    };
                    (origin.migration_id.clone(), origin.step_id.clone())
                } else {
                    (m.id().clone(), s.id().clone())
                };
                ordered
                    .entry(origin.0.clone())
                    .or_default()
                    .push(origin.1.clone());
                assert!(
                    seen.insert(origin.clone()),
                    "duplicate {origin:?} on {path:?}"
                );
            }
        }
        assert_eq!(seen, expected_effects, "effects on {path:?}");
        for (author, sequence) in ordered {
            let authored = graph
                .manifest(&author)
                .unwrap()
                .steps()
                .iter()
                .filter(|s| s.as_data().is_some() || s.as_backfill().is_some())
                .map(MigrationStep::id);
            assert!(
                authored.eq(&sequence),
                "effect order of {author:?} on {path:?}"
            );
        }
    };
    let ctx = context();
    let binding = SchemaLoweringBinding::for_context(&ctx).unwrap();
    let preview = |applied: &BTreeSet<MigrationId>, expected_ids: &[MigrationId]| {
        let plan = build_verified_migration_apply_preview(
            &graph,
            applied,
            &MigrationApplyTarget::Explicit(target.clone()),
            &ctx,
            &binding,
        )
        .unwrap();
        assert_eq!(plan.target_state(), Some(join.target_state()));
        assert!(
            plan.migrations()
                .iter()
                .map(|m| m.manifest().id())
                .eq(expected_ids)
        );
    };
    let mut expected_parents = vec![];
    for (i, head) in merged.heads().iter().enumerate() {
        let arm = id(&format!("{}-arm-{}", join.id().name().as_str(), i + 1));
        expected_parents.push(if needs_arm[i] { &arm } else { head }.clone());
        let tail: Vec<_> = needs_arm[i]
            .then_some(arm)
            .into_iter()
            .chain([join.id().clone()])
            .collect();
        for mut path in entries_to(&graph, head) {
            let applied = path.iter().cloned().collect();
            assert_eq!(graph.plan_apply(&applied, &target).unwrap(), tail);
            preview(&applied, &tail);
            path.extend_from_slice(&tail);
            check_effects(&path);
            let mut complete = path.into_iter().collect();
            let undo = graph
                .plan_rollback(&complete, &tail.iter().cloned().collect())
                .unwrap();
            assert!(undo.iter().eq(tail.iter().rev()));
            let rollback = build_verified_migration_rollback_preview(
                &graph,
                &complete,
                &tail.iter().cloned().collect(),
                &ctx,
                &binding,
            );
            if tail
                .iter()
                .any(|id| !graph.manifest(id).unwrap().reversible())
            {
                let Err(type_bridge_schema_migration::MigrationApplyPlanError::Contract(d)) =
                    rollback
                else {
                    panic!("a manifest without its reverse must refuse rollback");
                };
                assert_eq!(code(&d), "migration_rollback_irreversible");
            } else {
                let rollback = rollback.unwrap();
                assert_eq!(
                    rollback.target_state(),
                    graph.manifest(head).unwrap().target_state()
                );
                assert!(rollback.remaining_applied().iter().eq(&applied));
                assert!(
                    rollback
                        .rollbacks()
                        .iter()
                        .map(|m| m.manifest().id())
                        .eq(&undo)
                );
            }
            for m in undo {
                complete.remove(&m);
            }
            assert_eq!(complete, applied);
        }
    }
    expected_parents.sort();
    assert_eq!(join.parents(), expected_parents);
    let fresh = graph.plan_apply(&BTreeSet::new(), &target).unwrap();
    assert_eq!(fresh, entries_to(&graph, join.id())[0]);
    preview(&BTreeSet::new(), &fresh);
    check_effects(&fresh);
}

#[test]
fn joining_two_merges_of_equal_branch_tips_succeeds() {
    let mut history = History::default();
    let base = history.make(None, "base", "entity person;");
    history.make(Some(&base), "left", COMPANY);
    history.make(Some(&base), "right", COMPANY);
    let workspace = "entity person; entity company; entity unit;";
    push_independent_merges(&mut history, workspace, 2);
    let merged = history.merge(workspace, &[]).unwrap();
    assert_routes(&history, &merged, [false, false], &[]);
    assert_eq!(
        code(&history.merge(COMPANY, &[]).unwrap_err().diagnostic()),
        "migration_merge_dropped_change"
    );
}

fn push_independent_merges(history: &mut History, merged: &str, expected_arms: usize) {
    let graph = history.graph();
    let heads = select_merge_heads(&graph, None).unwrap();
    for name in ["p", "q"] {
        let merge = generate_merge_migration(
            &graph,
            &MigrationMergeRequest {
                app_label: "example",
                base_name: name,
                heads: &heads,
                genesis_source: &schema(""),
                desired: &schema(merged),
                accepted_drops: &BTreeSet::new(),
                context: &context(),
            },
        )
        .unwrap();
        assert_eq!(merge.arms().len(), expected_arms);
        for arm in merge.arms() {
            assert_eq!(arm.manifest().format(), &MigrationFormat::V3);
            history.push(arm.manifest().clone());
        }
        history.push(merge.join().manifest().clone());
    }
}

fn common_seed_joins() -> History {
    let mut history = History::default();
    let g = history.make(None, "g", "entity person;");
    let tip = "entity person; entity company;";
    let a = history.make(Some(&g), "a", tip);
    history.make(Some(&g), "b", tip);
    let seed = generate_data_migration(
        &history.branch(Some(&a)),
        &MigrationGenerationRequest {
            app_label: "example",
            base_name: "a-seed",
            genesis_source: &schema(""),
            desired: &schema(tip),
            context: &context(),
        },
        &[DataStep::new(
            MigrationStepId::new("seed").unwrap(),
            DataProgram::Typeql {
                text: "insert $p isa person;".to_owned(),
            },
            None,
        )
        .unwrap()],
    )
    .unwrap();
    history.push(seed.manifest().clone());
    push_independent_merges(&mut history, tip, 1);

    history
}

#[test]
fn merging_two_joins_with_a_common_seed_needs_no_new_copy() {
    let history = common_seed_joins();
    let merged = history.merge(COMPANY, &[]).unwrap();
    assert_routes(
        &history,
        &merged,
        [false, false],
        &[("0003_a-seed", "seed")],
    );
}

#[test]
fn merging_two_joins_with_a_common_backfill_needs_no_new_copy() {
    let mut history = History::default();
    let base = history.make(None, "initial", BASE);
    let a = history.make(Some(&base), "a", EXPAND);
    history.make(Some(&base), "b", EXPAND);
    copy_name_backfill(&mut history, &a);
    push_independent_merges(&mut history, EXPAND, 1);

    let merged = history.merge(EXPAND, &[]).unwrap();
    assert_routes(
        &history,
        &merged,
        [false, false],
        &[("0003_copy-name", "backfill")],
    );
}

#[test]
fn joining_independent_company_and_team_merges_uses_the_combined_base() {
    let mut history = History::default();
    let g = history.make(None, "g", "entity person;");
    history.make(Some(&g), "a", "entity person; entity company;");
    history.make(Some(&g), "b", "entity person; entity team;");
    let workspace = "entity person; entity company; entity team;";
    push_independent_merges(&mut history, workspace, 2);
    let graph = history.graph();
    let heads = select_merge_heads(&graph, None).unwrap();
    assert_eq!(
        code(&graph.merge_base(&heads[0], &heads[1]).unwrap_err()),
        "migration_merge_ambiguous_base"
    );
    let merged = history.merge(workspace, &[]).unwrap();
    assert_eq!(
        merged.base(),
        &MigrationMergeBase::Combined([id("0002_a"), id("0002_b")])
    );
    assert_routes(&history, &merged, [false, false], &[]);
    assert_eq!(
        code(&history.merge(COMPANY, &[]).unwrap_err().diagnostic()),
        "migration_merge_dropped_change"
    );
    let accepted = history.merge(COMPANY, &["declaration team"]).unwrap();
    let accepted_entries = accepted
        .report()
        .entries()
        .iter()
        .filter(|e| matches!(e.outcome(), SchemaMergeOutcome::Accepted(_)))
        .count();
    assert_eq!(accepted_entries, 2);
    assert!(accepted.migration_report().blocking_keys().is_empty());
    assert_routes(&history, &accepted, [true, true], &[]);
}

/// Give each ordinary branch a distinguishable data program and backfill
/// destination, with deliberately repeated local step IDs.
fn fixture_schema(entities: &str) -> String {
    let fields = ["alpha", "beta", "gamma", "delta"];
    let mut s = String::from("entity person, owns person-id @key, owns name");
    for field in fields {
        s.push_str(&format!(", owns copy-{field}"));
    }
    s.push_str("; attribute person-id, value string; attribute name, value string;");
    for field in fields {
        s.push_str(&format!(" attribute copy-{field}, value string;"));
    }
    for entity in entities.split_whitespace() {
        s.push_str(&format!(" entity {entity};"));
    }
    s
}

fn branch_effects(
    h: &mut History,
    parent: &str,
    name: &str,
    entities: &str,
    field: &str,
) -> String {
    let new = h.make(Some(parent), name, &fixture_schema(entities));
    let schema_change = h.0.pop().unwrap();
    let plan = AttributeBackfillPlan::new(
        TypeId::new(TypeKind::Entity, "person").unwrap(),
        AttributeId::new("name").unwrap(),
        AttributeId::new(format!("copy-{field}")).unwrap(),
        TypeMatchMode::Isa,
        BackfillPartition::new(128, AttributeId::new("person-id").unwrap()).unwrap(),
        schema_change
            .target_state()
            .managed_semantic_schema()
            .clone(),
        Some(BackfillReverseProgram::RemoveEqualCopiedDestination),
    )
    .unwrap();
    let mut steps = schema_change.steps().to_vec();
    steps.push(MigrationStep::Data(
        DataStep::new(
            MigrationStepId::new("seed").unwrap(),
            DataProgram::Typeql {
                text: format!(
                    "insert $x isa {};",
                    entities.split_whitespace().last().unwrap()
                ),
            },
            None,
        )
        .unwrap(),
    ));
    steps.push(MigrationStep::backfill(MigrationStepId::new("fill").unwrap(), plan).unwrap());
    let draft =
        SchemaMigrationDraft::new(id(&new), schema_change.parents().to_vec(), steps).unwrap();
    h.push(build_verified_manifest(draft, (schema_change.source_schema(), &context())).unwrap())
}

/// Generate against exactly these two checkouts, independent of other joins
/// in the test history, as two developers merging locally would do.
fn pair(
    h: &History,
    a: &str,
    b: &str,
    name: &str,
    workspace: &str,
    accept: &[&str],
) -> Result<GeneratedMerge, MigrationMergeError> {
    let keep: BTreeSet<_> = [a, b]
        .iter()
        .flat_map(|s| h.branch(Some(s)).topological_order().to_vec())
        .collect();
    let graph =
        MigrationHistoryGraph::from_verified(h.0.iter().filter(|m| keep.contains(m.id())).cloned())
            .unwrap();
    generate_merge_migration(
        &graph,
        &MigrationMergeRequest {
            app_label: "example",
            base_name: name,
            heads: &[id(a), id(b)],
            genesis_source: &schema(""),
            desired: &schema(workspace),
            accepted_drops: &accept.iter().map(|s| (*s).to_owned()).collect(),
            context: &context(),
        },
    )
}

fn join_pair(h: &mut History, a: &str, b: &str, name: &str, workspace: &str) -> String {
    let merge = pair(h, a, b, name, workspace, &[]).unwrap();
    for arm in merge.arms() {
        h.push(arm.manifest().clone());
    }
    h.push(merge.join().manifest().clone())
}

fn check_branches(h: &History, merged: &GeneratedMerge, arms: [bool; 2], branches: &[&str]) {
    let effects: Vec<_> = branches
        .iter()
        .flat_map(|b| [(*b, "seed"), (*b, "fill")])
        .collect();
    assert_routes(h, merged, arms, &effects);
}

fn two_effect_branches() -> (History, String, String, String) {
    let mut h = History::default();
    let g = h.make(None, "initial", &fixture_schema(""));
    let a = branch_effects(&mut h, &g, "a", "company", "alpha");
    let b = branch_effects(&mut h, &g, "b", "team", "beta");
    (h, g, a, b)
}

#[test]
fn joins_with_one_shared_input_replay_only_the_third_branch() {
    let (mut h, g, a, b) = two_effect_branches();
    let c = branch_effects(&mut h, &g, "c", "site", "gamma");
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team office"));
    let y = join_pair(&mut h, &a, &c, "y", &fixture_schema("company site league"));
    let merged = pair(
        &h,
        &x,
        &y,
        "z",
        &fixture_schema("company team site office league"),
        &[],
    )
    .unwrap();
    check_branches(&h, &merged, [true, true], &[&a, &b, &c]);
}

#[test]
fn a_join_and_a_plain_head_replay_only_their_missing_effects() {
    let (mut h, _, a, b) = two_effect_branches();
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team office"));
    let d = branch_effects(&mut h, &b, "d", "team site", "gamma");
    let merged = pair(
        &h,
        &x,
        &d,
        "z",
        &fixture_schema("company team site office"),
        &[],
    )
    .unwrap();
    check_branches(&h, &merged, [true, true], &[&a, &b, &d]);
}

#[test]
fn different_join_resolutions_precede_the_ordinary_followups() {
    let (mut h, _, a, b) = two_effect_branches();
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team office"));
    let y = join_pair(&mut h, &a, &b, "y", &fixture_schema("company team league"));
    let p = branch_effects(&mut h, &x, "p", "company team office site", "gamma");
    let q = branch_effects(&mut h, &y, "q", "company team league club", "delta");
    let merged = pair(
        &h,
        &p,
        &q,
        "z",
        &fixture_schema("company team office site league club"),
        &[],
    )
    .unwrap();
    check_branches(&h, &merged, [true, true], &[&a, &b, &p, &q]);
    for (arm, (resolution, followup)) in merged.arms().iter().zip([(&y, &q), (&x, &p)]) {
        let segments = &provenance(arm.manifest()).segments;
        assert_eq!(
            segments.iter().map(|s| s.donor.clone()).collect::<Vec<_>>(),
            [id(resolution), id(followup)]
        );
        assert!(segments[0].end > 0);
        assert!(
            arm.manifest().steps()[..segments[0].end]
                .iter()
                .any(|s| s.as_schema_delta().is_some())
        );
    }
}

#[test]
fn partial_overlap_replays_only_b2_after_the_recorded_b_boundary() {
    let (mut h, _, a, b) = two_effect_branches();
    let b2 = branch_effects(&mut h, &b, "b2", "site team", "gamma");
    let graph = h.graph();
    let data = |name| {
        graph
            .manifest(&id(name))
            .unwrap()
            .steps()
            .iter()
            .find_map(MigrationStep::as_data)
            .unwrap()
    };
    assert_eq!(data(&b), data(&b2));
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team office"));
    let y = join_pair(
        &mut h,
        &a,
        &b2,
        "y",
        &fixture_schema("company team site league"),
    );
    let merged = pair(
        &h,
        &x,
        &y,
        "z",
        &fixture_schema("company team site office league"),
        &[],
    )
    .unwrap();
    check_branches(&h, &merged, [true, true], &[&a, &b, &b2]);
    let arm = merged
        .arms()
        .iter()
        .map(|a| a.manifest())
        .find(|arm| arm.parents() == [id(&x)])
        .unwrap();
    let segments = &provenance(arm).segments;
    assert_eq!(segments[0].donor, id(&format!("{y}-arm-1")));
    assert_eq!(segments[1].donor, id(&y));
    let sources: Vec<_> = arm
        .steps()
        .iter()
        .zip(&provenance(arm).step_sources)
        .filter_map(|(s, label)| {
            if s.as_data().is_some() || s.as_backfill().is_some() {
                let ArmStepSource::Copied { origin, .. } = label else {
                    panic!()
                };
                Some((origin.migration_id.clone(), origin.step_id.as_str()))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(sources, [(id(&b2), "seed"), (id(&b2), "fill")]);
}

#[test]
fn a_join_with_two_direct_parents_can_receive_another_joins_resolution() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person;");
    let a = h.make(Some(&g), "a", COMPANY);
    let b = h.make(Some(&g), "b", COMPANY);
    let p = join_pair(&mut h, &a, &b, "p", COMPANY);
    let y = join_pair(&mut h, &a, &b, "y", COMPANY_TEAM);
    let merged = pair(&h, &p, &y, "z", COMPANY_TEAM, &[]).unwrap();
    assert_routes(&h, &merged, [true, false], &[]);
}

#[test]
fn an_already_duplicated_seed_fails_proof_even_on_the_unpreferred_entry() {
    let mut h = common_seed_joins();
    let graph = h.graph();
    let donor = graph.manifest(&id("0004_q-arm-1")).unwrap();
    // The pre-guard generator prefixed the already copied physical seed.
    let seed = donor.steps()[0].as_data().unwrap();
    let step = DataStep::new(
        MigrationStepId::new(format!("t0-{}", seed.id().as_str())).unwrap(),
        seed.forward().clone(),
        seed.reverse().cloned(),
    )
    .unwrap();
    let extra = SchemaMigrationDraft::new(
        id("0005_bad-arm-1"),
        vec![id("0004_p")],
        vec![MigrationStep::Data(step)],
    )
    .unwrap();
    let extra = h.push(build_verified_manifest(extra, (&schema(COMPANY), &context())).unwrap());
    let join = SchemaMigrationDraft::join(id("0005_bad"), vec![id(&extra), id("0004_q")]).unwrap();
    let bad = h.push(build_verified_manifest(join, (&schema(COMPANY), &context())).unwrap());
    let sibling = h.make(Some("0004_q"), "site", COMPANY_TEAM_SITE);
    let error = pair(&h, &bad, &sibling, "z", COMPANY_TEAM_SITE, &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&error), "migration_merge_join_provenance_unverified");
    for (key, value) in [
        ("join", "example/0005_bad"),
        ("arm", "example/0005_bad-arm-1"),
        ("donor", "example/0004_q"),
        ("step", "t0-t1-seed"),
    ] {
        assert_eq!(
            error.details().get(key),
            Some(&DiagnosticDetailValue::Text(value.to_owned()))
        );
    }
}

#[test]
fn repeated_binary_and_three_way_crosses_keep_every_entry_sound() {
    let (mut h, _, a, b) = two_effect_branches();
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team office"));
    let y = join_pair(&mut h, &a, &b, "y", &fixture_schema("company team league"));
    let t = join_pair(&mut h, &a, &b, "t", &fixture_schema("company team site"));
    let u = join_pair(
        &mut h,
        &x,
        &y,
        "u",
        &fixture_schema("company team office league unit"),
    );
    let v = join_pair(
        &mut h,
        &x,
        &y,
        "v",
        &fixture_schema("company team office league club"),
    );
    let w = join_pair(
        &mut h,
        &y,
        &t,
        "w",
        &fixture_schema("company team league site hall"),
    );
    for (other, entities) in [
        (&v, "company team office league unit club"),
        (&w, "company team office league unit site hall"),
    ] {
        let workspace = fixture_schema(entities);
        let merged = pair(&h, &u, other, "z", &workspace, &[]).unwrap();
        check_branches(&h, &merged, [true, true], &[&a, &b]);
        let reversed = pair(&h, other, &u, "z", &workspace, &[]).unwrap();
        for (one, two) in merged.arms().iter().zip(reversed.arms()) {
            assert_eq!(
                encode_verified_manifest(one.manifest()).unwrap(),
                encode_verified_manifest(two.manifest()).unwrap()
            );
        }
    }
    let common = "company team office league unit club";
    let twice = join_pair(
        &mut h,
        &u,
        &v,
        "second",
        &fixture_schema(&format!("{common} shop")),
    );
    let again = join_pair(
        &mut h,
        &u,
        &v,
        "again",
        &fixture_schema(&format!("{common} mall")),
    );
    let workspace = fixture_schema(&format!("{common} shop mall"));
    let deep = pair(&h, &twice, &again, "deep", &workspace, &[]).unwrap();
    check_branches(&h, &deep, [true, true], &[&a, &b]);
    let reverse = pair(&h, &again, &twice, "deep", &workspace, &[]).unwrap();
    assert_eq!(deep.arms().len(), reverse.arms().len());
    for (one, two) in deep
        .arms()
        .iter()
        .chain([deep.join()])
        .zip(reverse.arms().iter().chain([reverse.join()]))
    {
        assert_eq!(
            encode_verified_manifest(one.manifest()).unwrap(),
            encode_verified_manifest(two.manifest()).unwrap()
        );
    }
}

#[test]
fn grouping_three_common_members_differently_refuses_the_cut() {
    let (mut h, g, a, b) = two_effect_branches();
    let c = branch_effects(&mut h, &g, "c", "site", "gamma");
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team"));
    let y = join_pair(&mut h, &b, &c, "y", &fixture_schema("team site"));
    let workspace = fixture_schema("company team site");
    let u = join_pair(&mut h, &x, &c, "u", &workspace);
    let v = join_pair(&mut h, &a, &y, "v", &workspace);
    let err = pair(&h, &u, &v, "z", &workspace, &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&err), "migration_merge_common_cut_unproven");
    assert!(err.message().contains("more than two"));
}

#[test]
fn projecting_a_join_may_not_remove_a_retained_entity_before_a_followup_restores_it() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person;");
    let a = h.make(Some(&g), "a", COMPANY);
    let b = h.make(Some(&g), "b", "entity person; entity team;");
    let x = join_pair(&mut h, &a, &b, "x", COMPANY_TEAM);
    let y = pair(
        &h,
        &a,
        &b,
        "y",
        "entity person; entity team;",
        &["declaration company"],
    )
    .unwrap();
    for arm in y.arms() {
        h.push(arm.manifest().clone());
    }
    let y = h.push(y.join().manifest().clone());
    let q = h.make(Some(&y), "restore", COMPANY_TEAM);
    let err = pair(&h, &x, &q, "z", COMPANY_TEAM, &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&err), "migration_merge_common_cut_unproven");
    assert!(err.message().contains("retained"));
}

fn card(n: u8, extra: &str) -> String {
    format!("entity person, owns name @card(0..{n}); attribute name, value string; {extra}")
}

#[test]
fn a_partial_prefix_with_the_right_effects_but_wrong_state_is_not_a_cut() {
    let mut h = History::default();
    let g = h.make(None, "g", &card(1, ""));
    let a = h.make(Some(&g), "a", &card(2, ""));
    let b = h.make(Some(&g), "b", &card(4, ""));
    let b2 = h.make(Some(&b), "b2", &card(4, "entity league;"));
    let x = join_pair(&mut h, &a, &b, "x", &card(2, ""));
    let y = join_pair(&mut h, &a, &b2, "y", &card(2, "entity league;"));
    let err = pair(&h, &x, &y, "z", &card(2, "entity league;"), &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&err), "migration_merge_common_cut_unproven");
    assert!(err.message().contains("prefix"));
}

#[test]
fn conflicting_old_choices_project_the_workspaces_third_value_on_both_entries() {
    let mut h = History::default();
    let g = h.make(None, "g", &card(1, ""));
    let a = h.make(Some(&g), "a", &card(2, "entity team;"));
    let b = h.make(Some(&g), "b", &card(4, "entity team;"));
    let x = join_pair(&mut h, &a, &b, "x", &card(2, "entity team;"));
    let y = join_pair(&mut h, &a, &b, "y", &card(4, "entity team;"));
    let desired = card(3, "entity team;");
    let merged = pair(&h, &x, &y, "z", &desired, &[]).unwrap();
    assert_routes(&h, &merged, [true, true], &[]);
    let report = serde_json::to_value(merged.migration_report()).unwrap();
    let choices = report["resolutions"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    for (choice, (join, bound)) in choices.iter().zip([(&x, "2"), (&y, "4")]) {
        assert_eq!(choice["join"], format!("example/{join}"));
        let max = |value: &serde_json::Value| {
            value
                .pointer("/value/value/value/value/max")
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(max(&choice["inputs"][0]["value"]), "2");
        assert_eq!(max(&choice["inputs"][1]["value"]), "4");
        assert_eq!(max(&choice["recorded"]), bound);
        assert_eq!(max(&choice["workspace"]), "3");
        assert_eq!(choice["overrides"], serde_json::json!([]));
    }
    for arm in merged.arms() {
        let m = arm.manifest();
        assert_eq!(
            m.target_schema().declared_identity_fingerprint(),
            schema(&desired).declared_identity_fingerprint()
        );
        assert_eq!(provenance(m).segments[0].end, m.steps().len());
    }
    let drops_team = card(3, "");
    let error = pair(&h, &x, &y, "drop-team", &drops_team, &[]).unwrap_err();
    let MigrationMergeError::Refused(report) = error else {
        panic!("expected a workspace report");
    };
    let refused = serde_json::to_value(report.refused_migration_report().unwrap()).unwrap();
    assert_eq!(
        refused["blocking_keys"],
        serde_json::json!(["declaration team"])
    );
    let accepted = pair(&h, &x, &y, "drop-team", &drops_team, &["declaration team"]).unwrap();
    assert!(accepted.migration_report().blocking_keys().is_empty());
}

#[test]
fn a_direct_entry_cannot_omit_the_other_inputs_seed() {
    let mut h = common_seed_joins();
    let join =
        SchemaMigrationDraft::join(id("0004_lost"), vec![id("0003_a-seed"), id("0002_b")]).unwrap();
    let lost = h.push(build_verified_manifest(join, (&schema(COMPANY), &context())).unwrap());
    let err = pair(&h, &lost, "0004_p", "z", COMPANY, &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&err), "migration_merge_join_provenance_unverified");
    assert!(err.message().contains("omits"));
    assert_eq!(
        err.details().get("step"),
        Some(&DiagnosticDetailValue::Text("seed".to_owned()))
    );
}

#[test]
fn a_route_with_truthful_origins_in_the_wrong_order_is_refused() {
    let (mut h, _, a, b) = two_effect_branches();
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team"));
    let m =
        h.0.iter_mut()
            .find(|m| m.id() == &id(&format!("{x}-arm-2")))
            .unwrap();
    let mut steps = m.steps().to_vec();
    let mut labels = provenance(m).clone();
    let n = steps.len();
    assert!(steps[n - 1].as_backfill().is_some() && steps[n - 2].as_data().is_some());
    steps.swap(n - 1, n - 2);
    labels.step_sources.swap(n - 1, n - 2);
    let draft =
        SchemaMigrationDraft::arm(m.id().clone(), m.parents()[0].clone(), steps, labels).unwrap();
    *m = build_verified_manifest(draft, (m.source_schema(), &context())).unwrap();
    let c = h.make(Some(&a), "c", &fixture_schema("company site"));
    let err = pair(&h, &x, &c, "z", &fixture_schema("company team site"), &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&err), "migration_merge_join_provenance_unverified");
    assert!(err.details().contains_key("step"));
}

#[test]
fn an_ordinary_migration_requiring_both_joins_cannot_assume_the_seed_ran_once() {
    let mut h = common_seed_joins();
    let p = id("0004_p");
    let q = id("0004_q");
    let parents = vec![p.clone(), q.clone()];
    let m = SchemaMigrationDraft::new(
        id("0005_both"),
        parents,
        vec![MigrationStep::Data(
            DataStep::new(
                MigrationStepId::new("another").unwrap(),
                DataProgram::Typeql {
                    text: "insert $c isa company;".into(),
                },
                None,
            )
            .unwrap(),
        )],
    )
    .unwrap();
    let both = h.push(build_verified_manifest(m, (&schema(COMPANY), &context())).unwrap());
    // Starting from b forces both b-arms on one actual apply. Starting
    // from empty instead prefers the direct seed entry for both joins.
    let graph = h.graph();
    let at_b = graph
        .plan_apply(&BTreeSet::new(), &BTreeSet::from([id("0002_b")]))
        .unwrap()
        .into_iter()
        .collect();
    let plan = graph
        .plan_apply(&at_b, &BTreeSet::from([id(&both)]))
        .unwrap();
    for arm in ["0004_p-arm-1", "0004_q-arm-1"] {
        assert!(plan.contains(&id(arm)));
    }
    let sibling = h.make(Some("0004_q"), "site", COMPANY_TEAM_SITE);
    let err = pair(&h, &both, &sibling, "z", COMPANY_TEAM_SITE, &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&err), "migration_merge_join_provenance_unverified");
    assert_eq!(
        err.details().get("origin"),
        Some(&DiagnosticDetailValue::Text(
            "example/0003_a-seed".to_owned()
        ))
    );
}

#[test]
fn an_ordinary_multi_parent_migration_can_share_one_applied_join_checkpoint() {
    let mut h = common_seed_joins();
    let node = |h: &mut History, name: &str, parents: &[&str]| {
        let draft = SchemaMigrationDraft::new(
            id(name),
            parents.iter().map(|n| id(n)).collect(),
            vec![MigrationStep::Data(
                DataStep::new(
                    MigrationStepId::new("mark").unwrap(),
                    DataProgram::Typeql {
                        text: "insert $c isa company;".into(),
                    },
                    None,
                )
                .unwrap(),
            )],
        )
        .unwrap();
        h.push(build_verified_manifest(draft, (&schema(COMPANY), &context())).unwrap())
    };
    let s = node(&mut h, "0005_left", &["0004_p"]);
    let t = node(&mut h, "0005_right", &["0004_p"]);
    let both = node(&mut h, "0006_both", &[&s, &t]);
    let sibling = h.make(Some("0001_g"), "site", "entity person; entity site;");
    let merged = pair(
        &h,
        &both,
        &sibling,
        "z",
        "entity person; entity company; entity site;",
        &[],
    )
    .unwrap();
    let arm = merged
        .arms()
        .iter()
        .map(|a| a.manifest())
        .find(|a| a.parents() == [id(&sibling)])
        .unwrap();
    let actual: Vec<_> = arm
        .steps()
        .iter()
        .zip(&provenance(arm).step_sources)
        .filter(|(step, _)| step.as_data().is_some())
        .map(|(_, source)| match source {
            ArmStepSource::Copied { origin, .. } => origin.migration_id.clone(),
            _ => panic!(),
        })
        .collect();
    assert_eq!(actual, [id("0003_a-seed"), id(&s), id(&t), id(&both)]);
}

#[test]
fn a_branch_continuing_an_exposed_arm_is_refused() {
    let mut h = common_seed_joins();
    let c = h.make(Some("0004_p-arm-1"), "side", COMPANY_TEAM_SITE);
    // Include the owning join even though it is not a selected head.
    let g = h.graph();
    let e = generate_merge_migration(
        &g,
        &MigrationMergeRequest {
            app_label: "example",
            base_name: "z",
            heads: &[id(&c), id("0004_q")],
            genesis_source: &schema(""),
            desired: &schema(COMPANY_TEAM_SITE),
            accepted_drops: &BTreeSet::new(),
            context: &context(),
        },
    )
    .unwrap_err()
    .diagnostic();
    assert_eq!(code(&e), "migration_merge_common_cut_unproven");
}

#[test]
fn ordinary_forks_after_a_shared_legacy_join_need_no_historical_arm_proof() {
    let mut h = common_seed_joins();
    let arm =
        h.0.iter_mut()
            .find(|m| m.id() == &id("0004_p-arm-1"))
            .unwrap();
    let mut wire: serde_json::Value =
        serde_json::from_slice(&encode_verified_manifest(arm).unwrap()).unwrap();
    wire["format"] = "typebridge.migration/v1".into();
    wire.as_object_mut().unwrap().remove("arm_provenance");
    *arm = type_bridge_schema_migration::decode_verified_manifest(
        &serde_json::to_vec(&wire).unwrap(),
        (arm.source_schema(), &context()),
    )
    .unwrap();
    let a = h.make(Some("0004_p"), "team", COMPANY_TEAM);
    let b = h.make(
        Some("0004_p"),
        "site",
        "entity person; entity company; entity site;",
    );
    let merged = pair(&h, &a, &b, "z", COMPANY_TEAM_SITE, &[]).unwrap();
    assert!(
        merged.arms().iter().all(|arm| arm
            .manifest()
            .steps()
            .iter()
            .all(|s| s.as_data().is_none()))
    );
}

#[test]
fn an_invalid_combined_schema_uses_the_whole_fork_and_keeps_the_validation_cause() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person; attribute name, value string;");
    let a = h.make(
        Some(&g),
        "a",
        "entity person, owns name; attribute name, value string;",
    );
    let b = h.make(Some(&g), "b", "entity person; entity team;");
    // Combining the added ownership with deletion of its attribute cannot
    // produce a valid base. Both historic joins kept the ownership.
    let workspace = "entity person, owns name; attribute name, value string; entity team;";
    let mut heads = vec![];
    for name in ["p", "q"] {
        let merge = pair(&h, &a, &b, name, workspace, &["value name"]).unwrap();
        for arm in merge.arms() {
            h.push(arm.manifest().clone());
        }
        heads.push(h.push(merge.join().manifest().clone()));
    }
    let merged = pair(&h, &heads[0], &heads[1], "z", workspace, &[]).unwrap();
    assert_eq!(merged.base_fallbacks().len(), 1);
    let report = serde_json::to_value(merged.migration_report()).unwrap();
    let cause = &report["base_fallbacks"][0];
    assert_eq!(cause["code"], merged.base_fallbacks()[0].code().as_str());
    assert_eq!(
        cause["details"]["sources"]["value"],
        serde_json::json!([format!("example/{a}"), format!("example/{b}")])
    );
    assert_eq!(
        cause["details"]["fork_sources"]["value"],
        serde_json::json!([format!("example/{g}")])
    );
    let aliases = serde_json::json!([{"kind":"migration","sources":[format!("example/{g}")]},{"kind":"combined","sources":[format!("example/{a}"),format!("example/{b}")]}]);
    assert!(
        report["comparisons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["bases"] == aliases)
    );
    let Err(MigrationMergeError::Refused(refused)) = pair(
        &h,
        &heads[0],
        &heads[1],
        "z",
        "entity person, owns name; attribute name, value string;",
        &[],
    ) else {
        panic!("team is dropped");
    };
    let refused = serde_json::to_value(refused.refused_migration_report().unwrap()).unwrap();
    assert_eq!(refused["base_fallbacks"], report["base_fallbacks"]);
    assert_eq!(
        refused["blocking_keys"],
        serde_json::json!(["declaration team"])
    );
    assert_routes(&h, &merged, [false, false], &[]);
}

#[test]
fn an_invalid_intermediate_join_projection_must_be_resolved_before_any_effect() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person; attribute name, value string;");
    let a = h.make(
        Some(&g),
        "a",
        "entity person; attribute name, value string; entity company;",
    );
    let b = h.make(
        Some(&g),
        "b",
        "entity person; attribute name, value string; entity team;",
    );
    let x = join_pair(
        &mut h,
        &a,
        &b,
        "x",
        "entity person, owns name; attribute name, value string; entity company; entity team;",
    );
    let y = join_pair(&mut h, &a, &b, "y", COMPANY_TEAM);
    // Y removes the attribute required by X's ownership. Its follow-up
    // restores the attribute. No invalid intermediate schema may execute.
    let restored =
        "entity person; attribute name, value string; entity company; entity team; entity site;";
    let w = "entity person, owns name; attribute name, value string; entity company; entity team; entity site;";
    let q = h.make(Some(&y), "restore", restored);
    let merged = pair(&h, &x, &q, "z", w, &[]).unwrap();
    assert_routes(&h, &merged, [true, true], &[]);
    let data = SchemaMigrationDraft::new(
        id("0004_early"),
        vec![id(&y)],
        vec![MigrationStep::Data(
            DataStep::new(
                MigrationStepId::new("seed").unwrap(),
                DataProgram::Typeql {
                    text: "insert $p isa person;".into(),
                },
                None,
            )
            .unwrap(),
        )],
    )
    .unwrap();
    let early = h.push(build_verified_manifest(data, (&schema(COMPANY_TEAM), &context())).unwrap());
    let late = h.make(Some(&early), "late", restored);
    let err = pair(&h, &x, &late, "z", w, &[]).unwrap_err().diagnostic();
    assert_eq!(code(&err), "migration_merge_step_unbindable");
    assert_eq!(
        err.details().get("step"),
        Some(&DiagnosticDetailValue::Text("seed".to_owned()))
    );
}

#[test]
fn an_ordinary_followup_that_removes_a_join_choice_is_named() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person;");
    let a = h.make(Some(&g), "a", COMPANY);
    let b = h.make(Some(&g), "b", "entity person; entity team;");
    let x = join_pair(
        &mut h,
        &a,
        &b,
        "x",
        "entity person; entity company; entity team; entity office;",
    );
    let y = join_pair(&mut h, &a, &b, "y", COMPANY_TEAM_SITE);
    let p = h.make(Some(&x), "remove-office", COMPANY_TEAM);
    let merged = pair(&h, &p, &y, "z", COMPANY_TEAM_SITE, &[]).unwrap();
    let report = merged.migration_report();
    let choice = report
        .resolutions()
        .iter()
        .find(|r| r.join == id(&x) && r.key.to_string() == "declaration office")
        .unwrap();
    assert!(choice.inputs.iter().all(|i| i.value.is_none()));
    assert!(choice.recorded.is_some());
    assert_eq!(choice.overrides, BTreeSet::from([id(&p)]));
    assert!(choice.workspace.is_none());
}

#[test]
fn a_choice_overridden_on_independent_paths_names_both_joins_once() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person;");
    let a = h.make(Some(&g), "a", COMPANY);
    let b = h.make(Some(&g), "b", "entity person; entity team;");
    let x = join_pair(
        &mut h,
        &a,
        &b,
        "x",
        "entity person; entity company; entity team; entity office;",
    );
    let y = join_pair(&mut h, &a, &b, "y", COMPANY_TEAM);
    let mut heads = Vec::new();
    for name in ["u", "v"] {
        let merge = pair(&h, &x, &y, name, COMPANY_TEAM, &["declaration office"]).unwrap();
        for arm in merge.arms() {
            h.push(arm.manifest().clone());
        }
        heads.push(h.push(merge.join().manifest().clone()));
    }
    let z = pair(&h, &heads[0], &heads[1], "z", COMPANY_TEAM, &[]).unwrap();
    let reversed = pair(&h, &heads[1], &heads[0], "z", COMPANY_TEAM, &[]).unwrap();
    assert_eq!(
        z.migration_report().canonical_json().unwrap(),
        reversed.migration_report().canonical_json().unwrap()
    );
    let report = z.migration_report();
    let office = report
        .resolutions()
        .iter()
        .find(|r| r.join == id(&x) && r.key.to_string() == "declaration office")
        .unwrap();
    assert_eq!(office.overrides, heads.iter().map(|s| id(s)).collect());
    assert!(office.workspace.is_none());
}

#[test]
fn genesis_has_a_null_v1_base_and_a_named_v2_comparison() {
    let mut h = History::default();
    let a = h.make(None, "a", "entity company;");
    let b = h.make(None, "b", "entity team;");
    let w = "entity company; entity team;";
    let first = pair(&h, &a, &b, "x", w, &[]).unwrap();
    let v1 = serde_json::to_value(first.migration_report()).unwrap();
    assert!(v1["base"].is_null());
    assert_eq!(v1["format"], "typebridge.migration-merge-report/v1");
    assert!(v1.get("comparisons").is_none());
    let second = join_pair(&mut h, &a, &b, "y", w);
    for arm in first.arms() {
        h.push(arm.manifest().clone());
    }
    let first = h.push(first.join().manifest().clone());
    let merged = pair(&h, &first, &second, "sync", w, &[]).unwrap();
    let v2 = serde_json::to_value(merged.migration_report()).unwrap();
    assert!(
        v2["comparisons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["bases"] == serde_json::json!([{"kind":"genesis","sources":[]}]))
    );
}

#[test]
fn a_missing_backfill_on_the_unused_entry_is_not_a_schema_resolution() {
    let (mut h, _, a, b) = two_effect_branches();
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team"));
    let m =
        h.0.iter_mut()
            .find(|m| m.id() == &id(&format!("{x}-arm-2")))
            .unwrap();
    let mut records = provenance(m).clone();
    let mut steps = m.steps().to_vec();
    let last = steps.len() - 1;
    assert!(steps[last].as_backfill().is_some());
    records.step_sources[last] = ArmStepSource::Derived {
        derived: ArmDerivedStep::Resolution,
    };
    let draft = |steps, records| {
        SchemaMigrationDraft::arm(m.id().clone(), m.parents()[0].clone(), steps, records).unwrap()
    };
    let err = build_verified_manifest(
        draft(steps.clone(), records.clone()),
        (m.source_schema(), &context()),
    )
    .unwrap_err();
    assert_eq!(code(&err), "migration_manifest_arm_step_source");
    steps.pop();
    records.step_sources.pop();
    records.segments.last_mut().unwrap().end = last;
    *m = build_verified_manifest(draft(steps, records), (m.source_schema(), &context())).unwrap();
    let y = h.make(Some(&a), "side", &fixture_schema("company site"));
    let err = pair(&h, &x, &y, "z", &fixture_schema("company team site"), &[])
        .unwrap_err()
        .diagnostic();
    assert_eq!(code(&err), "migration_merge_join_provenance_unverified");
    assert_eq!(
        err.details()["origin"],
        DiagnosticDetailValue::Text(format!("example/{a}"))
    );
    assert_eq!(
        err.details()["step"],
        DiagnosticDetailValue::Text("fill".into())
    );
}

#[test]
fn a_new_assertion_spelling_keeps_an_old_arm_provable() {
    let mut h = diverged();
    let first = h.merge(MERGED, &[KEEP_NAME]).unwrap();
    let heads = first.heads().clone();
    for arm in first.arms() {
        let m = arm.manifest();
        let mut steps = m.steps().to_vec();
        if m.parents() == [heads[1].clone()] {
            let (_, plan, expectation) = steps[0].as_assertion().unwrap();
            steps[0] = MigrationStep::assertion(
                MigrationStepId::new("older-guard-spelling").unwrap(),
                plan.clone(),
                expectation,
            )
            .unwrap();
        }
        let draft = SchemaMigrationDraft::arm(
            m.id().clone(),
            m.parents()[0].clone(),
            steps,
            provenance(m).clone(),
        )
        .unwrap();
        h.push(build_verified_manifest(draft, (m.source_schema(), &context())).unwrap());
    }
    let x = h.push(first.join().manifest().clone());
    let y = pair(
        &h,
        heads[0].name().as_str(),
        heads[1].name().as_str(),
        "other",
        MERGED,
        &[KEEP_NAME],
    )
    .unwrap();
    for arm in y.arms() {
        h.push(arm.manifest().clone());
    }
    let y = h.push(y.join().manifest().clone());
    let z = pair(&h, &x, &y, "z", MERGED, &[]).unwrap();
    assert_routes(&h, &z, [false, false], &[("0003_copy-name", "backfill")]);
}

#[test]
fn a_nested_donor_cannot_be_split_inside_its_recorded_segment() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person;");
    let r = h.make(Some(&g), "r", "entity person; entity shop;");
    let common = "entity person; entity shop; entity company; entity team;";
    let a = h.make(Some(&r), "a", common);
    let r2 = h.make(
        Some(&r),
        "r2",
        "entity person; entity shop; entity company;",
    );
    let b = h.make(Some(&g), "b", "entity person; entity team;");
    let b2 = h.make(Some(&b), "b2", "entity person; entity team; entity site;");
    let inner = join_pair(
        &mut h,
        &r2,
        &b2,
        "inner",
        "entity person; entity shop; entity company; entity team; entity site;",
    );
    let x = join_pair(
        &mut h,
        &a,
        &b,
        "x",
        "entity person; entity shop; entity company; entity team;",
    );
    let all = "entity person; entity shop; entity company; entity team; entity site;";
    let y = join_pair(&mut h, &a, &inner, "y", all);
    let arm =
        h.0.iter()
            .find(|m| {
                m.id().name().as_str().starts_with(&format!("{y}-arm-")) && m.parents() == [id(&a)]
            })
            .unwrap();
    // r2 adds a company that a already has. This recorded boundary has the
    // exact base and effect count but the wrong donor. The next donor bundles
    // b and b2, so the required prefix ends inside it.
    assert_eq!(
        provenance(arm).segments[0],
        segment(&r2, 0, arm.source_state().into())
    );
    assert_eq!(
        arm.source_state(),
        h.graph().manifest(&id(&x)).unwrap().target_state()
    );
    assert!(
        provenance(arm).segments[1]
            .donor
            .name()
            .as_str()
            .starts_with(&format!("{inner}-arm-"))
    );
    let err = pair(&h, &x, &y, "z", all, &[]).unwrap_err().diagnostic();
    assert_eq!(code(&err), "migration_merge_common_cut_unproven");
    assert!(err.message().contains("prefix"));
}

#[test]
fn a_topological_route_that_cannot_apply_from_empty_refuses_generation() {
    // The invalid input may or may not be selected by fresh apply to Z.
    for (bad_name, other_name) in [("both", "other"), ("z-both", "a-other")] {
        let mut h = History::default();
        let g = h.make(None, "g", "entity person;");
        let a = h.make(Some(&g), "a", COMPANY);
        let b = h.make(Some(&g), "b", COMPANY);
        let child = h.make(Some(&a), bad_name, COMPANY_TEAM);
        let m = h.0.pop().unwrap();
        let draft =
            SchemaMigrationDraft::new(m.id().clone(), vec![id(&a), id(&b)], m.steps().to_vec())
                .unwrap();
        h.push(build_verified_manifest(draft, (m.source_schema(), &context())).unwrap());
        let other = h.make(
            Some(&a),
            other_name,
            "entity person; entity company; entity site;",
        );
        let ctx = context();
        let target = MigrationApplyTarget::Explicit(BTreeSet::from([id(&child)]));
        let graph = h.graph();
        let err = build_verified_migration_apply_preview(
            &graph,
            &BTreeSet::new(),
            &target,
            &ctx,
            &SchemaLoweringBinding::for_context(&ctx).unwrap(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("migration_apply_schema_chain_mismatch"),
            "{err}"
        );
        let err = pair(&h, &child, &other, "z", COMPANY_TEAM_SITE, &[])
            .expect_err("generation must check the real route to either input")
            .diagnostic();
        assert_eq!(code(&err), "migration_apply_schema_chain_mismatch");
    }
}

/// Exercise both uses of an old two-arm join. An exclusive v1 join must
/// supply its missing branch; a common v1 join under two newer joins must
/// establish the same lifetime counts on either historical entry.
fn check_legacy_join(shared: bool) {
    let (mut h, _, a, b) = two_effect_branches();
    let base = fixture_schema("company team");
    let left = join_pair(&mut h, &a, &b, "left", &base);
    let arms = [format!("{left}-arm-1"), format!("{left}-arm-2")];
    for name in &arms {
        let m = h.0.iter_mut().find(|m| m.id() == &id(name)).unwrap();
        *m = as_v1(m, m.steps().to_vec());
    }
    let right = if shared {
        left.clone()
    } else {
        join_pair(&mut h, &a, &b, "right", &base)
    };
    let p = branch_effects(&mut h, &left, "p", "company team office", "gamma");
    let q = branch_effects(&mut h, &right, "q", "company team site", "delta");
    let desired = fixture_schema("company team office site");
    let (first, second) = if shared {
        (
            join_pair(&mut h, &p, &q, "independent", &desired),
            join_pair(&mut h, &q, &p, "parallel", &desired),
        )
    } else {
        (p.clone(), q.clone())
    };
    let merge = pair(&h, &first, &second, "cross", &desired, &[]).unwrap();
    let origins = [&a, &b, &p, &q]
        .into_iter()
        .flat_map(|m| [(m.as_str(), "seed"), (m.as_str(), "fill")])
        .collect::<Vec<_>>();
    assert_routes_with_legacy_arms(
        &h,
        &merge,
        [!shared; 2],
        &origins,
        &[(&arms[0], &b), (&arms[1], &a)],
    );
}

#[test]
fn legacy_needed_merges_from_every_entry_and_empty() {
    check_legacy_join(false);
}

#[test]
fn legacy_common_cross_merges_from_every_entry_and_empty() {
    check_legacy_join(true);
}

#[test]
fn an_arm_spelling_requires_the_matching_join_edge() {
    let mut h = History::default();
    let g = h.make(None, "g", "entity person;");
    let a = h.make(Some(&g), "left-arm-1", COMPANY);
    let b = h.make(Some(&g), "peer", COMPANY);
    let side = h.make(Some(&g), "side", "entity person; entity site;");
    // No join named 0002_left owns a yet. With the same suffix it is ordinary.
    pair(
        &h,
        &a,
        &side,
        "loose",
        "entity person; entity company; entity site;",
        &[],
    )
    .unwrap();
    let join = SchemaMigrationDraft::join(id("0002_left"), vec![id(&a), id(&b)]).unwrap();
    let left = h.push(build_verified_manifest(join, (&schema(COMPANY), &context())).unwrap());
    let error = pair(
        &h,
        &left,
        &side,
        "cross",
        "entity person; entity company; entity site;",
        &[],
    )
    .unwrap_err()
    .diagnostic();
    assert_eq!(code(&error), "migration_merge_join_provenance_unverified");
    assert_eq!(
        error.details()["arm"],
        DiagnosticDetailValue::Text(format!("example/{a}"))
    );
}

#[test]
fn an_arm_spelling_outside_its_namesake_join_remains_ordinary() {
    let (mut h, g, a, b) = two_effect_branches();
    let left = join_pair(&mut h, &a, &b, "left", &fixture_schema("company team"));
    let loose = branch_effects(&mut h, &g, "left-arm-17", "shop", "gamma");
    // Give this ordinary branch the existing join's exact name prefix.
    let m = h.0.pop().unwrap();
    assert_eq!(m.id(), &id(&loose));
    let draft = SchemaMigrationDraft::new(
        id(&format!("{left}-arm-17")),
        m.parents().to_vec(),
        m.steps().to_vec(),
    )
    .unwrap();
    let sibling = h.push(build_verified_manifest(draft, (m.source_schema(), &context())).unwrap());
    let merge = pair(
        &h,
        &left,
        &sibling,
        "cross",
        &fixture_schema("company team shop"),
        &[],
    )
    .unwrap();
    check_branches(&h, &merge, [true, true], &[&a, &b, &sibling]);
}

#[test]
fn both_directions_of_copied_programs_and_backfill_settings_must_match_the_donor() {
    let (mut h, _, a, b) = two_effect_branches();
    let donor = h.0.pop().unwrap();
    assert_eq!(donor.id(), &id(&b));
    let raw = |text: &str| DataProgram::Typeql {
        text: text.to_owned(),
    };
    let user = |name: &str| DataProgram::User {
        step_id: MigrationStepId::new(name).unwrap(),
    };
    let plan = |schema: &DeclaredSchema, label: &str| DataProgram::Plan {
        plan: Box::new(insert_plan(schema, label).0),
    };
    let mut steps = donor.steps().to_vec();
    for (name, forward, reverse) in [
        (
            "raw",
            raw("insert $p isa person;"),
            raw("match $p isa person; delete $p;"),
        ),
        ("callback", user("forward"), user("reverse")),
        (
            "plan",
            plan(donor.target_schema(), "team"),
            plan(donor.target_schema(), "person"),
        ),
    ] {
        steps.push(MigrationStep::Data(
            DataStep::new(MigrationStepId::new(name).unwrap(), forward, Some(reverse)).unwrap(),
        ));
    }
    h.push(as_v1(&donor, steps));
    let x = join_pair(&mut h, &a, &b, "x", &fixture_schema("company team"));
    let side = h.make(Some(&a), "side", &fixture_schema("company shop"));
    let desired = fixture_schema("company team shop");
    let index =
        h.0.iter()
            .position(|m| m.id() == &id(&format!("{x}-arm-1")))
            .unwrap();
    let original = h.0[index].clone();
    h.0[index] = as_v1(&original, original.steps().to_vec());
    pair(&h, &x, &side, "z", &desired, &[]).unwrap();
    for (name, reverse_only) in [
        ("t0-raw", false),
        ("t0-raw", true),
        ("t0-callback", false),
        ("t0-callback", true),
        ("t0-plan", false),
        ("t0-plan", true),
        ("t0-fill", false),
    ] {
        let mut steps = original.steps().to_vec();
        let step = steps.iter_mut().find(|s| s.id().as_str() == name).unwrap();
        *step = if let Some((_, fill)) = step.as_backfill() {
            MigrationStep::backfill(
                step.id().clone(),
                AttributeBackfillPlan::new(
                    fill.owner().clone(),
                    fill.source().clone(),
                    fill.destination().clone(),
                    fill.mode(),
                    BackfillPartition::new(1, fill.partition().stable_attribute().clone()).unwrap(),
                    fill.managed_semantics().clone(),
                    fill.reverse(),
                )
                .unwrap(),
            )
            .unwrap()
        } else {
            let data = step.as_data().unwrap();
            let changed = match data.forward() {
                DataProgram::Typeql { .. } => raw("insert $p isa company;"),
                DataProgram::User { .. } => user("different-callback"),
                DataProgram::Plan { .. } => plan(original.target_schema(), "company"),
            };
            let (forward, reverse) = if reverse_only {
                (data.forward().clone(), Some(changed))
            } else {
                (changed, data.reverse().cloned())
            };
            MigrationStep::Data(DataStep::new(step.id().clone(), forward, reverse).unwrap())
        };
        let v1 = as_v1(&original, steps.clone());
        // A v3 label can still claim the right origin for a changed body.
        let draft = SchemaMigrationDraft::arm(
            original.id().clone(),
            original.parents()[0].clone(),
            steps,
            provenance(&original).clone(),
        )
        .unwrap();
        let v3 = build_verified_manifest(draft, (original.source_schema(), &context())).unwrap();
        for edited in [v1, v3] {
            h.0[index] = edited;
            let error = pair(&h, &x, &side, "z", &desired, &[])
                .unwrap_err()
                .diagnostic();
            assert_eq!(code(&error), "migration_merge_join_provenance_unverified");
            for (key, value) in [
                ("join", format!("example/{x}")),
                ("arm", format!("example/{x}-arm-1")),
                ("donor", format!("example/{b}")),
                ("step", name.to_owned()),
            ] {
                assert_eq!(error.details()[key], DiagnosticDetailValue::Text(value));
            }
        }
    }
}

#[test]
fn an_implicit_isa_backfill_matches_the_rebound_explicit_isa_copy() {
    use type_bridge_contract::migration::MigrationPlanFingerprint;
    use type_bridge_contract::migration_backfill::decode_attribute_backfill_plan;
    use type_bridge_schema_migration::decode_verified_manifest;

    // New drafts require format 2. Read a canonical history file with the
    // historical step and its matching fingerprint, as discovery would.
    let historical = |m: &VerifiedSchemaMigrationManifest| {
        let mut steps = m.steps().to_vec();
        let step = steps
            .iter_mut()
            .find(|s| s.as_backfill().is_some())
            .unwrap();
        let (_, plan) = step.as_backfill().unwrap();
        let mut old = serde_json::to_value(plan).unwrap();
        old["format"] = 1.into();
        old.as_object_mut().unwrap().remove("mode");
        let plan = decode_attribute_backfill_plan(&serde_json::to_vec(&old).unwrap()).unwrap();
        *step = MigrationStep::backfill(step.id().clone(), plan).unwrap();
        let mut wire: serde_json::Value =
            serde_json::from_slice(&encode_verified_manifest(m).unwrap()).unwrap();
        wire["steps"] = serde_json::to_value(&steps).unwrap();
        wire["fingerprints"]["plan"] =
            serde_json::to_value(MigrationPlanFingerprint::compute(&steps).unwrap()).unwrap();
        decode_verified_manifest(
            &serde_json::to_vec(&wire).unwrap(),
            (m.source_schema(), &context()),
        )
        .unwrap()
    };
    let (mut h, _, a, b) = two_effect_branches();
    let donor = h.0.iter_mut().find(|m| m.id() == &id(&b)).unwrap();
    *donor = historical(donor);
    let x = join_pair(&mut h, &a, &b, "left", &fixture_schema("company team"));
    let side = h.make(Some(&a), "side", &fixture_schema("company shop"));
    let desired = fixture_schema("company team shop");
    pair(&h, &x, &side, "cross", &desired, &[]).unwrap();
    let arm =
        h.0.iter_mut()
            .find(|m| m.id() == &id(&format!("{x}-arm-1")))
            .unwrap();
    *arm = historical(&as_v1(arm, arm.steps().to_vec()));
    pair(&h, &x, &side, "cross", &desired, &[]).unwrap();
}
