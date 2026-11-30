//! Three-way merge of declared schemas: clean merges, one case per outcome,
//! conflict kind and structural code, and merge-base selection.

use std::collections::BTreeSet;

use type_bridge_contract::capability::{CapabilityId, CapabilitySet};
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::diagnostic::DiagnosticDetailValue;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration::{
    MigrationAppLabel, MigrationId, MigrationName, MigrationStepId, SchemaDeltaStep,
};
use type_bridge_contract::schema::{
    AnnotationSubjectId, DeclaredSchema, DocumentId, SchemaFact, SchemaFactId, SourceSpan,
    SourcedSchemaFact, TypeFact,
};
use type_bridge_schema::{
    BUILTIN_SCHEMA_CAPABILITY_IDS, ManagedDeltaContext, diff_managed, inverse_delta,
};
use type_bridge_schema_compat::typeql_to_declared;
use type_bridge_schema_migration::{
    MigrationHistoryGraph, MigrationMergeBase, MigrationMergeError, SchemaConflictKind,
    SchemaMergeKey, SchemaMergeOutcome, SchemaMergeReport, SchemaMergeSide, SchemaMigrationDraft,
    VerifiedSchemaMigrationManifest, build_verified_manifest, merge_declared_schemas,
};

use SchemaConflictKind::{AddAdd, ModifyDelete, ModifyModify};
use SchemaMergeOutcome::{Conflict, Dropped, Kept, Overridden, Unresolved, WorkspaceOnly};
use SchemaMergeSide::{Both, Ours, Theirs};

fn context() -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        ManagedScopeId::new("example-schema").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        BUILTIN_SCHEMA_CAPABILITY_IDS
            .iter()
            .map(|id| CapabilityId::new(*id).unwrap())
            .collect(),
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
        DocumentId::new("merge.tql").unwrap(),
        &format!("define {text}"),
    )
    .unwrap_or_else(|error| panic!("fixture schema `{text}`: {error}"))
}

fn merge(
    base: &str,
    ours: &str,
    theirs: &str,
    workspace: &str,
) -> Result<SchemaMergeReport, MigrationMergeError> {
    merge_declared_schemas(
        &schema(base),
        &schema(ours),
        &schema(theirs),
        &schema(workspace),
        &BTreeSet::new(),
        &context(),
    )
}

fn clean(
    result: Result<SchemaMergeReport, MigrationMergeError>,
) -> Vec<(String, SchemaMergeOutcome)> {
    outcomes(&result.unwrap_or_else(|error| panic!("expected a clean merge, got {error}")))
}

fn refused(
    result: Result<SchemaMergeReport, MigrationMergeError>,
) -> Vec<(String, SchemaMergeOutcome)> {
    match result {
        Err(MigrationMergeError::Refused(report)) => outcomes(&report),
        other => panic!("expected migration_merge_dropped_change, got {other:?}"),
    }
}

fn outcomes(report: &SchemaMergeReport) -> Vec<(String, SchemaMergeOutcome)> {
    report
        .entries()
        .iter()
        .map(|entry| (render(entry.key()), entry.outcome().clone()))
        .collect()
}

fn structural(side: SchemaMergeSide, code: ErrorCode) -> SchemaMergeOutcome {
    SchemaMergeOutcome::Structural { side, cause: code }
}

fn accepted(outcome: SchemaMergeOutcome) -> SchemaMergeOutcome {
    SchemaMergeOutcome::Accepted(Box::new(outcome))
}

/// Merge, then merge again accepting every blocking entry by the key the
/// report prints, as `--accept-drop` does.
fn accepting(
    base: &str,
    ours: &str,
    theirs: &str,
    workspace: &str,
) -> Vec<(String, SchemaMergeOutcome)> {
    let keys = match merge(base, ours, theirs, workspace) {
        Err(MigrationMergeError::Refused(report)) => report
            .entries()
            .iter()
            .filter(|entry| {
                matches!(
                    entry.outcome(),
                    Dropped(_)
                        | SchemaMergeOutcome::Undecided { .. }
                        | SchemaMergeOutcome::Unresolved(_)
                )
            })
            .map(|entry| entry.key().to_string())
            .collect(),
        other => panic!("expected a refusal to accept, got {other:?}"),
    };
    clean(merge_declared_schemas(
        &schema(base),
        &schema(ours),
        &schema(theirs),
        &schema(workspace),
        &keys,
        &context(),
    ))
}

fn undecided(side: SchemaMergeSide, code: ErrorCode) -> SchemaMergeOutcome {
    SchemaMergeOutcome::Undecided { side, cause: code }
}

fn entry(key: &str, outcome: SchemaMergeOutcome) -> (String, SchemaMergeOutcome) {
    (key.to_owned(), outcome)
}

fn render(key: &SchemaMergeKey) -> String {
    match key {
        SchemaMergeKey::Declaration(label) => format!("type {label}"),
        SchemaMergeKey::Sub(subtype) => format!("sub {}", subtype.label()),
        SchemaMergeKey::Fact(id) => render_fact(id),
        SchemaMergeKey::Capability(id) => format!("capability {}", id.as_str()),
    }
}

fn render_fact(id: &SchemaFactId) -> String {
    match id {
        SchemaFactId::Type(id) => format!("type {}", id.label()),
        SchemaFactId::Sub(id) => format!("sub {}", id.subtype().label()),
        SchemaFactId::Value(id) => format!("value {}", id.attribute().label()),
        SchemaFactId::Owns(id) => format!("owns {} {}", id.owner().label(), id.attribute().label()),
        SchemaFactId::Relates(id) => {
            format!("relates {} {}", id.relation().label(), id.role().label())
        }
        SchemaFactId::Plays(id) => format!(
            "plays {} {}:{}",
            id.player().label(),
            id.role().declaring_relation(),
            id.role().label()
        ),
        SchemaFactId::Annotation(id) => {
            let subject = match id.subject() {
                AnnotationSubjectId::Type(id) => SchemaFactId::Type(id.clone()),
                AnnotationSubjectId::Sub(id) => SchemaFactId::Sub(id.clone()),
                AnnotationSubjectId::Value(id) => SchemaFactId::Value(id.clone()),
                AnnotationSubjectId::Owns(id) => SchemaFactId::Owns(id.clone()),
                AnnotationSubjectId::Relates(id) => SchemaFactId::Relates(id.clone()),
                AnnotationSubjectId::Plays(id) => SchemaFactId::Plays(id.clone()),
                AnnotationSubjectId::Function(id) => SchemaFactId::Function(id.clone()),
            };
            let kind = format!("{:?}", id.kind()).to_lowercase();
            format!("{} @{kind}", render_fact(&subject))
        }
        SchemaFactId::Function(id) => format!("function {}", id.label()),
        SchemaFactId::Struct(id) => format!("struct {}", id.label()),
    }
}

