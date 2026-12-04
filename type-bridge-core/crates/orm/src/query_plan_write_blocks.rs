//! Each optional write item the library emits, lowered for TypeDB 3.14
//! (`try { .. }`) and for 3.15 and newer (`if { isset .. } then { .. }`),
//! with the variables the `if` form guards: every optional variable the
//! item reads, no other.

#[path = "../tests/support/plan_shop.rs"]
mod shop;

use super::{lower_inner, tql};
use shop::{bay_sells, bay_stops_selling, bay_takes_over, declared, semantics};
use type_bridge_contract::migration_assertion::BindingId;
use type_bridge_contract::query_plan::{AttachItem, DeleteItem, QueryPlan, Stage};
use type_bridge_contract::schema::OwnsFactId;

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

fn lowered(plan: &QueryPlan, block: tql::WriteBlock) -> String {
    tql::render(&lower_inner(plan, false, false, block).unwrap().query).unwrap()
}

/// `plan` lowers to `try_form` for 3.14 and to `if_form` for 3.15 and
/// newer, and nowhere else spells a write block.
fn spelled(plan: &QueryPlan, try_form: &str, if_form: &str) {
    let tried = lowered(plan, tql::WriteBlock::Try);
    assert!(tried.contains(try_form), "{tried}");
    assert!(!tried.contains("isset"), "{tried}");
    let guarded = lowered(plan, tql::WriteBlock::If);
    assert!(guarded.contains(if_form), "{guarded}");
    assert_eq!(
        guarded.matches("isset").count(),
        if_form.matches("isset").count(),
        "{guarded}"
    );
    assert_eq!(
        guarded.matches("try {").count() + 1,
        tried.matches("try {").count(),
        "only the write block changes: {guarded}"
    );
}

fn bay(optional_listing: bool, optional_store: bool, write: Stage) -> QueryPlan {
    bay_takes_over(optional_listing, optional_store, write).unwrap()
}

#[test]
fn bay_sells_a_listing_that_may_be_absent() {
    spelled(
        &bay(true, false, bay_sells()),
        "insert try { $listing links (seller: $store); \n};",
        "insert if { isset $listing; } then { $listing links (seller: $store); };",
    );
}

#[test]
fn bay_may_be_absent_when_it_sells_a_listing() {
    spelled(
        &bay(false, true, bay_sells()),
        "insert try { $listing links (seller: $store); \n};",
        "insert if { isset $store; } then { $listing links (seller: $store); };",
    );
}

#[test]
fn bay_sells_and_stops_selling_when_both_the_listing_and_bay_may_be_absent() {
    // Coke has a listing and Pen none, B-bay unmatched: the `try` form
    // panics TypeDB 3.16.0-rc0, the `if` form writes nothing.
    spelled(
        &bay(true, true, bay_sells()),
        "insert try { $listing links (seller: $store); \n};",
        "insert if { isset $listing; isset $store; } then { $listing links (seller: $store); };",
    );
    spelled(
        &bay(true, true, bay_stops_selling()),
        "delete try { links (seller: $store) of $listing; };",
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
        "insert try { $listing has stock == $item_price; \n};",
        "insert if { isset $listing; isset $item_price; } then { $listing has stock == $item_price; };",
    );
}

#[test]
fn restocking_from_the_cheapest_price_guards_the_reduced_price() {
    // The gift card has no price: `min` leaves its group's value unset.
    let declared = declared();
    spelled(
        &shop::restock_with_cheapest(&declared, semantics(&declared)),
        "update try { $listing has stock == $min_item_price; \n};",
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
        "delete try { has $PlanHas1x0 of $item; };",
        "delete if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $item; };",
    );
    spelled(
        &bay(true, false, clear(true, LISTING, shop::stock())),
        "delete try { has $PlanHas1x0 of $listing; };",
        "delete if { isset $listing; isset $PlanHas1x0; } then { has $PlanHas1x0 of $listing; };",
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
        "delete try { has $item_price of $item; };",
        "delete if { isset $item_price; } then { has $item_price of $item; };",
    );
}
