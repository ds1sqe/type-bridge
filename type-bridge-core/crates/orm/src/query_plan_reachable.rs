//! Bounded reachability inside `not` and inside an `or` branch, as raw
//! TypeQL answers it: the towns a road network leaves out or reaches.
//! A nested hop disjunction keeps its hidden names apart from the root's.

use super::{lower_inner, tql};
use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration_assertion::{BindingId, ValueComparator};
use type_bridge_contract::query_plan::{PlanBuilder, QueryOperand, QueryPlan};
use type_bridge_contract::schema::{DeclaredSchema, DocumentId};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_schema::{
    ManagedDeltaContext, SchemaDocumentSet, managed_schema_state, normalize_documents,
};

const SOURCE: &str = "format: typebridge.schema/v2
attributes:
  name: { value: string }
entities:
  town:
    owns: { name: { key: true } }
relations:
  road:
    relates: { origin: {}, destination: {} }
plays:
  town:
    road:
      origin: {}
      destination: {}
";

fn declared() -> DeclaredSchema {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("roads.yaml").unwrap(), SOURCE)]).unwrap();
    normalize_documents(&documents).unwrap()
}

fn role(name: &str) -> RoleId {
    RoleId::new("road", name).unwrap()
}

/// Every town and its name, from the town named `from`; `condition` adds
/// the reachability under test, then the plan returns the town names.
fn from_ada(
    condition: impl FnOnce(&mut PlanBuilder, BindingId, BindingId, BindingId),
) -> QueryPlan {
    let declared = declared();
    let town = TypeId::new(TypeKind::Entity, "town").unwrap();
    let name = AttributeId::new("name").unwrap();
    let mut plan = PlanBuilder::new();
    let source = plan.exact(town.clone());
    let source_name = plan.field(source, name.clone());
    plan.compare(
        QueryOperand::Binding {
            binding: source_name,
        },
        ValueComparator::Equal,
        text("ada"),
    );
    let target = plan.exact(town);
    let target_name = plan.field(target, name);
    condition(&mut plan, source, target, target_name);
    plan.returning(vec![target_name]);
    let context = ManagedDeltaContext::new(
        ManagedScopeId::new("roads").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        CapabilitySet::new(),
    );
    let semantics = managed_schema_state(&declared, &context)
        .unwrap()
        .managed_semantic_schema()
        .clone();
    plan.build(&declared, semantics).unwrap()
}

fn text(value: &str) -> QueryOperand {
    QueryOperand::Literal {
        value: CanonicalValue::String(CanonicalString::new(value).unwrap()),
    }
}

fn road(
    plan: &mut PlanBuilder,
    source: BindingId,
    target: BindingId,
    depth: std::ops::RangeInclusive<u8>,
) {
    plan.reachable(
        source,
        target,
        TypeId::new(TypeKind::Relation, "road").unwrap(),
        role("origin"),
        role("destination"),
        depth,
    );
}

fn lowered(plan: &QueryPlan) -> String {
    tql::render(&lower_inner(plan, false, false).unwrap().query).unwrap()
}

/// The match every plan opens with: Ada and any town, each with its name.
const FROM_ADA: &str = "match $town isa! town; $town_2 isa! town; $town has name $town_name; \
                        $town_2 has name $town_2_name;";

fn dana(plan: &mut PlanBuilder, target_name: BindingId) {
    plan.compare(
        QueryOperand::Binding {
            binding: target_name,
        },
        ValueComparator::Equal,
        text("dana"),
    );
}

#[test]
fn towns_no_single_road_leads_to_from_ada() {
    let plan = from_ada(|plan, source, target, _| {
        plan.not();
        road(plan, source, target, 1..=1);
        plan.end();
    });
    assert_eq!(
        lowered(&plan),
        format!(
            "given $name: string; {FROM_ADA} $town_name == $name; \
             not {{ (origin: $town, destination: $town_2) isa! road; \n}}; select $town_2_name;"
        )
    );
}

