//! Plans take stages in any order TypeQL accepts and lower them stage for
//! stage. Each shape here was run as raw TypeQL on TypeDB 3.16 first (the
//! shape it lowers to is the one TypeDB accepted); the live shelf test runs
//! the shelf plan itself on both routes.

#[path = "support/plan_shop.rs"]
mod shop;

use shop::{Shelf, attribute, bay_listings, declared, semantics};
use type_bridge_contract::query_plan::{
    OrderDirection, OrderTerm, QueryPlan, Reducer, decode_query_plan,
};
use type_bridge_orm::plan_explain::explain;

/// The plan survives its own bytes and lowers to `statement`, whose stages
/// stand in the order the plan's author wrote them (`authored`).
fn lowers_to(plan: &QueryPlan, authored: &[&str], statement: &str) {
    let declared = declared();
    let bytes = plan.canonical_bytes().unwrap();
    let decoded = decode_query_plan(&bytes, &declared).unwrap();
    assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
    let lowered = explain(&decoded).unwrap().statements;
    assert_eq!(lowered, vec![statement]);
    assert_eq!(stages(statement), authored, "{statement}");
}

/// The stage keywords of a lowered statement, in order. The count a write
/// answers is the lowering's own and is left out.
fn stages(statement: &str) -> Vec<&str> {
    const STAGES: &[&str] = &[
        "match", "insert", "put", "update", "delete", "reduce", "sort", "offset", "limit",
        "select", "distinct", "fetch",
    ];
    statement
        .split(';')
        .map(str::trim)
        .filter(|clause| *clause != "reduce $PlanCount = count")
        .filter_map(|clause| clause.split_whitespace().next())
        .filter(|word| STAGES.contains(word))
        .collect()
}

#[test]
fn shelf_deletes_after_a_reduce_and_a_match_on_its_group() {
    let declared = declared();
    let plan = shop::shelf(&declared, semantics(&declared));
    lowers_to(
        &plan,
        &["match", "reduce", "match", "sort", "limit", "delete"],
        concat!(
            "given $stock: integer, $name: string; match $store isa! store; $item isa! item; ",
            "$listing has stock $listing_stock; $store has name $store_name; $item has price $item_price; ",
            "$listing isa! listing, links (product: $item, seller: $store); $listing_stock == $stock; ",
            "$store_name == $name; reduce $min_item_price = min($item_price) groupby $listing; ",
            "match $listing has stock $listing_stock_2; sort $min_item_price asc; limit 2; ",
            "delete $listing; reduce $PlanCount = count;",
        ),
    );
}

#[test]
fn a_read_sorts_windows_and_matches_again_in_its_own_order() {
    // The three last items by name, then cheapest first, each name once:
    // distinct with and without a select before it.
    let declared = declared();
    let Shelf { mut plan, item, .. } = bay_listings(false, false);
    let name = plan.field(item, attribute("name"));
    plan.sort(vec![OrderTerm::new(name, OrderDirection::Descending)])
        .limit(3)
        .distinct();
    plan.rematch();
    let price = plan.field(item, attribute("price"));
    plan.sort(vec![OrderTerm::new(price, OrderDirection::Ascending)])
        .select(vec![name])
        .distinct()
        .returning(vec![name]);
    let plan = plan.build(&declared, semantics(&declared)).unwrap();
    lowers_to(
        &plan,
        &[
            "match", "sort", "limit", "distinct", "match", "sort", "select", "distinct",
        ],
        concat!(
            "given $name: string; match $store isa! store; $item isa! item; $store has name $store_name; ",
            "$item has name $item_name; $item has price $item_price; ",
            "$listing isa! listing, links (product: $item, seller: $store); $store_name == $name; ",
            "sort $item_name desc; limit 3; distinct; match $item has price $item_price_2; ",
            "sort $item_price_2 asc; select $item_name; distinct;",
        ),
    );
}