// Clean merges.

#[test]
fn disjoint_changes_of_both_heads_merge_cleanly() {
    let base = "entity person;";
    let ours = "entity person; entity company;";
    let theirs = "entity person, owns name; attribute name, value string;";
    let workspace = "entity person, owns name; attribute name, value string; entity company;";
    assert_eq!(
        clean(merge(base, ours, theirs, workspace)),
        [
            entry("type company", Kept(Ours)),
            entry("type name", Kept(Theirs)),
            entry("value name", Kept(Theirs)),
            entry("owns person name", Kept(Theirs)),
        ]
    );
}

#[test]
fn the_same_change_on_both_heads_is_kept_once() {
    let both = "entity person; entity company;";
    assert_eq!(
        clean(merge("entity person;", both, both, both)),
        [entry("type company", Kept(Both))]
    );
}

#[test]
fn a_change_of_one_head_only_is_kept() {
    let base = "entity person; entity company;";
    let theirs = "entity person @abstract;";
    assert_eq!(
        clean(merge(base, base, theirs, theirs)),
        [
            entry("type company", Kept(Theirs)),
            entry("type person @abstract", Kept(Theirs)),
        ]
    );
}

#[test]
fn identical_heads_and_workspace_report_nothing() {
    let all = "entity person;";
    assert_eq!(clean(merge(all, all, all, all)), []);
}

// Outcomes other than kept.

#[test]
fn a_third_workspace_value_overrides_the_change() {
    let schema = |card: &str| {
        format!("attribute name, value string; entity person, owns name @card({card});")
    };
    assert_eq!(
        clean(merge(
            &schema("0..1"),
            &schema("0..2"),
            &schema("0..1"),
            &schema("0..3")
        )),
        [entry("owns person name @card", Overridden(Ours))]
    );
}

#[test]
fn a_workspace_change_neither_head_made_is_reported() {
    let head = "entity person;";
    assert_eq!(
        clean(merge(head, head, head, "entity person @abstract;")),
        [entry("type person @abstract", WorkspaceOnly)]
    );
}

#[test]
fn conflicts_are_reported_by_kind_and_resolved_by_the_workspace() {
    // One label added with two kinds is one key: an add/add conflict, not
    // two clean additions. Theirs' value type cannot join ours' entity.
    let base = "entity person;";
    let ours = "entity person; entity thing;";
    let theirs = "entity person; attribute thing, value string;";
    assert_eq!(
        clean(merge(base, ours, theirs, ours)),
        [
            entry("type thing", Conflict(AddAdd)),
            entry(
                "value thing",
                structural(Theirs, ErrorCode::UNKNOWN_SCHEMA_FACT_REFERENCE)
            ),
        ]
    );

    // One type given two supertypes is one key.
    let base = "entity a; entity b; entity c;";
    let ours = "entity a sub b; entity b; entity c;";
    let theirs = "entity a sub c; entity b; entity c;";
    assert_eq!(
        clean(merge(base, ours, theirs, theirs)),
        [entry("sub a", Conflict(AddAdd))]
    );

    // Types and structs share one label namespace.
    let ours = "entity person; entity point;";
    let theirs = "entity person; struct point: x value integer;";
    assert_eq!(
        clean(merge("entity person;", ours, theirs, ours)),
        [entry("type point", Conflict(AddAdd))]
    );

    let card =
        |card: &str| format!("attribute name, value string; entity person, owns name{card};");
    assert_eq!(
        clean(merge(
            &card(" @card(0..1)"),
            &card(" @card(0..2)"),
            &card(" @card(0..3)"),
            &card(" @card(0..3)")
        )),
        [entry("owns person name @card", Conflict(ModifyModify))]
    );
    assert_eq!(
        clean(merge(
            &card(" @card(0..1)"),
            &card(" @card(0..2)"),
            &card(""),
            &card(" @card(0..2)")
        )),
        [entry("owns person name @card", Conflict(ModifyDelete))]
    );

    // A workspace at the base value keeps neither change: unresolved, and
    // blocking until accepted.
    let [base, ours, theirs] = [" @card(0..1)", " @card(0..2)", " @card(0..3)"].map(card);
    assert_eq!(
        refused(merge(&base, &ours, &theirs, &base)),
        [entry("owns person name @card", Unresolved(ModifyModify))]
    );
    assert_eq!(
        accepting(&base, &ours, &theirs, &base),
        [entry(
            "owns person name @card",
            accepted(Unresolved(ModifyModify))
        )]
    );
}

// Dropped non-conflicting changes.

#[test]
fn a_workspace_that_kept_one_head_is_refused_with_the_other_heads_changes() {
    // The ownership is re-added together with the type and value it needs,
    // so all three are dropped rather than structural.
    let base = "entity person;";
    let ours = "entity person; entity company;";
    let theirs = "entity person, owns name; attribute name, value string;";
    let result = merge(base, ours, theirs, ours);
    let error = result.as_ref().unwrap_err();
    let message = error.to_string();
    assert!(
        message.starts_with("migration_merge_dropped_change"),
        "{message}"
    );
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().as_str(), "migration_merge_dropped_change");
    assert_eq!(
        diagnostic.details().get("dropped"),
        Some(&DiagnosticDetailValue::Long(3))
    );
    assert_eq!(
        refused(result),
        [
            entry("type company", Kept(Ours)),
            entry("type name", Dropped(Theirs)),
            entry("value name", Dropped(Theirs)),
            entry("owns person name", Dropped(Theirs)),
        ]
    );
}

#[test]
fn a_removal_the_workspace_reverted_is_dropped_with_its_dependents() {
    let base = "entity person, owns name; attribute name, value string;";
    let ours = "entity person;";
    assert_eq!(
        refused(merge(base, ours, base, base)),
        [
            entry("type name", Dropped(Ours)),
            entry("value name", Dropped(Ours)),
            entry("owns person name", Dropped(Ours)),
        ]
    );
}

