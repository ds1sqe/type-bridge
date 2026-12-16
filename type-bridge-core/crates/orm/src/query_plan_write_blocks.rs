//! Each optional write guards exactly the optional variables it reads.

#[path = "../tests/support/plan_shop.rs"]
pub(super) mod shop;

use super::{lower_inner, tql};
use shop::{
    bay_sells, bay_stops_selling, bay_takes_over, bay_takes_over_given, declared, semantics,
};
use type_bridge_contract::migration_assertion::{BindingId, QueryVariable};
use type_bridge_contract::query_plan::{
    AttachItem, DeleteItem, InputColumn, InputColumnId, InputRow, PlanBuilder, QueryOperand,
    QueryPlan, Reducer, Stage,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};

// Bindings of `bay_takes_over`: Coke or Pen, its listing, B-bay, its price.
const ITEM: u16 = 0;
const LISTING: u16 = 2;
const PRICE: u16 = 5;

fn id(n: u16) -> BindingId {
    BindingId::new(n).unwrap()
}

fn price() -> OwnsFactId {
    OwnsFactId::new(shop::entity("item"), shop::attribute("price")).unwrap()
}

fn lowered(plan: &QueryPlan) -> String {
    tql::render(&lower_inner(plan, false, false).unwrap().query).unwrap()
}

fn spelled(plan: &QueryPlan, if_form: &str) {
    let guarded = lowered(plan);
    assert!(guarded.contains(if_form), "{guarded}");
    assert_eq!(
        guarded.matches("isset").count(),
        if_form.matches("isset").count(),
        "{guarded}"
    );
    for stage in ["insert", "update", "delete", "put"] {
        assert!(!guarded.contains(&format!("{stage} try")), "{guarded}");
    }
}

fn bay(optional_listing: bool, optional_store: bool, write: Stage) -> QueryPlan {
    bay_takes_over(optional_listing, optional_store, write).unwrap()
}

#[test]
fn bay_sells_a_listing_that_may_be_absent() {
    spelled(
        &bay(true, false, bay_sells()),
        "insert if { isset $listing; } then { $listing links (seller: $store); };",
    );
}

#[test]
fn bay_may_be_absent_when_it_sells_a_listing() {
    spelled(
        &bay(false, true, bay_sells()),
        "insert if { isset $store; } then { $listing links (seller: $store); };",
    );
}

#[test]
fn bay_sells_and_stops_selling_when_both_the_listing_and_bay_may_be_absent() {
    // B-bay is unmatched, so even Coke's existing listing is unchanged.
    spelled(
        &bay(true, true, bay_sells()),
        "insert if { isset $listing; isset $store; } then { $listing links (seller: $store); };",
    );
    spelled(
        &bay(true, true, bay_stops_selling()),
        "delete if { isset $listing; isset $store; } then { links (seller: $store) of $listing; };",
    );
}

#[test]
fn a_listing_takes_its_stock_from_a_price_both_may_be_absent() {
    let attach = Stage::Attach {
        items: vec![AttachItem::Has {
            optional: true,
            owner: id(LISTING),
            field: shop::stock(),
            operand: shop::value(id(PRICE)),
        }],
    };
    spelled(
        &bay(true, false, attach),
        "insert if { isset $listing; isset $item_price; } then { $listing has stock == $item_price; };",
    );
}

#[test]
fn restocking_from_the_cheapest_price_guards_the_reduced_price() {
    // The gift card has no price: `min` leaves its group's value unset.
    let declared = declared();
    spelled(
        &shop::restock_with_cheapest(&declared, semantics(&declared)),
        "update if { isset $min_item_price; } then { $listing has stock == $min_item_price; };",
    );
}

#[test]
fn clearing_a_price_guards_the_cleared_value_and_an_optional_owner() {
    let clear = |optional, owner, field| Stage::Delete {
        items: vec![DeleteItem::Has {
            optional,
            owner: id(owner),
            field,
        }],
    };
    spelled(
        &bay(false, false, clear(false, ITEM, price())),
        "delete if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $item; };",
    );
    spelled(
        &bay(true, false, clear(true, LISTING, shop::stock())),
        // The clear's match reads the listing too, so its `try` guards it.
        "match try { isset $listing; \n $listing has stock $PlanHas1x0; \n \
         $PlanHas1x0 isa! stock; \n}; \
         delete if { isset $listing; isset $PlanHas1x0; } then { has $PlanHas1x0 of $listing; };",
    );
}

#[test]
fn deleting_a_price_that_may_be_absent_guards_the_price() {
    let delete = Stage::Delete {
        items: vec![DeleteItem::HasValue {
            optional: true,
            owner: id(ITEM),
            field: price(),
            value: id(PRICE),
        }],
    };
    spelled(
        &bay(false, false, delete),
        "delete if { isset $item_price; } then { has $item_price of $item; };",
    );
}

fn spelled_exactly(plan: &QueryPlan, expected: &str) {
    assert_eq!(lowered(plan), expected);
}

#[test]
fn an_item_gets_a_price_only_where_its_row_brings_one() {
    // `update_many`'s shape: the first row brings 21, the second nothing,
    // so the price is written from an input that may be absent.
    let new_price = InputColumn::new(
        InputColumnId::new(0),
        QueryVariable::new("new_price").unwrap(),
        ValueTypeTag::Long,
        true,
    );
    let attach = Stage::Attach {
        items: vec![AttachItem::Has {
            optional: true,
            owner: id(ITEM),
            field: price(),
            operand: QueryOperand::Input {
                column: InputColumnId::new(0),
            },
        }],
    };
    let plan = bay_takes_over_given(
        false,
        false,
        vec![new_price],
        vec![
            InputRow::new(vec![Some(CanonicalValue::Long(21))]),
            InputRow::new(vec![None]),
        ],
        attach,
    )
    .unwrap();
    spelled_exactly(
        &plan,
        "given $new_price: integer?; match $item isa! item; $item has name $item_name; \
         { $item_name == \"Coke\"; } or { $item_name == \"Pen\"; }; \
         $listing isa! listing, links (product: $item); \
         $store isa! store; $store has name $store_name; $store_name == \"B-bay\"; \
         try { $item has price $item_price; \n}; \
         insert if { isset $new_price; } then { $item has price == $new_price; }; \
         reduce $PlanCount = count;",
    );
}

#[test]
fn a_listing_that_may_be_absent_is_restocked_from_its_cheapest_price() {
    // Grouped by a listing matched optionally: Pen has none, so its group
    // key is unset, and the gift card's `min` is unset too.
    let declared = declared();
    let mut plan = PlanBuilder::new();
    let item = plan.exact(shop::entity("item"));
    plan.optional();
    let price = plan.field(item, shop::attribute("price"));
    plan.end();
    plan.optional();
    let listing = plan.exact(shop::listing_type());
    plan.links(listing, shop::role("product"), item);
    plan.end();
    let cheapest = plan.reduce(vec![listing], &[(Reducer::Min, Some(price))])[0];
    plan.update_optional(listing, shop::stock(), shop::value(cheapest));
    let plan = plan.build(&declared, semantics(&declared)).unwrap();
    spelled_exactly(
        &plan,
        "match $item isa! item; try { $listing isa! listing, links (product: $item); \n}; \
         try { $item has price $item_price; \n}; \
         reduce $min_item_price = min($item_price) groupby $listing; \
         update if { isset $listing; isset $min_item_price; } then { \
         $listing has stock == $min_item_price; }; reduce $PlanCount = count;",
    );
}
