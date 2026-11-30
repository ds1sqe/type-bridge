//! `migration merge` in the library: transplanting each head's branch onto
//! the other (backfills and data steps included), the join, head selection,
//! the join preview and the two-head refusal hint.

use std::collections::BTreeSet;
use std::fs;

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticDetailValue};
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration::{MigrationFormat, MigrationId, MigrationStepId};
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
    BackfillMigrationGenerationRequest, GeneratedMerge, GeneratedRebase,
    MigrationGenerationOutcome, MigrationGenerationRequest, MigrationHistoryGraph,
    MigrationMergeBase, MigrationMergeError, MigrationMergeRequest, MigrationRebaseRequest,
    SchemaConflictKind, SchemaMergeOutcome, SchemaMergeSide, VerifiedSchemaMigrationManifest,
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
            let manifest = self.0.iter().find(|m| m.id() == &next).unwrap();
            pending.extend(manifest.parents().iter().cloned());
            keep.insert(next);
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
    let (plan, _) = person_plan(&history.target(&base));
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

/// A plan program inserting one person, bound to `schema`.
fn person_plan(schema: &DeclaredSchema) -> (QueryPlan, BindingId) {
    let binding = BindingId::new(0).unwrap();
    let plan = QueryPlan::new(
        PlanSpec {
            bindings: vec![AssertionBinding::new(
                binding,
                QueryVariable::new("person").unwrap(),
            )],
            inputs: vec![],
            given_rows: None,
            operation: Operation::Write {
                returns: WriteReturns::Matched,
            },
            pipeline: vec![Stage::Insert {
                things: vec![InsertThing {
                    binding,
                    type_id: TypeId::new(TypeKind::Entity, "person").unwrap(),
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
    let history = nested_seed_history();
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
}

#[test]
fn copying_a_legacy_arm_or_an_origin_naming_an_arm_is_refused() {
    use type_bridge_schema_migration::decode_verified_manifest;
    for legacy in [true, false] {
        let mut history = nested_seed_history();
        let inner = history
            .0
            .iter_mut()
            .find(|m| m.id() == &id("0004_sync-arm-1"))
            .unwrap();
        let mut wire: serde_json::Value =
            serde_json::from_slice(&encode_verified_manifest(inner).unwrap()).unwrap();
        if legacy {
            wire["format"] = serde_json::json!("typebridge.migration/v1");
            wire.as_object_mut().unwrap().remove("arm_provenance");
        } else {
            wire["arm_provenance"]["step_sources"][0]["origin"] =
                serde_json::json!({"migration_id": inner.id(), "step_id": inner.steps()[0].id()});
        }
        *inner = decode_verified_manifest(
            &serde_json::to_vec(&wire).unwrap(),
            (inner.source_schema(), &context()),
        )
        .unwrap();
        let error = history
            .merge(COMPANY_TEAM_SITE, &[])
            .unwrap_err()
            .diagnostic();
        assert_eq!(code(&error), "migration_merge_join_provenance_unverified");
        assert_eq!(
            error.details().get("join"),
            Some(&DiagnosticDetailValue::Text("example/0004_sync".to_owned()))
        );
        assert_eq!(
            error.details().get("arm"),
            Some(&DiagnosticDetailValue::Text(
                "example/0004_sync-arm-1".to_owned()
            ))
        );
        if legacy {
            assert!(error.message().contains("regenerate this merge"));
        }
    }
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

/// Two independent merges of the same two branches, whose tips declare one
/// schema, leave common ancestors with two frontier members. Each arm of the
/// other head's join continues only one of them, so joining the two merges
/// fails closed rather than replay a branch the head already holds.
#[test]
fn joining_two_merges_of_equal_branch_tips_fails_closed() {
    let mut history = History::default();
    let base = history.make(None, "base", "entity person;");
    let tip = "entity person; entity company;";
    history.make(Some(&base), "left", tip);
    history.make(Some(&base), "right", tip);
    let merged = "entity person; entity company; entity unit;";
    push_independent_merges(&mut history, merged, 2);
    let Err(MigrationMergeError::Contract(error)) = history.merge(merged, &[]) else {
        panic!("the criss-cross join is refused");
    };
    assert_eq!(error.code().as_str(), "migration_apply_join_unreachable");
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

#[test]
fn merging_two_joins_with_a_common_seed_refuses_instead_of_copying_it() {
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

    let error = history.merge(tip, &[]).unwrap_err().diagnostic();
    assert_eq!(code(&error), "migration_merge_common_cut_unproven");
    for (key, value) in [
        ("join", "example/0004_q"),
        ("migration_id", "example/0004_q-arm-1"),
        ("head", "example/0004_p"),
    ] {
        assert_eq!(
            error.details().get(key),
            Some(&DiagnosticDetailValue::Text(value.to_owned()))
        );
    }
}

#[test]
fn merging_two_joins_with_a_common_backfill_refuses_instead_of_copying_it() {
    let mut history = History::default();
    let base = history.make(None, "initial", BASE);
    let a = history.make(Some(&base), "a", EXPAND);
    history.make(Some(&base), "b", EXPAND);
    copy_name_backfill(&mut history, &a);
    push_independent_merges(&mut history, EXPAND, 1);

    let error = history.merge(EXPAND, &[]).unwrap_err();
    assert_eq!(
        code(&error.diagnostic()),
        "migration_merge_common_cut_unproven"
    );
}

#[test]
fn merging_independent_company_and_team_joins_refuses_ambiguous_base() {
    let mut history = History::default();
    let g = history.make(None, "g", "entity person;");
    history.make(Some(&g), "a", "entity person; entity company;");
    history.make(Some(&g), "b", "entity person; entity team;");
    let workspace = "entity person; entity company; entity team;";
    push_independent_merges(&mut history, workspace, 2);
    let error = history.merge(workspace, &[]).unwrap_err();
    assert_eq!(code(&error.diagnostic()), "migration_merge_ambiguous_base");
}