#[test]
fn a_redefinition_is_dropped_together_with_the_dependents_it_replaced() {
    // Ours retypes the attribute and so removes its string-only regex; the
    // workspace kept neither. Retyping alone would be invalid, but with the
    // regex removal it is keepable, so both are dropped.
    let base = "attribute code, value string @regex(\"^a\");";
    let ours = "attribute code, value integer;";
    assert_eq!(
        refused(merge(base, ours, base, base)),
        [
            entry("value code", Dropped(Ours)),
            entry("value code @regex", Dropped(Ours)),
        ]
    );
}

#[test]
fn changes_of_the_other_head_are_not_re_added_together() {
    // Ours removes the attribute, theirs starts owning it, and the workspace
    // took neither. Each change is keepable on its own, so both are dropped;
    // re-adding theirs with ours' removal would wrongly call it structural.
    let base = "entity person; attribute name, value string;";
    let ours = "entity person;";
    let theirs = "entity person, owns name; attribute name, value string;";
    assert_eq!(
        refused(merge(base, ours, theirs, base)),
        [
            entry("type name", Dropped(Ours)),
            entry("value name", Dropped(Ours)),
            entry("owns person name", Dropped(Theirs)),
        ]
    );
}

#[test]
fn a_change_both_heads_made_can_be_dropped() {
    let both = "entity person; entity company;";
    assert_eq!(
        refused(merge("entity person;", both, both, "entity person;")),
        [entry("type company", Dropped(Both))]
    );
}

#[test]
fn a_function_is_dropped_together_with_the_type_its_body_reads() {
    let base = "entity person;";
    let theirs = "entity person; entity company; \
                  fun company_count() -> integer: match $c isa company; return count($c);";
    assert_eq!(
        refused(merge(base, base, theirs, base)),
        [
            entry("type company", Dropped(Theirs)),
            entry("function company_count", Dropped(Theirs)),
        ]
    );
}

#[test]
fn a_dropped_required_capability_is_refused() {
    let base = "entity person;";
    let ours = schema(base);
    let mut capabilities = ours.required_capabilities().clone();
    capabilities.insert(CapabilityId::new("schema.doc-meta").unwrap());
    let sourced = ours
        .facts()
        .map(|fact| SourcedSchemaFact::new(fact.clone(), ours.source(&fact.id()).unwrap().clone()))
        .collect::<Vec<_>>();
    let ours = DeclaredSchema::from_facts(FormatVersion::V1, capabilities, sourced).unwrap();
    let result = merge_declared_schemas(
        &schema(base),
        &ours,
        &schema(base),
        &schema(base),
        &BTreeSet::new(),
        &context(),
    );
    assert_eq!(
        refused(result),
        [entry("capability schema.doc-meta", Dropped(Ours))]
    );
}

// Structural conflicts: one case per validator code.

#[test]
fn removed_type_used_by_the_other_heads_ownership_is_structural() {
    let base = "entity person; entity company; attribute name, value string;";
    let ours = "entity person; attribute name, value string;";
    let theirs = "entity person; entity company, owns name; attribute name, value string;";
    assert_eq!(
        clean(merge(base, ours, theirs, theirs)),
        [
            entry(
                "type company",
                structural(Ours, ErrorCode::UNKNOWN_SCHEMA_FACT_REFERENCE)
            ),
            entry("owns company name", Kept(Theirs)),
        ]
    );
}

#[test]
fn removed_value_type_needed_by_the_other_heads_ownership_blocks_until_accepted() {
    let base = "attribute name, value string; entity person;";
    let ours = "attribute name @abstract; entity person;";
    let theirs = "attribute name, value string; entity person, owns name;";
    let workspace = "attribute name @abstract, value string; entity person, owns name;";
    assert_eq!(
        accepting(base, ours, theirs, workspace),
        [
            entry(
                "value name",
                accepted(undecided(Ours, ErrorCode::SCHEMA_DELTA_MISSING_DEPENDENCY))
            ),
            entry("owns person name", Kept(Theirs)),
            entry("type name @abstract", Kept(Ours)),
        ]
    );
}

#[test]
fn opposite_subtype_edges_are_structural() {
    let base = "entity a; entity b;";
    let ours = "entity a sub b; entity b;";
    let theirs = "entity a; entity b sub a;";
    assert_eq!(
        accepting(base, ours, theirs, ours),
        [
            entry("sub a", Kept(Ours)),
            entry(
                "sub b",
                accepted(undecided(Theirs, ErrorCode::SCHEMA_INHERITANCE_CYCLE))
            ),
        ]
    );
}

#[test]
fn a_removed_parent_relation_under_a_specialization_blocks_until_accepted() {
    let base = "relation base, relates source; relation child sub base;";
    let ours = "relation base, relates source; relation child;";
    let theirs =
        "relation base, relates source; relation child sub base, relates origin as source;";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry(
                "sub child",
                accepted(undecided(Ours, ErrorCode::INVALID_ROLE_SPECIALIZATION))
            ),
            entry("relates child origin", Kept(Theirs)),
        ]
    );
}

#[test]
fn disjoint_specialization_cardinalities_are_structural() {
    let schema = |parent: &str, child: &str| {
        format!(
            "relation base, relates source @card({parent}); \
             relation child sub base, relates origin as source{child};"
        )
    };
    assert_eq!(
        accepting(
            &schema("0..10", ""),
            &schema("0..2", ""),
            &schema("0..10", " @card(5..6)"),
            &schema("0..10", " @card(5..6)"),
        ),
        [
            entry(
                "relates base source @card",
                accepted(undecided(
                    Ours,
                    ErrorCode::INCOMPATIBLE_SPECIALIZATION_CARDINALITY
                ))
            ),
            entry("relates child origin @card", Kept(Theirs)),
        ]
    );
}

#[test]
fn an_ordered_parent_ownership_under_an_unordered_redeclaration_blocks_until_accepted() {
    let base = "attribute tag, value string; entity base, owns tag; entity child sub base;";
    let ours = "attribute tag, value string; entity base, owns tag[]; entity child sub base;";
    let theirs =
        "attribute tag, value string; entity base, owns tag; entity child sub base, owns tag;";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry(
                "owns base tag",
                accepted(undecided(
                    Ours,
                    ErrorCode::INHERITED_OWNS_COLLECTION_MODE_CONFLICT
                ))
            ),
            entry("owns child tag", Kept(Theirs)),
        ]
    );
}