#[test]
fn a_window_after_a_select_keeps_the_sort_written_before_it() {
    // The two cheapest items are Paperback and Iced tea: a select between the
    // sort and the limit leaves the authored order in force, so no sort of
    // the format's own may replace it (it would answer Chips and Coke).
    let declared = declared();
    let plan = shop::two_cheapest_items(&declared, semantics(&declared));
    lowers_to(
        &plan,
        &["match", "sort", "select", "limit", "select"],
        concat!(
            "given $name: string; match $store isa! store; $item isa! item; $store has name $store_name; ",
            "$item has name $item_name; $item has price $item_price; ",
            "$listing isa! listing, links (product: $item, seller: $store); $store_name == $name; ",
            "sort $item_price asc; select $item_name, $item_price; limit 2; select $item_name, $item_price;",
        ),
    );

    // The three cheapest, their names once each, the first of them.
    let Shelf {
        mut plan,
        item,
        price,
        ..
    } = bay_listings(false, false);
    let name = plan.field(item, attribute("name"));
    plan.sort(vec![OrderTerm::new(price, OrderDirection::Ascending)])
        .limit(3)
        .select(vec![name])
        .distinct()
        .limit(1)
        .returning(vec![name]);
    let plan = plan.build(&declared, semantics(&declared)).unwrap();
    lowers_to(
        &plan,
        &[
            "match", "sort", "limit", "select", "distinct", "limit", "select",
        ],
        concat!(
            "given $name: string; match $store isa! store; $item isa! item; $store has name $store_name; ",
            "$item has name $item_name; $item has price $item_price; ",
            "$listing isa! listing, links (product: $item, seller: $store); $store_name == $name; ",
            "sort $item_price asc; limit 3; select $item_name; distinct; limit 1; select $item_name;",
        ),
    );
}

#[test]
fn cheapest_per_listing_may_be_absent_and_still_orders_rows() {
    let declared = declared();
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(false, true);
    let cheapest = plan.reduce(vec![listing], &[(Reducer::Min, Some(price))])[0];
    plan.sort(vec![OrderTerm::new(cheapest, OrderDirection::Ascending)])
        .returning(vec![listing, cheapest]);
    let plan = plan.build(&declared, semantics(&declared)).unwrap();
    lowers_to(
        &plan,
        &["match", "reduce", "sort", "select"],
        concat!(
            "given $name: string; match $store isa! store; $item isa! item; $store has name $store_name; ",
            "$listing isa! listing, links (product: $item, seller: $store); $store_name == $name; ",
            "try { $item has price $item_price; \n}; ",
            "reduce $min_item_price = min($item_price) groupby $listing; sort $min_item_price asc; ",
            "select $listing, $min_item_price;",
        ),
    );
}

#[test]
fn listings_group_by_a_price_that_may_be_absent() {
    let declared = declared();
    let Shelf {
        mut plan, price, ..
    } = bay_listings(false, true);
    let listings = plan.reduce(vec![price], &[(Reducer::Count, None)])[0];
    plan.returning(vec![price, listings]);
    let plan = plan.build(&declared, semantics(&declared)).unwrap();
    lowers_to(
        &plan,
        &["match", "reduce", "select"],
        concat!(
            "given $name: string; match $store isa! store; $item isa! item; $store has name $store_name; ",
            "$listing isa! listing, links (product: $item, seller: $store); $store_name == $name; ",
            "try { $item has price $item_price; \n}; ",
            "reduce $count = count groupby $item_price; select $item_price, $count;",
        ),
    );
}

#[test]
fn per_listing_the_cheapest_price_may_be_absent_but_the_total_and_count_may_not() {
    // Only items with a price are matched, so every listing has one; TypeDB
    // still types min optional per group, and sum and count present.
    let declared = declared();
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(false, false);
    let outputs = plan.reduce(
        vec![listing],
        &[
            (Reducer::Min, Some(price)),
            (Reducer::Sum, Some(price)),
            (Reducer::Count, None),
        ],
    );
    let [cheapest, total, items] = outputs[..] else {
        panic!("three outputs")
    };
    plan.returning(vec![listing, cheapest, total, items]);
    let plan = plan.build(&declared, semantics(&declared)).unwrap();
    assert!(plan.output_is_optional(cheapest));
    assert!(!plan.output_is_optional(total));
    assert!(!plan.output_is_optional(items));
}