#[test]
fn towns_out_of_reach_within_two_roads_from_ada() {
    // The zero-hop witness and the hop take the negation's path, `5n_`.
    let plan = from_ada(|plan, source, target, _| {
        plan.not();
        road(plan, source, target, 0..=2);
        plan.end();
    });
    assert_eq!(
        lowered(&plan),
        format!(
            "given $name: string; {FROM_ADA} $town_name == $name; not {{ \
             {{ $R5n_0z0 isa! town; $town is $R5n_0z0; $town_2 is $R5n_0z0; }} or \
             {{ (origin: $town, destination: $town_2) isa! road; }} or \
             {{ (origin: $town, destination: $R5n_0l2h1) isa! road; \
             (origin: $R5n_0l2h1, destination: $town_2) isa! road; }}; \n}}; \
             select $town_2_name;"
        )
    );
}

#[test]
fn towns_one_road_from_ada_or_named_dana() {
    let plan = from_ada(|plan, source, target, target_name| {
        plan.or();
        road(plan, source, target, 1..=1);
        plan.or_branch();
        dana(plan, target_name);
        plan.end();
    });
    assert_eq!(
        lowered(&plan),
        format!(
            "given $name: string, $name_2: string; {FROM_ADA} $town_name == $name; \
             {{ (origin: $town, destination: $town_2) isa! road; }} or \
             {{ $town_2_name == $name_2; }}; select $town_2_name;"
        )
    );
}

#[test]
fn towns_within_two_roads_of_ada_or_named_dana() {
    let plan = from_ada(|plan, source, target, target_name| {
        plan.or();
        road(plan, source, target, 0..=2);
        plan.or_branch();
        dana(plan, target_name);
        plan.end();
    });
    assert_eq!(
        lowered(&plan),
        format!(
            "given $name: string, $name_2: string; {FROM_ADA} $town_name == $name; {{ \
             {{ $R5o0_0z0 isa! town; $town is $R5o0_0z0; $town_2 is $R5o0_0z0; }} or \
             {{ (origin: $town, destination: $town_2) isa! road; }} or \
             {{ (origin: $town, destination: $R5o0_0l2h1) isa! road; \
             (origin: $R5o0_0l2h1, destination: $town_2) isa! road; }}; }} or \
             {{ $town_2_name == $name_2; }}; select $town_2_name;"
        )
    );
}

#[test]
fn towns_two_roads_from_ada_or_to_her_keep_each_branch_hops_apart() {
    // Each branch's reachability is the first pattern of its branch: only
    // the branch path tells their middle towns apart.
    let plan = from_ada(|plan, source, target, _| {
        plan.or();
        road(plan, source, target, 2..=2);
        plan.or_branch();
        road(plan, target, source, 2..=2);
        plan.end();
    });
    assert_eq!(
        lowered(&plan),
        format!(
            "given $name: string; {FROM_ADA} $town_name == $name; \
             {{ (origin: $town, destination: $R5o0_0l2h1) isa! road; \
             (origin: $R5o0_0l2h1, destination: $town_2) isa! road; }} or \
             {{ (origin: $town_2, destination: $R5o1_0l2h1) isa! road; \
             (origin: $R5o1_0l2h1, destination: $town) isa! road; }}; select $town_2_name;"
        )
    );
}

#[test]
fn a_root_reachability_keeps_its_names_beside_a_negated_one() {
    // Towns within two roads of Ada that no one or two roads reach: Ada
    // herself. The root spells its hops as it always has.
    let plan = from_ada(|plan, source, target, _| {
        road(plan, source, target, 0..=2);
        plan.not();
        road(plan, source, target, 1..=2);
        plan.end();
    });
    assert_eq!(
        lowered(&plan),
        format!(
            "given $name: string; {FROM_ADA} \
             {{ $R4z0 isa! town; $town is $R4z0; $town_2 is $R4z0; }} or \
             {{ (origin: $town, destination: $town_2) isa! road; }} or \
             {{ (origin: $town, destination: $R4l2h1) isa! road; \
             (origin: $R4l2h1, destination: $town_2) isa! road; }}; \
             $town_name == $name; not {{ \
             {{ (origin: $town, destination: $town_2) isa! road; }} or \
             {{ (origin: $town, destination: $R6n_0l2h1) isa! road; \
             (origin: $R6n_0l2h1, destination: $town_2) isa! road; }}; \n}}; \
             select $town_2_name;"
        )
    );
}
