//! The shop: stores list items, each listing with its stock. Shared by the
//! plan stage-order and write-block lowering tests, the live shelf test and
//! the live optional write block stories.
#![allow(dead_code)]

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration_assertion::{
    AssertionBinding, AssertionRolePlayer, BindingId, QueryVariable, ValueComparator,
};
use type_bridge_contract::query_plan::{
    AttachItem, DeleteItem, InputColumn, InputRow, Operation, OrderDirection, OrderTerm, Pattern,
    PlanBuilder, PlanSpec, QueryOperand, QueryOutput, QueryPattern, QueryPlan, Reducer, Site,
    Stage, WriteReturns,
};
use type_bridge_contract::schema::{DeclaredSchema, DocumentId, OwnsFactId};
use type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_schema::{
    ManagedDeltaContext, SchemaDocumentSet, managed_schema_state, normalize_documents,
};

/// The shop schema, as TypeDB receives it.
pub const SCHEMA_TYPEQL: &str = "define
attribute name, value string; attribute price, value integer; attribute stock, value integer;
entity store, owns name @key, plays listing:seller;
entity item, owns name @key, owns price @card(0..1), plays listing:product;
relation listing, relates seller, relates product, owns stock @card(0..1);";

/// The same schema as the plans validate it.
pub const SOURCE: &str = "format: typebridge.schema/v2
attributes:
  name: { value: string }
  price: { value: integer }
  stock: { value: integer }
entities:
  store:
    owns: { name: { key: true } }
  item:
    owns: { name: { key: true }, price: {} }
relations:
  listing:
    relates: { seller: {}, product: {} }
    owns: { stock: {} }
plays:
  store:
    listing:
      seller: {}
  item:
    listing:
      product: {}
";

/// B-bay is out of Coke, iced tea, Paperback and gift cards (which have no
/// price) and has chips; A-mart is out of Paperback too.
pub const SEED: &str = r#"insert
$bay isa store, has name "B-bay"; $mart isa store, has name "A-mart";
$coke isa item, has name "Coke", has price 19;
$tea isa item, has name "Iced tea", has price 15;
$book isa item, has name "Paperback", has price 12;
$chips isa item, has name "Chips", has price 25;
$gift isa item, has name "Gift card";
$l1 isa listing, links (seller: $bay, product: $coke), has stock 0;
$l2 isa listing, links (seller: $bay, product: $tea), has stock 0;
$l3 isa listing, links (seller: $bay, product: $book), has stock 0;
$l4 isa listing, links (seller: $bay, product: $chips), has stock 3;
$l5 isa listing, links (seller: $bay, product: $gift), has stock 0;
$l6 isa listing, links (seller: $mart, product: $book), has stock 0;"#;

/// Each listing as `store/item stock`, sorted, to compare stored state.
pub const LISTINGS: &str = "match $l isa listing, links (seller: $s, product: $i), has stock $k; \
                            $s has name $sn; $i has name $in; select $sn, $in, $k;";

pub fn declared() -> DeclaredSchema {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("shop.yaml").unwrap(), SOURCE)]).unwrap();
    normalize_documents(&documents).unwrap()
}

pub fn semantics(declared: &DeclaredSchema) -> ManagedSemanticSchemaFingerprint {
    let context = ManagedDeltaContext::new(
        ManagedScopeId::new("plan-shop").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        CapabilitySet::new(),
    );
    managed_schema_state(declared, &context)
        .unwrap()
        .managed_semantic_schema()
        .clone()
}

pub fn entity(name: &str) -> TypeId {
    TypeId::new(TypeKind::Entity, name).unwrap()
}
pub fn listing_type() -> TypeId {
    TypeId::new(TypeKind::Relation, "listing").unwrap()
}
pub fn attribute(name: &str) -> AttributeId {
    AttributeId::new(name).unwrap()
}
pub fn role(name: &str) -> RoleId {
    RoleId::new("listing", name).unwrap()
}
pub fn value(binding: BindingId) -> QueryOperand {
    QueryOperand::Binding { binding }
}

/// B-bay's listings and their items, the price required or optional.
pub struct Shelf {
    pub plan: PlanBuilder,
    pub listing: BindingId,
    pub item: BindingId,
    pub price: BindingId,
}

pub fn bay_listings(out_of_stock: bool, optional_price: bool) -> Shelf {
    let mut plan = PlanBuilder::new();
    let listing = plan.exact(listing_type());
    let store = plan.exact(entity("store"));
    let item = plan.exact(entity("item"));
    plan.links(listing, role("seller"), store)
        .links(listing, role("product"), item);
    let store_name = plan.field(store, attribute("name"));
    let bay = plan.bind_value(
        Site::new(store, "name"),
        CanonicalValue::String(CanonicalString::new("B-bay").unwrap()),
    );
    plan.compare(value(store_name), ValueComparator::Equal, bay);
    if out_of_stock {
        let stock = plan.field(listing, attribute("stock"));
        plan.compare(
            value(stock),
            ValueComparator::Equal,
            QueryOperand::Literal {
                value: CanonicalValue::Long(0),
            },
        );
    }
    if optional_price {
        plan.optional();
    }
    let price = plan.field(item, attribute("price"));
    if optional_price {
        plan.end();
    }
    Shelf {
        plan,
        listing,
        item,
        price,
    }
}

