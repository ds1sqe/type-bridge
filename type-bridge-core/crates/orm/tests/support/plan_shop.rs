//! The shop: stores list items, each listing with its stock. Shared by the
//! plan stage-order lowering tests and the live shelf test.
#![allow(dead_code)]

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration_assertion::{BindingId, ValueComparator};
use type_bridge_contract::query_plan::{
    OrderDirection, OrderTerm, PlanBuilder, QueryOperand, QueryPlan, Reducer, Site,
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
/// min($price) groupby $listing; update try { $listing has stock ==
/// $cheapest; };`. The gift card has no price, so its listing keeps stock 0.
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
/// that reads no optional binding: `update try { $listing has stock == 5;
/// };`, which TypeDB runs in every row, the gift card's listing included
/// (its price is matched optionally and not read).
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