#[test]
fn an_ordered_parent_role_under_an_unordered_specialization_blocks_until_accepted() {
    let base = "relation base, relates source; relation child sub base;";
    let ours = "relation base, relates source[]; relation child sub base;";
    let theirs =
        "relation base, relates source; relation child sub base, relates origin as source;";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry(
                "relates base source",
                accepted(undecided(
                    Ours,
                    ErrorCode::SPECIALIZED_ROLE_COLLECTION_MODE_CONFLICT
                ))
            ),
            entry("relates child origin", Kept(Theirs)),
        ]
    );
}

#[test]
fn distinct_on_an_ownership_the_other_head_made_unordered_blocks_until_accepted() {
    let base = "attribute tag, value string; entity person, owns tag[];";
    let ours = "attribute tag, value string; entity person, owns tag[] @distinct;";
    let theirs = "attribute tag, value string; entity person, owns tag;";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry("owns person tag", Kept(Theirs)),
            entry(
                "owns person tag @distinct",
                accepted(undecided(
                    Ours,
                    ErrorCode::DISTINCT_REQUIRES_ORDERED_COLLECTION
                ))
            ),
        ]
    );
}

#[test]
fn key_beside_the_other_heads_cardinality_blocks_until_accepted() {
    let base = "attribute name, value string; entity person, owns name;";
    let ours = "attribute name, value string; entity person, owns name @key;";
    let theirs = "attribute name, value string; entity person, owns name @card(0..1);";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry(
                "owns person name @key",
                accepted(undecided(Ours, ErrorCode::KEY_ANNOTATION_CONFLICT))
            ),
            entry("owns person name @card", Kept(Theirs)),
        ]
    );
}

#[test]
fn a_value_type_change_under_the_other_heads_regex_blocks_until_accepted() {
    let base = "attribute code, value string;";
    let ours = "attribute code, value integer;";
    let theirs = "attribute code, value string @regex(\"^a\");";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry(
                "value code",
                accepted(undecided(Ours, ErrorCode::INVALID_ANNOTATION_VALUE_DOMAIN))
            ),
            entry("value code @regex", Kept(Theirs)),
        ]
    );
}

#[test]
fn a_value_type_moved_to_a_new_supertype_is_dropped_beside_the_other_heads_regex() {
    // Ours moves the value type to a new abstract supertype; the workspace
    // kept only theirs. Removing the direct value type alone would leave the
    // regex without a domain, but with the supertype it inherits one, so
    // every change of ours could have been kept.
    let base = "attribute name, value string; entity person, owns name;";
    let ours = "attribute label @abstract, value string; attribute name sub label; \
                entity person, owns name;";
    let theirs = "attribute name, value string; entity person, owns name @regex(\"^a\");";
    assert_eq!(
        refused(merge(base, ours, theirs, theirs)),
        [
            entry("type label", Dropped(Ours)),
            entry("sub name", Dropped(Ours)),
            entry("value label", Dropped(Ours)),
            entry("value name", Dropped(Ours)),
            entry("type label @abstract", Dropped(Ours)),
            entry("owns person name @regex", Kept(Theirs)),
        ]
    );
}

/// Pairs of changes one head made that are valid only together, with no
/// dependency edge between them, and one swap of annotations.
const LINKED_CHANGES: [(&str, &str); 4] = [
    (
        "attribute age, value integer @range(0..10); entity person, owns age @range(0..5);",
        "attribute age, value integer @range(100..200); entity person, owns age @range(150..160);",
    ),
    (
        "relation employment, relates member @card(0..10); \
         relation contract sub employment, relates signer as member @card(0..5); \
         entity person, plays employment:member, plays contract:signer;",
        "relation employment, relates member @card(20..30); \
         relation contract sub employment, relates signer as member @card(21..25); \
         entity person, plays employment:member, plays contract:signer;",
    ),
    (
        "attribute tag, value string; entity person, owns tag; entity employee sub person, owns tag;",
        "attribute tag, value string; entity person, owns tag[]; \
         entity employee sub person, owns tag[];",
    ),
    (
        "attribute name, value string; entity person, owns name @card(0..1);",
        "attribute name, value string; entity person, owns name @key;",
    ),
];

#[test]
fn a_workspace_at_the_base_drops_every_change_of_a_head_and_none_is_structural() {
    // The workspace equals the base and one head, so the other head's
    // schema is the workspace with every dropped change re-applied: each
    // change could have been kept.
    for (base, head) in LINKED_CHANGES {
        for report in [
            refused(merge(base, head, base, base)),
            refused(merge(base, base, head, base)),
        ] {
            assert!(!report.is_empty(), "{head}");
            for (key, outcome) in report {
                assert!(
                    matches!(outcome, Dropped(Ours | Theirs)),
                    "{key}: {outcome:?} in {head}"
                );
            }
        }
    }
}

#[test]
fn changes_valid_only_together_are_dropped_beside_a_structural_one() {
    // Ours narrows both ranges together and adds an ownership on the
    // company that theirs removed. The ownership cannot return; the two
    // ranges could, without it.
    let base = "attribute age, value integer @range(0..10); \
                entity person, owns age @range(0..5); entity company;";
    let ours = "attribute age, value integer @range(100..200); \
                entity person, owns age @range(150..160); entity company, owns age;";
    let theirs =
        "attribute age, value integer @range(0..10); entity person, owns age @range(0..5);";
    assert_eq!(
        refused(merge(base, ours, theirs, theirs)),
        [
            entry("type company", Kept(Theirs)),
            entry(
                "owns company age",
                structural(Ours, ErrorCode::UNKNOWN_SCHEMA_FACT_REFERENCE)
            ),
            entry("value age @range", Dropped(Ours)),
            entry("owns person age @range", Dropped(Ours)),
        ]
    );
}

/// Four specialization cardinalities that are valid only all together.
fn chained_cardinalities(cards: [&str; 4]) -> String {
    format!(
        "relation r0, relates m0 @card({}); relation r1 sub r0, relates m1 as m0 @card({}); \
         relation r2 sub r1, relates m2 as m1 @card({}); \
         relation r3 sub r2, relates m3 as m2 @card({});",
        cards[0], cards[1], cards[2], cards[3]
    )
}