/// The shelf statement: of B-bay's sold-out listings, delete the two whose
/// item is cheapest. `match ...; reduce $cheapest = min($price) groupby
/// $listing; match $listing has stock $s; sort $cheapest; limit 2; delete
/// $listing;`
pub fn shelf(declared: &DeclaredSchema, semantics: ManagedSemanticSchemaFingerprint) -> QueryPlan {
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(true, false);
    let cheapest = plan.reduce(vec![listing], &[(Reducer::Min, Some(price))])[0];
    plan.rematch();
    plan.field(listing, attribute("stock"));
    plan.sort(vec![OrderTerm::new(cheapest, OrderDirection::Ascending)])
        .limit(2)
        .delete(listing);
    plan.build(declared, semantics).unwrap()
}

/// The shelf written as steps: of B-bay's sold-out listings of items with
/// a price, delete the two whose item is cheapest. The reduce is a stage,
/// its output the sort key, its group the listing deleted. A reducer reads
/// its input in a `try`, so without `item.has(price)` the gift card's
/// listing would form a group with no price, sort first and go.
pub fn shelf_steps() -> type_bridge_contract::query_steps::Step {
    use type_bridge_contract::query_steps::{Thing, Value};
    let bay = Thing::get(
        entity("store"),
        attribute("name"),
        Value::literal(CanonicalValue::String(
            CanonicalString::new("B-bay").unwrap(),
        )),
    );
    let item = Thing::exact(entity("item"));
    let item = item.and(item.has(attribute("price")));
    let listing = Thing::exact(listing_type());
    let listing = listing
        .and(listing.links(role("seller"), &bay))
        .and(listing.links(role("product"), &item))
        .and(listing.field(attribute("stock")).compare(
            ValueComparator::Equal,
            &Value::literal(CanonicalValue::Long(0)),
        ));
    let shelf = listing.step().reduce(
        vec![Value::thing(&listing)],
        vec![(Reducer::Min, Some(item.field(attribute("price"))))],
    );
    let cheapest = shelf.outputs()[0].clone();
    shelf
        .sort(vec![(cheapest, OrderDirection::Ascending)])
        .limit(2)
        .delete(&listing)
}

/// The cheapest price per B-bay listing; a gift card has none.
pub fn cheapest_per_listing(
    declared: &DeclaredSchema,
    semantics: ManagedSemanticSchemaFingerprint,
) -> QueryPlan {
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(false, true);
    let cheapest = plan.reduce(vec![listing], &[(Reducer::Min, Some(price))])[0];
    plan.returning(vec![cheapest]);
    plan.build(declared, semantics).unwrap()
}

/// B-bay's two cheapest items, sorted before a select: `match ...; sort
/// $price asc; select $name, $price; limit 2;` answers Paperback 12, then
/// Iced tea 15.
pub fn two_cheapest_items(
    declared: &DeclaredSchema,
    semantics: ManagedSemanticSchemaFingerprint,
) -> QueryPlan {
    let Shelf {
        mut plan,
        item,
        price,
        ..
    } = bay_listings(false, false);
    let name = plan.field(item, attribute("name"));
    plan.sort(vec![OrderTerm::new(price, OrderDirection::Ascending)])
        .select(vec![name, price])
        .limit(2)
        .returning(vec![name, price]);
    plan.build(declared, semantics).unwrap()
}

/// B-bay restocks each sold-out listing with its item's price total:
/// `match ...; reduce $total = sum($price) groupby $listing; update
/// $listing has stock == $total;`. A sum is never absent, so the write
/// needs no optional block.
pub fn restock_with_total(
    declared: &DeclaredSchema,
    semantics: ManagedSemanticSchemaFingerprint,
) -> QueryPlan {
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(true, false);
    let total = plan.reduce(vec![listing], &[(Reducer::Sum, Some(price))])[0];
    plan.update(listing, stock(), value(total));
    plan.build(declared, semantics).unwrap()
}

/// B-bay restocks each sold-out listing with its item's price where the item
/// has one: `match ...; try { $item has price $price; }; reduce $cheapest =
/// min($price) groupby $listing; update if { isset $cheapest; } then {
/// $listing has stock == $cheapest; };` (`update try { .. }` on TypeDB
/// 3.14). The gift card has no price, so its listing keeps stock 0.
pub fn restock_with_cheapest(
    declared: &DeclaredSchema,
    semantics: ManagedSemanticSchemaFingerprint,
) -> QueryPlan {
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(true, true);
    let cheapest = plan.reduce(vec![listing], &[(Reducer::Min, Some(price))])[0];
    plan.update_optional(listing, stock(), value(cheapest));
    plan.build(declared, semantics).unwrap()
}