#[test]
fn restocking_from_the_cheapest_price_needs_an_optional_write() {
    // TypeDB refuses `reduce $low = min($price) groupby $listing; update
    // $listing has stock $low;` (REP252: the optional `$low` outside an
    // optional block), though every listing here has a price. The optional
    // item below is the write TypeDB accepts.
    let declared = declared();
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(true, false);
    let cheapest = plan.reduce(vec![listing], &[(Reducer::Min, Some(price))])[0];
    plan.update(listing, shop::stock(), shop::value(cheapest));
    let refusal = plan.build(&declared, semantics(&declared)).unwrap_err();
    assert_eq!(refusal.code().as_str(), "query_plan_write_optional_operand");
}

#[test]
fn restocking_from_the_total_price_writes_a_present_value() {
    // A sum is never absent: TypeDB accepts the same write from `sum($price)`
    // and stores each listing's total.
    let declared = declared();
    let plan = shop::restock_with_total(&declared, semantics(&declared));
    lowers_to(
        &plan,
        &["match", "reduce", "update"],
        concat!(
            "given $stock: integer, $name: string; match $store isa! store; $item isa! item; ",
            "$listing has stock $listing_stock; $store has name $store_name; $item has price $item_price; ",
            "$listing isa! listing, links (product: $item, seller: $store); $listing_stock == $stock; ",
            "$store_name == $name; reduce $sum_item_price = sum($item_price) groupby $listing; ",
            "update $listing has stock == $sum_item_price; reduce $PlanCount = count;",
        ),
    );
}

#[test]
fn restocking_from_the_cheapest_price_writes_only_inside_an_optional_update() {
    // F31: TypeDB runs `update try { .. }` only where the cheapest price is
    // present; the gift card's listing keeps its stock.
    let declared = declared();
    let plan = shop::restock_with_cheapest(&declared, semantics(&declared));
    lowers_to(
        &plan,
        &["match", "reduce", "update"],
        concat!(
            "given $stock: integer, $name: string; match $store isa! store; $item isa! item; ",
            "$listing has stock $listing_stock; $store has name $store_name; ",
            "$listing isa! listing, links (product: $item, seller: $store); $listing_stock == $stock; ",
            "$store_name == $name; try { $item has price $item_price; \n}; ",
            "reduce $min_item_price = min($item_price) groupby $listing; ",
            "update try { $listing has stock == $min_item_price; \n}; reduce $PlanCount = count;",
        ),
    );
}

#[test]
fn an_optional_update_that_reads_no_optional_binding_builds() {
    // F17: TypeDB admits `update try { $l has stock == 1; };` and writes
    // every row.
    let declared = declared();
    let plan = shop::restock_every_listing(&declared, semantics(&declared));
    lowers_to(
        &plan,
        &["match", "update"],
        concat!(
            "given $stock: integer, $name: string, $stock_2: integer; match $store isa! store; ",
            "$item isa! item; $listing has stock $listing_stock; $store has name $store_name; ",
            "$listing isa! listing, links (product: $item, seller: $store); $listing_stock == $stock; ",
            "$store_name == $name; try { $item has price $item_price; \n}; ",
            "update try { $listing has stock == $stock_2; \n}; ",
            "reduce $PlanCount = count;",
        ),
    );
}

#[test]
fn restocking_from_the_mean_price_is_refused_because_a_mean_is_a_double() {
    // F30, F31b: TypeDB types a mean of integers as a double and fails the
    // integer stock write (DVL15); the plan answers the same type at build.
    let declared = declared();
    let Shelf {
        mut plan,
        listing,
        price,
        ..
    } = bay_listings(true, true);
    let mean = plan.reduce(vec![listing], &[(Reducer::Mean, Some(price))])[0];
    plan.update_optional(listing, shop::stock(), shop::value(mean));
    let refusal = plan.build(&declared, semantics(&declared)).unwrap_err();
    assert_eq!(refusal.code().as_str(), "query_plan_write_value_type");
}