#[test]
fn changes_needing_three_unlinked_partners_are_dropped_beside_impossible_ones() {
    // Each cardinality needs the other three, with no dependency edge
    // between them. The ownerships of the company theirs removed can never
    // return, so they leave the candidates before the four are tried together.
    let attributes = "attribute n1, value string; attribute n2, value string; \
                      attribute n3, value string;";
    let old = chained_cardinalities(["0..10", "0..9", "0..8", "0..7"]);
    let new = chained_cardinalities(["100..110", "101..109", "102..108", "103..107"]);
    let base = format!("{old} entity company; {attributes}");
    let ours = format!("{new} entity company, owns n1, owns n2, owns n3; {attributes}");
    let theirs = format!("{old} {attributes}");
    let report = refused(merge(&base, &ours, &theirs, &theirs));
    let outcomes = |prefix: &str| {
        report
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(_, outcome)| outcome.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(outcomes("relates "), vec![Dropped(Ours); 4]);
    assert_eq!(
        outcomes("owns company "),
        vec![structural(Ours, ErrorCode::UNKNOWN_SCHEMA_FACT_REFERENCE); 3]
    );
}

#[test]
fn changes_are_dropped_when_leaving_out_one_colliding_change_validates() {
    // Ours also keys an ownership theirs gave a cardinality: the key collides
    // with the workspace, so all of ours fails together; without the key,
    // the four cardinalities validate. Among five candidates the search
    // cannot prove the key impossible, so it stays undecided.
    let old = chained_cardinalities(["0..10", "0..9", "0..8", "0..7"]);
    let new = chained_cardinalities(["100..110", "101..109", "102..108", "103..107"]);
    let base = format!("{old} attribute code, value string; entity person, owns code;");
    let ours = format!("{new} attribute code, value string; entity person, owns code @key;");
    let theirs =
        format!("{old} attribute code, value string; entity person, owns code @card(0..5);");
    let report = refused(merge(&base, &ours, &theirs, &theirs));
    assert_eq!(
        report
            .iter()
            .filter(|(key, _)| key.starts_with("relates "))
            .map(|(_, outcome)| outcome.clone())
            .collect::<Vec<_>>(),
        vec![Dropped(Ours); 4]
    );
    assert!(report.contains(&entry(
        "owns person code @key",
        undecided(Ours, ErrorCode::KEY_ANNOTATION_CONFLICT)
    )));
}

/// Ours narrows both ranges (valid only together, with no dependency edge)
/// and makes the ownership unordered, which collides with theirs
/// `@distinct`. The workspace keeps theirs.
const HELD_COLLIDER: [&str; 3] = [
    "attribute age, value integer @range(0..10); entity person, owns age[] @range(0..5);",
    "attribute age, value integer @range(100..200); entity person, owns age @range(150..160);",
    "attribute age, value integer @range(0..10); entity person, owns age[] @range(0..5) @distinct;",
];

#[test]
fn ranges_are_dropped_when_leaving_out_the_held_ownership_change_validates() {
    // The owns range is connected to its ownership, a value change of a fact
    // the workspace holds; leaving that one change out, theirs plus both
    // ranges validates.
    let [base, ours, theirs] = HELD_COLLIDER;
    assert_eq!(
        refused(merge(base, ours, theirs, theirs)),
        [
            entry(
                "owns person age",
                undecided(Ours, ErrorCode::DISTINCT_REQUIRES_ORDERED_COLLECTION)
            ),
            entry("value age @range", Dropped(Ours)),
            entry("owns person age @distinct", Kept(Theirs)),
            entry("owns person age @range", Dropped(Ours)),
        ]
    );
}

#[test]
fn named_drops_are_accepted_and_every_other_one_still_blocks() {
    let [base, ours, theirs] = HELD_COLLIDER;
    let Err(MigrationMergeError::Refused(report)) = merge(base, ours, theirs, theirs) else {
        panic!("the workspace drops changes it could keep");
    };
    let keys = |outcome: fn(&SchemaMergeOutcome) -> bool| {
        report
            .entries()
            .iter()
            .filter(|entry| outcome(entry.outcome()))
            .map(|entry| entry.key().to_string())
            .collect::<BTreeSet<_>>()
    };
    let undecided_keys = keys(|outcome| matches!(outcome, SchemaMergeOutcome::Undecided { .. }));
    let blocking =
        keys(|outcome| matches!(outcome, Dropped(_) | SchemaMergeOutcome::Undecided { .. }));
    let accepting = |accepted: &BTreeSet<String>| {
        merge_declared_schemas(
            &schema(base),
            &schema(ours),
            &schema(theirs),
            &schema(theirs),
            accepted,
            &context(),
        )
    };

    // Accepting the undecided change alone leaves both ranges blocking.
    let still = refused(accepting(&undecided_keys));
    assert!(still.contains(&entry(
        "owns person age",
        accepted(undecided(
            Ours,
            ErrorCode::DISTINCT_REQUIRES_ORDERED_COLLECTION
        ))
    )));
    assert_eq!(
        still
            .iter()
            .filter(|(_, outcome)| *outcome == Dropped(Ours))
            .count(),
        2
    );

    let accepted = clean(accepting(&blocking));
    assert_eq!(
        accepted
            .iter()
            .filter(|(_, outcome)| matches!(outcome, SchemaMergeOutcome::Accepted(_)))
            .count(),
        3
    );

    // An unknown key, or one in another spelling, is refused with the
    // nearest blocking keys.
    for wrong in ["declaration nobody", r#"{"kind":"owns","value":"age"}"#] {
        let mut unknown = blocking.clone();
        unknown.insert(wrong.to_owned());
        match accepting(&unknown) {
            Err(MigrationMergeError::Contract(diagnostic)) => {
                assert_eq!(
                    diagnostic.code().as_str(),
                    "migration_merge_unknown_accepted_drop"
                );
                let Some(DiagnosticDetailValue::Text(hint)) = diagnostic.details().get("hint")
                else {
                    panic!("the nearest keys are quoted: {diagnostic:?}");
                };
                assert!(
                    hint.starts_with("the nearest blocking keys are: `"),
                    "{hint}"
                );
            }
            other => panic!("an unknown accepted key is refused, got {other:?}"),
        }
    }
}

#[test]
fn a_change_is_dropped_when_only_its_connected_value_change_collides() {
    // The cardinality needs the ownership, which the workspace holds; the
    // ownership's own change (unordered) collides with theirs `@distinct`.
    // Without that value change the cardinality validates, so it is dropped.
    let base = "attribute tag, value string; entity person, owns tag[];";
    let ours = "attribute tag, value string; entity person, owns tag @card(0..3);";
    let theirs = "attribute tag, value string; entity person, owns tag[] @distinct;";
    let report = refused(merge(base, ours, theirs, theirs));
    assert!(
        report.contains(&entry("owns person tag @card", Dropped(Ours))),
        "{report:?}"
    );
    assert!(
        report.contains(&entry(
            "owns person tag",
            undecided(Ours, ErrorCode::DISTINCT_REQUIRES_ORDERED_COLLECTION)
        )),
        "{report:?}"
    );
}

#[test]
fn an_attribute_range_wider_than_the_other_heads_ownership_range_blocks_until_accepted() {
    let base = "attribute age, value integer; entity person, owns age;";
    let ours = "attribute age, value integer @range(0..150); entity person, owns age;";
    let theirs = "attribute age, value integer; entity person, owns age @range(0..200);";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry(
                "value age @range",
                accepted(undecided(Ours, ErrorCode::OWNS_CONSTRAINT_NOT_NARROWING))
            ),
            entry("owns person age @range", Kept(Theirs)),
        ]
    );
}