/// B-bay restocks every sold-out listing with 5 inside an optional update
/// that reads no optional binding (`update $listing has stock == 5;`, or
/// `update try { .. }` on TypeDB 3.14), which TypeDB runs in every row, the
/// gift card's listing included (its price is matched optionally and not
/// read).
pub fn restock_every_listing(
    declared: &DeclaredSchema,
    semantics: ManagedSemanticSchemaFingerprint,
) -> QueryPlan {
    let Shelf {
        mut plan, listing, ..
    } = bay_listings(true, true);
    plan.update_optional(
        listing,
        stock(),
        QueryOperand::Literal {
            value: CanonicalValue::Long(5),
        },
    );
    plan.build(declared, semantics).unwrap()
}

pub fn stock() -> OwnsFactId {
    OwnsFactId::new(listing_type(), attribute("stock")).unwrap()
}

/// Coke or Pen, each with its listing where it has one and B-bay, the
/// listing and the store each matched in a `try` or not, then `write`:
/// `match $item isa! item, has name $item_name; { $item_name == "Coke"; }
/// or { $item_name == "Pen"; }; try { $listing isa! listing, links
/// (product: $item); }; try { $store isa! store, has name $store_name;
/// $store_name == "B-bay"; }; try { $item has price $item_price; };
/// <write>`. Bindings: 0 item, 1 item_name, 2 listing, 3 store, 4
/// store_name, 5 item_price.
pub fn bay_takes_over(
    optional_listing: bool,
    optional_store: bool,
    write: Stage,
) -> Result<QueryPlan, type_bridge_contract::diagnostic::Diagnostic> {
    bay_takes_over_given(optional_listing, optional_store, vec![], vec![], write)
}

/// `bay_takes_over` with input columns and their given rows, which `write`
/// may read.
pub fn bay_takes_over_given(
    optional_listing: bool,
    optional_store: bool,
    inputs: Vec<InputColumn>,
    rows: Vec<InputRow>,
    write: Stage,
) -> Result<QueryPlan, type_bridge_contract::diagnostic::Diagnostic> {
    let id = |n: u16| BindingId::new(n).unwrap();
    let named = |binding: u16, name: &str| QueryPattern::Value {
        comparator: ValueComparator::Equal,
        left: value(id(binding)),
        right: QueryOperand::Literal {
            value: CanonicalValue::String(CanonicalString::new(name).unwrap()),
        },
    };
    let isa = |binding: u16, type_id: TypeId| QueryPattern::Isa {
        binding: id(binding),
        include_subtypes: false,
        type_id,
    };
    let has = |owner: u16, value: u16, name: &str| QueryPattern::Has {
        owner: id(owner),
        attribute: id(value),
        attribute_id: attribute(name),
    };
    let scoped = |optional: bool, patterns: Vec<QueryPattern>| -> Vec<Pattern> {
        if optional {
            vec![QueryPattern::Try { patterns }.into()]
        } else {
            patterns.into_iter().map(Into::into).collect()
        }
    };
    let mut patterns: Vec<Pattern> = vec![
        isa(0, entity("item")).into(),
        has(0, 1, "name").into(),
        QueryPattern::Or {
            branches: vec![vec![named(1, "Coke")], vec![named(1, "Pen")]],
        }
        .into(),
    ];
    patterns.extend(scoped(
        optional_listing,
        vec![
            isa(2, listing_type()),
            QueryPattern::Links {
                relation: id(2),
                relation_id: listing_type(),
                include_subtypes: false,
                players: vec![AssertionRolePlayer::new(role("product"), id(0))],
            },
        ],
    ));
    patterns.extend(scoped(
        optional_store,
        vec![
            isa(3, entity("store")),
            has(3, 4, "name"),
            named(4, "B-bay"),
        ],
    ));
    patterns.extend(scoped(true, vec![has(0, 5, "price")]));
    let declared = declared();
    let spec = PlanSpec {
        bindings: [
            "item",
            "item_name",
            "listing",
            "store",
            "store_name",
            "item_price",
        ]
        .iter()
        .enumerate()
        .map(|(n, name)| {
            AssertionBinding::new(
                id(u16::try_from(n).unwrap()),
                QueryVariable::new(*name).unwrap(),
            )
        })
        .collect(),
        given_rows: (!inputs.is_empty()).then_some(rows),
        inputs,
        operation: Operation::Write {
            returns: WriteReturns::Matched,
        },
        pipeline: vec![Stage::Match { patterns }, write],
        output: QueryOutput::Rows { columns: vec![] },
        managed_semantics: semantics(&declared),
        functions: vec![],
    };
    QueryPlan::new(spec, &declared)
}

/// B-bay becomes the seller of each listing where both are matched: an
/// optional `insert $listing links (seller: $store);`.
pub fn bay_sells() -> Stage {
    Stage::Attach {
        items: vec![AttachItem::Links {
            optional: true,
            relation: BindingId::new(2).unwrap(),
            role: role("seller"),
            player: BindingId::new(3).unwrap(),
        }],
    }
}

/// B-bay stops selling each listing where both are matched: an optional
/// `delete links (seller: $store) of $listing;`.
pub fn bay_stops_selling() -> Stage {
    Stage::Delete {
        items: vec![DeleteItem::Links {
            optional: true,
            relation: BindingId::new(2).unwrap(),
            role: role("seller"),
            player: BindingId::new(3).unwrap(),
        }],
    }
}