#[test]
fn a_removed_type_read_by_the_other_heads_function_blocks_until_accepted() {
    let base = "entity person; entity company;";
    let ours = "entity person;";
    let theirs = "entity person; entity company; \
                  fun company_count() -> integer: match $c isa company; return count($c);";
    assert_eq!(
        accepting(base, ours, theirs, theirs),
        [
            entry(
                "type company",
                accepted(undecided(
                    Ours,
                    ErrorCode::SCHEMA_DELTA_MISSING_FUNCTION_REFERENCE
                ))
            ),
            entry("function company_count", Kept(Theirs)),
        ]
    );
}

#[test]
fn an_invalid_workspace_is_a_contract_error() {
    let head = "entity person;";
    let invalid = "entity person; fun broken() -> integer: match $c isa company; return count($c);";
    match merge(head, head, head, invalid) {
        Err(MigrationMergeError::Contract(diagnostic)) => assert_eq!(
            diagnostic.code().as_str(),
            "schema_delta_missing_function_reference"
        ),
        other => panic!("expected a contract error, got {other:?}"),
    }
}

#[test]
fn a_schema_with_one_label_of_two_kinds_is_a_contract_error() {
    // The workspace assembler refuses this, but replayed history states are
    // built from facts directly, which accepts it.
    let span = SourceSpan::new(DocumentId::new("merge.tql").unwrap(), 0, 1, 1, 1, 1, 2).unwrap();
    let facts = [TypeKind::Entity, TypeKind::Attribute].map(|kind| {
        let id = TypeId::new(kind, "thing").unwrap();
        SourcedSchemaFact::new(SchemaFact::Type(TypeFact::new(id).unwrap()), span.clone())
    });
    let ambiguous =
        DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), facts).unwrap();
    let head = schema("entity person;");
    match merge_declared_schemas(
        &ambiguous,
        &head,
        &head,
        &head,
        &BTreeSet::new(),
        &context(),
    ) {
        Err(MigrationMergeError::Contract(diagnostic)) => {
            assert_eq!(diagnostic.code().as_str(), "migration_merge_ambiguous_key");
        }
        other => panic!("expected a contract error, got {other:?}"),
    }
}

// Merge-base selection.

fn id(name: &str) -> MigrationId {
    MigrationId::from_components(
        MigrationAppLabel::new("example").unwrap(),
        MigrationName::new(name).unwrap(),
    )
}

fn manifest(
    name: &str,
    parents: &[&str],
    source: &str,
    target: &str,
) -> VerifiedSchemaMigrationManifest {
    let (source, target, context) = (schema(source), schema(target), context());
    let delta = diff_managed(&source, &target, &context).unwrap();
    let reverse = inverse_delta(&delta).unwrap();
    let step = SchemaDeltaStep::new(
        MigrationStepId::new(format!("step-{name}")).unwrap(),
        delta,
        Some(reverse),
    )
    .unwrap();
    let parents = parents.iter().map(|parent| id(parent)).collect();
    let draft = SchemaMigrationDraft::new(id(name), parents, vec![step]).unwrap();
    build_verified_manifest(draft, (&source, &context)).unwrap()
}

#[test]
fn the_merge_base_is_the_latest_common_ancestor() {
    let graph = MigrationHistoryGraph::from_verified([
        manifest("0001_root", &[], "", "entity a;"),
        manifest(
            "0002_left",
            &["0001_root"],
            "entity a;",
            "entity a; entity l;",
        ),
        manifest(
            "0003_left",
            &["0002_left"],
            "entity a; entity l;",
            "entity a; entity l; entity m;",
        ),
        manifest(
            "0002_right",
            &["0001_root"],
            "entity a;",
            "entity a; entity r;",
        ),
    ])
    .unwrap();
    let base = MigrationMergeBase::Migration(id("0001_root"));
    assert_eq!(
        serde_json::to_value(&base).unwrap(),
        serde_json::json!({"kind": "migration", "sources": ["example/0001_root"]})
    );
    assert_eq!(
        graph
            .merge_base(&id("0003_left"), &id("0002_right"))
            .unwrap(),
        base
    );
    assert_eq!(
        graph
            .merge_base(&id("0002_right"), &id("0003_left"))
            .unwrap(),
        base
    );
    // An ancestor is its own merge base with any descendant.
    assert_eq!(
        graph
            .merge_base(&id("0003_left"), &id("0002_left"))
            .unwrap(),
        MigrationMergeBase::Migration(id("0002_left"))
    );
    let error = graph
        .merge_base(&id("0003_left"), &id("9999_absent"))
        .unwrap_err();
    assert_eq!(error.code().as_str(), "migration_merge_unknown_head");
}

#[test]
fn heads_without_a_common_ancestor_merge_from_genesis() {
    let graph = MigrationHistoryGraph::from_verified([
        manifest("0001_left", &[], "", "entity l;"),
        manifest("0001_right", &[], "", "entity r;"),
    ])
    .unwrap();
    assert_eq!(
        graph
            .merge_base(&id("0001_left"), &id("0001_right"))
            .unwrap(),
        MigrationMergeBase::Genesis
    );
    assert_eq!(
        serde_json::to_value(MigrationMergeBase::Genesis).unwrap(),
        serde_json::json!({"kind": "genesis", "sources": []})
    );
}

#[test]
fn criss_cross_bases_must_reach_one_schema() {
    // Both heads merge one path from each root; a merge's parents converge,
    // but the roots themselves may reach different schemas.
    let history = |second_root: &str| {
        let (left, right) = (
            "entity x; entity y; entity l;",
            "entity x; entity y; entity r;",
        );
        MigrationHistoryGraph::from_verified([
            manifest("0001_x", &[], "", "entity x;"),
            manifest("0001_y", &[], "", second_root),
            manifest("0002_lx", &["0001_x"], "entity x;", left),
            manifest("0002_ly", &["0001_y"], second_root, left),
            manifest("0002_rx", &["0001_x"], "entity x;", right),
            manifest("0002_ry", &["0001_y"], second_root, right),
            manifest(
                "0003_left",
                &["0002_lx", "0002_ly"],
                left,
                "entity x; entity y; entity l; entity m;",
            ),
            manifest(
                "0003_right",
                &["0002_rx", "0002_ry"],
                right,
                "entity x; entity y; entity r; entity s;",
            ),
        ])
        .unwrap()
    };
    let error = history("entity y;")
        .merge_base(&id("0003_left"), &id("0003_right"))
        .unwrap_err();
    assert_eq!(error.code().as_str(), "migration_merge_ambiguous_base");
    assert_eq!(
        error.details().get("candidates"),
        Some(&DiagnosticDetailValue::TextList(vec![
            "example/0001_x".to_owned(),
            "example/0001_y".to_owned()
        ]))
    );
    assert_eq!(
        history("entity x;")
            .merge_base(&id("0003_left"), &id("0003_right"))
            .unwrap(),
        MigrationMergeBase::Migration(id("0001_x"))
    );
}

#[test]
fn a_change_kept_only_with_the_other_heads_dropped_change_blocks() {
    // Ours moves b and the ownership range, theirs moves a and makes x a
    // subtype of b. The workspace keeps both attribute ranges but reverts
    // `x sub b` and the ownership range: theirs' subtype edge with ours'
    // range validates, so neither may be lost without an accept.
    let attributes = |a: &str, b: &str, sup: &str| {
        format!(
            "attribute a @abstract, value integer @range({a}); \
             attribute b @abstract, value integer @range({b}); attribute x sub {sup};"
        )
    };
    let base = format!(
        "{} entity p, owns x @range(0..50);",
        attributes("0..100", "0..100", "a")
    );
    let ours = format!(
        "{} entity p, owns x @range(60..70);",
        attributes("0..100", "55..100", "a")
    );
    let theirs = format!(
        "{} entity p, owns x @range(0..50);",
        attributes("0..55", "0..100", "b")
    );
    let workspace = format!(
        "{} entity p, owns x @range(0..50);",
        attributes("0..55", "55..100", "a")
    );
    let report = refused(merge(&base, &ours, &theirs, &workspace));
    for key in ["sub x", "owns p x @range"] {
        let (_, outcome) = report.iter().find(|(name, _)| name == key).unwrap();
        assert!(
            matches!(outcome, Dropped(_) | SchemaMergeOutcome::Undecided { .. }),
            "{key}: {report:?}"
        );
    }
}

#[test]
fn a_redefinition_that_drops_its_specialization_frees_the_removed_role() {
    // Ours removes r0:m0 and redefines r1:m1 without `as m0`. Theirs (the
    // workspace) adds r2 specializing r1:m1. Removing m0 is feasible: the
    // workspace's r1:m1 needs it only by value, and ours' redefinition of
    // r1:m1 no longer does; together they validate.
    let base =
        "relation r0, relates m0, relates k; relation r1 sub r0, relates m1 as m0 @card(0..3);";
    let ours = "relation r0, relates k; relation r1 sub r0, relates m1 @card(5..9);";
    let theirs = format!("{base} relation r2 sub r1, relates m2 as m1 @card(0..2);");
    let report = refused(merge(base, ours, &theirs, &theirs));
    assert!(
        report.contains(&entry("relates r0 m0", Dropped(Ours))),
        "{report:?}"
    );
    assert!(
        report.contains(&entry("relates r1 m1", Dropped(Ours))),
        "{report:?}"
    );
}

/// Every key kind the merge produces has one text spelling, which parses
/// back to the same key. Labels need no escaping: the label grammar admits
/// no space, `.`, `:`, `@` or parenthesis, so Unicode and hyphenated labels
/// round-trip as written.
#[test]
fn every_key_kind_prints_and_parses_one_spelling() {
    use type_bridge_contract::id::{AttributeId, FunctionId, Label, RoleId};
    use type_bridge_contract::schema::{
        AnnotationFactId, AnnotationKindId, AnnotationSubjectId, OwnsFactId, PlaysFactId,
        RelatesFactId, SubFactId, ValueFactId,
    };

    let entity = |label: &str| TypeId::new(TypeKind::Entity, label).unwrap();
    let relation = |label: &str| TypeId::new(TypeKind::Relation, label).unwrap();
    let owns = OwnsFactId::new(entity("person"), AttributeId::new("nick-name").unwrap()).unwrap();
    let relates = RelatesFactId::new(
        relation("employment"),
        RoleId::new("employment", "employee").unwrap(),
    )
    .unwrap();
    let plays = PlaysFactId::new(
        relation("größe"),
        RoleId::new("employment", "employee").unwrap(),
    )
    .unwrap();
    let sub = SubFactId::new(entity("employee"), entity("person")).unwrap();
    let annotation = |subject, kind| {
        SchemaMergeKey::Fact(SchemaFactId::Annotation(AnnotationFactId::new(
            subject, kind,
        )))
    };
    let cases = vec![
        (
            SchemaMergeKey::Declaration(Label::new("company").unwrap()),
            "declaration company",
        ),
        (SchemaMergeKey::Sub(entity("x")), "sub entity x"),
        (
            SchemaMergeKey::Sub(TypeId::new(TypeKind::Attribute, "full-name").unwrap()),
            "sub attribute full-name",
        ),
        (
            SchemaMergeKey::Capability(CapabilityId::new("schema.doc-meta").unwrap()),
            "capability schema.doc-meta",
        ),
        (
            SchemaMergeKey::Fact(SchemaFactId::Value(ValueFactId::new(
                AttributeId::new("name").unwrap(),
            ))),
            "value name",
        ),
        (
            SchemaMergeKey::Fact(SchemaFactId::Owns(owns.clone())),
            "owns entity person.nick-name",
        ),
        (
            SchemaMergeKey::Fact(SchemaFactId::Relates(relates.clone())),
            "relates employment:employee",
        ),
        (
            SchemaMergeKey::Fact(SchemaFactId::Plays(plays.clone())),
            "plays relation größe employment:employee",
        ),
        (
            SchemaMergeKey::Fact(SchemaFactId::Function(FunctionId::new("count").unwrap())),
            "function count",
        ),
        (
            annotation(
                AnnotationSubjectId::Type(TypeId::new(TypeKind::Struct, "point").unwrap()),
                AnnotationKindId::Doc,
            ),
            "annotation type struct point @doc",
        ),
        (
            annotation(
                AnnotationSubjectId::Sub(sub),
                AnnotationKindId::meta("owner").unwrap(),
            ),
            "annotation sub entity employee person @meta(owner)",
        ),
        (
            annotation(
                AnnotationSubjectId::Value(ValueFactId::new(AttributeId::new("age").unwrap())),
                AnnotationKindId::Range,
            ),
            "annotation value age @range",
        ),
        (
            annotation(
                AnnotationSubjectId::Relates(relates),
                AnnotationKindId::Card,
            ),
            "annotation relates employment:employee @card",
        ),
        (
            annotation(AnnotationSubjectId::Plays(plays), AnnotationKindId::Card),
            "annotation plays relation größe employment:employee @card",
        ),
        (
            annotation(
                AnnotationSubjectId::Function(FunctionId::new("count").unwrap()),
                AnnotationKindId::Doc,
            ),
            "annotation function count @doc",
        ),
    ];
    let mut cases = cases
        .into_iter()
        .map(|(key, text)| (key, text.to_owned()))
        .collect::<Vec<_>>();
    for (kind, text) in [
        (AnnotationKindId::Abstract, "abstract"),
        (AnnotationKindId::Independent, "independent"),
        (AnnotationKindId::Key, "key"),
        (AnnotationKindId::Unique, "unique"),
        (AnnotationKindId::Distinct, "distinct"),
        (AnnotationKindId::Card, "card"),
        (AnnotationKindId::Regex, "regex"),
        (AnnotationKindId::Range, "range"),
        (AnnotationKindId::Values, "values"),
        (AnnotationKindId::Doc, "doc"),
    ] {
        cases.push((
            annotation(AnnotationSubjectId::Owns(owns.clone()), kind),
            format!("annotation owns entity person.nick-name @{text}"),
        ));
    }
    for (key, text) in cases {
        assert_eq!(key.to_string(), text);
        assert_eq!(text.parse::<SchemaMergeKey>().unwrap(), key, "{text}");
    }
    for malformed in [
        r#"{"kind":"value","value":"name"}"#,
        "value",
        "value na me",
        "owns person.nickname",
        "relates employment",
        "annotation value age @bogus",
        "sub entity x y",
        "declaration",
    ] {
        let error = malformed.parse::<SchemaMergeKey>().unwrap_err();
        assert_eq!(
            error.code().as_str(),
            "migration_merge_unknown_accepted_drop",
            "{malformed}"
        );
    }
}

/// Whether `key` blocks in `report` (dropped or undecided), as a change that
/// depends on an unresolved conflict must.
fn blocks_on_its_own(report: &[(String, SchemaMergeOutcome)], key: &str) -> bool {
    report.iter().any(|(name, outcome)| {
        name == key && matches!(outcome, Dropped(_) | SchemaMergeOutcome::Undecided { .. })
    })
}

#[test]
fn changes_needing_an_unresolved_declaration_block_after_it_is_accepted() {
    // Both heads add `company` with different kinds; the workspace keeps
    // neither. The ownership and the role need `company`, which a
    // resolution could supply, so they are not structural, and accepting
    // the conflict alone still refuses and names them.
    let base = "attribute name, value string;";
    let ours = format!("{base} entity company, owns name;");
    let theirs = format!("{base} relation company, relates member;");
    let report = refused(merge(base, &ours, &theirs, base));
    assert!(
        report.contains(&entry("type company", Unresolved(AddAdd))),
        "{report:?}"
    );
    for key in ["owns company name", "relates company member"] {
        assert!(blocks_on_its_own(&report, key), "{key}: {report:?}");
    }
    let result = merge_declared_schemas(
        &schema(base),
        &schema(&ours),
        &schema(&theirs),
        &schema(base),
        &BTreeSet::from(["declaration company".to_owned()]),
        &context(),
    );
    let report = refused(result);
    assert!(
        report.contains(&entry("type company", accepted(Unresolved(AddAdd)))),
        "{report:?}"
    );
    for key in ["owns company name", "relates company member"] {
        assert!(blocks_on_its_own(&report, key), "{key}: {report:?}");
    }
}

#[test]
fn a_removal_whose_dependent_is_an_unresolved_conflict_is_not_structural() {
    // Ours orders the ownership, theirs removes it with `name`: the
    // ownership is unresolved, so theirs' removal of `name` is not proven
    // impossible (the workspace may resolve it to theirs).
    let base = "attribute name, value string; entity company, owns name;";
    let ours = "attribute name, value string; entity company, owns name[];";
    let report = refused(merge(base, ours, "entity company;", base));
    assert!(
        report.contains(&entry("owns company name", Unresolved(ModifyDelete))),
        "{report:?}"
    );
    assert!(blocks_on_its_own(&report, "type name"), "{report:?}");
}

#[test]
fn a_role_removal_freed_by_an_unresolved_specialization_is_not_structural() {
    // Ours moves `r1:m1` to specialize `k0`; theirs removes `m0` and the
    // specialization. `r1:m1` is unresolved, so removing `m0` is not proven
    // impossible.
    let base = "relation r0, relates m0, relates k0; relation r1 sub r0, relates m1 as m0;";
    let ours = "relation r0, relates m0, relates k0; relation r1 sub r0, relates m1 as k0;";
    let theirs = "relation r0, relates k0; relation r1 sub r0, relates m1;";
    let report = refused(merge(base, ours, theirs, base));
    assert!(
        report.contains(&entry("relates r1 m1", Unresolved(ModifyModify))),
        "{report:?}"
    );
    assert!(blocks_on_its_own(&report, "relates r0 m0"), "{report:?}");
}
