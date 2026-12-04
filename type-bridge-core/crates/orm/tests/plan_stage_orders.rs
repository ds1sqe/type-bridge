//! Plans take stages in any order TypeQL accepts and lower them stage for
//! stage. Each shape here was run as raw TypeQL on TypeDB 3.16 first (the
//! shape it lowers to is the one TypeDB accepted); the live shelf test runs
//! the shelf plan itself on both routes.

#[path = "support/plan_shop.rs"]
mod shop;

use shop::{Shelf, attribute, bay_listings, declared, semantics};
use type_bridge_contract::id::TypeId;
use type_bridge_contract::migration_assertion::{
    AssertionBinding, AssertionRolePlayer, BindingId, QueryVariable, ValueComparator,
};
use type_bridge_contract::query_plan::{
    AttachItem, DeleteItem, Operation, OrderDirection, OrderTerm, Pattern, PlanBuilder, PlanSpec,
    QueryOperand, QueryOutput, QueryPattern, QueryPlan, Reducer, Site, Stage, WriteReturns,
    decode_query_plan,
};
use type_bridge_contract::schema::{DeclaredSchema, DocumentId, OwnsFactId};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_orm::plan_explain::explain;
use type_bridge_schema::{SchemaDocumentSet, normalize_documents};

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

/// The shelf plan with `edit` applied to its JSON, decoded again: the
/// refusal code, or the plan. Its pipeline is `match; reduce $min_item_price
/// = min($item_price) groupby $listing; match $listing has stock
/// $listing_stock_2; sort; limit 2; delete $listing;`, with the bindings
/// 0 listing, 3 listing_stock, 5 item_price, 6 min_item_price and 7
/// listing_stock_2, and the input 0 `$stock`.
fn shelf_edited(edit: impl FnOnce(&mut serde_json::Value)) -> Result<QueryPlan, String> {
    shelf_in(&declared(), edit)
}

/// `shelf_edited` over the schema `declared`.
fn shelf_in(
    declared: &DeclaredSchema,
    edit: impl FnOnce(&mut serde_json::Value),
) -> Result<QueryPlan, String> {
    let plan = shop::shelf(declared, semantics(declared));
    let mut json: serde_json::Value =
        serde_json::from_slice(&plan.canonical_bytes().unwrap()).unwrap();
    edit(&mut json);
    decode_query_plan(&serde_json::to_vec(&json).unwrap(), declared)
        .map_err(|refusal| refusal.code().as_str().to_owned())
}

/// Drop the shelf's last binding, `$listing_stock_2`, once an edit stops
/// using it.
fn without_listing_stock_2(json: &mut serde_json::Value) {
    json["bindings"].as_array_mut().unwrap().pop();
}

#[test]
fn the_stock_asked_for_is_gone_after_the_reduce() {
    // TypeDB REP44: a reduce drops the plan's inputs with every binding it
    // does not keep, so the second match cannot compare with `$stock`.
    let refusal = shelf_edited(|json| {
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "kind": "value", "comparator": "equal",
                "left": {"kind": "binding", "binding": 7},
                "right": {"kind": "input", "column": 0},
            }));
    })
    .unwrap_err();
    assert_eq!(refusal, "query_plan_input_after_select");
}

/// The shelf with the stock asked for kept as `$stock_asked` (binding 8,
/// `let $stock_asked = $stock;` in the first match) and grouped by the
/// reduce, then `read` added to the second match.
fn shelf_grouping_the_stock_asked(read: serde_json::Value) -> Result<QueryPlan, String> {
    shelf_edited(|json| {
        json["bindings"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"id": 8, "variable": "stock_asked"}));
        json["pipeline"][0]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "kind": "let", "binding": 8,
                "expr": {"kind": "operand", "value": {"kind": "input", "column": 0}},
            }));
        let capabilities = json["required_capabilities"].as_array_mut().unwrap();
        capabilities.push("query.let".into());
        capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        json["pipeline"][1]["groups"] = serde_json::json!([0, 8]);
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(read);
    })
}

#[test]
fn after_the_reduce_the_stock_asked_is_read_through_its_group() {
    // A reduce drops every input, also one it groups a forward of: the
    // lowering would read `$stock`, which TypeDB no longer has (REP44).
    let equal_to = |right: serde_json::Value| {
        serde_json::json!({
            "kind": "value", "comparator": "equal",
            "left": {"kind": "binding", "binding": 7}, "right": right,
        })
    };
    let refusal =
        shelf_grouping_the_stock_asked(equal_to(serde_json::json!({"kind": "input", "column": 0})))
            .unwrap_err();
    assert_eq!(refusal, "query_plan_input_after_select");
    // The group itself is still there: read it, not the input.
    let plan = shelf_grouping_the_stock_asked(equal_to(
        serde_json::json!({"kind": "binding", "binding": 8}),
    ))
    .unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains(
            "groupby $listing, $stock_asked; match $listing has stock $listing_stock_2; \
             $listing_stock_2 == $stock_asked; sort"
        ),
        "{statement}"
    );
}

#[test]
fn the_stock_asked_for_read_before_the_reduce_is_still_gone_after_it() {
    // `match; select $listing, $listing_stock, $item_price; match
    // $listing_stock == $stock; reduce ..; match $listing has stock
    // $listing_stock_2; ..`: the stock asked for crosses the select through
    // its forward, then the reduce drops it with the forward (TypeDB REP44).
    let selected_then_reduced = |read_after_reduce: bool| {
        shelf_edited(|json| {
            let equal_to_stock = |binding: u64| {
                serde_json::json!({
                    "kind": "value", "comparator": "equal",
                    "left": {"kind": "binding", "binding": binding},
                    "right": {"kind": "input", "column": 0},
                })
            };
            let pipeline = json["pipeline"].as_array_mut().unwrap();
            pipeline.insert(
                1,
                serde_json::json!({"kind": "select", "bindings": [0, 3, 5]}),
            );
            pipeline.insert(
                2,
                serde_json::json!({"kind": "match", "patterns": [equal_to_stock(3)]}),
            );
            if read_after_reduce {
                pipeline[4]["patterns"]
                    .as_array_mut()
                    .unwrap()
                    .push(equal_to_stock(7));
            }
            let capabilities = json["required_capabilities"].as_array_mut().unwrap();
            capabilities.push("query.stage.select".into());
            capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        })
    };
    assert_eq!(
        selected_then_reduced(true).unwrap_err(),
        "query_plan_input_after_select"
    );
    let plan = selected_then_reduced(false).unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains(
            "select $listing, $listing_stock, $item_price, $stock_forward; \
             match $listing_stock == $stock_forward; reduce"
        ),
        "{statement}"
    );
}

#[test]
fn a_second_reduce_cannot_reassign_the_cheapest_price_or_the_listing() {
    // TypeDB REP48 (F33, F33b): the cheapest price and the listing are still
    // visible after the first reduce.
    for (assigned, groups) in [(6, serde_json::json!([0])), (0, serde_json::json!([]))] {
        let refusal = shelf_edited(|json| {
            json["pipeline"].as_array_mut().unwrap().insert(
                3,
                serde_json::json!({
                    "kind": "reduce", "groups": groups,
                    "assignments": [{"assigned": assigned, "input": 7, "reducer": "max"}],
                }),
            );
        })
        .unwrap_err();
        assert_eq!(
            refusal, "query_plan_reduce_assigned_bound",
            "assigned {assigned}"
        );
    }
}

#[test]
fn the_cheapest_price_is_a_value_not_a_stock() {
    // TypeDB REP35 (F34): `match $listing has stock $min_item_price;` declares
    // the reduce's value as an attribute.
    let refusal = shelf_edited(|json| {
        json["pipeline"][2]["patterns"][0]["attribute"] = 6.into();
        without_listing_stock_2(json);
    })
    .unwrap_err();
    assert_eq!(refusal, "query_plan_reduce_assigned_bound");
}

#[test]
fn names_the_reduce_dropped_are_free_to_bind_again_but_not_to_read() {
    // F35: the second match binds `$listing_stock` afresh.
    let plan = shelf_edited(|json| {
        json["pipeline"][2]["patterns"][0]["attribute"] = 3.into();
        without_listing_stock_2(json);
    })
    .unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains("groupby $listing; match $listing has stock $listing_stock; sort"),
        "{statement}"
    );
    // F35c: comparing `$item_price` without binding it is TypeDB's REP44.
    let refusal = shelf_edited(|json| {
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "kind": "value", "comparator": "equal",
                "left": {"kind": "binding", "binding": 5},
                "right": {"kind": "literal", "value": {"kind": "long", "value": "12"}},
            }));
    })
    .unwrap_err();
    assert_eq!(refusal, "query_plan_reduce_dropped_binding");
}

/// Patterns binding `binding` as an item the listing sells.
fn an_item(binding: u64) -> [serde_json::Value; 2] {
    [
        serde_json::json!({
            "kind": "isa", "binding": binding, "include_subtypes": false,
            "type_id": {"kind": "entity", "label": "item"},
        }),
        serde_json::json!({
            "kind": "links", "relation": 0,
            "relation_id": {"kind": "relation", "label": "listing"},
            "players": [{"player": binding, "role": {"declaring_relation": "listing", "label": "product"}}],
        }),
    ]
}

#[test]
fn a_dropped_name_keeps_its_kind_and_type() {
    // The lowering reads one set of types per binding for the whole plan: a
    // thing fetches as `iid($item)`, a value as `$item`. So a name bound
    // again takes the kind and type it had, though TypeDB would take another.
    let reduce_again = |assigned: u64, input: serde_json::Value, reducer: &str| {
        let reducer = reducer.to_owned();
        shelf_edited(move |json| {
            json["pipeline"].as_array_mut().unwrap().insert(
                3,
                serde_json::json!({
                    "kind": "reduce", "groups": [0, 6],
                    "assignments": [{"assigned": assigned, "input": input, "reducer": reducer}],
                }),
            );
        })
    };
    // S1: the item (a thing) bound again as a count.
    assert_eq!(
        reduce_again(2, serde_json::Value::Null, "count").unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
    // F35b: the item's price (an attribute) bound again as the top stock (a
    // value): the kind changes.
    assert_eq!(
        reduce_again(5, 7.into(), "max").unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
    // P3: `select $listing, $listing_stock_2` drops the cheapest price, a
    // reduce's value; a match binds its name again as the seller, a thing.
    let refusal = shelf_edited(|json| {
        let pipeline = json["pipeline"].as_array_mut().unwrap();
        pipeline.insert(3, serde_json::json!({"kind": "select", "bindings": [0, 7]}));
        pipeline.insert(
            4,
            serde_json::json!({"kind": "match", "patterns": [sold_by(6)]}),
        );
        let capabilities = json["required_capabilities"].as_array_mut().unwrap();
        capabilities.push("query.stage.select".into());
        capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    })
    .unwrap_err();
    assert_eq!(refusal, "query_plan_reduce_assigned_bound");
    // S2: the item's price bound again as an item.
    let refusal = shelf_edited(|json| {
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .extend(an_item(5));
    })
    .unwrap_err();
    assert_eq!(refusal, "query_plan_reduce_assigned_bound");
    // X1: the item's price bound again as a seller with no `isa`; a role
    // player is an entity or relation, so the category changes. Admitted,
    // a later `$item_price isa! store` would make it a store and a price at
    // once, and its fetch would lower without `iid()` (TypeDB `FEX5`).
    let refusal = shelf_edited(|json| {
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(sold_by(5));
    })
    .unwrap_err();
    assert_eq!(refusal, "query_plan_reduce_assigned_bound");
    // X2: the store's name bound again as the owner of a name.
    let refusal = shelf_edited(|json| {
        add_binding(json, 8, "n2");
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(has(4, 8, "name"));
    })
    .unwrap_err();
    assert_eq!(refusal, "query_plan_reduce_assigned_bound");
    // The item bound again as an item is the same binding as before.
    let plan = shelf_edited(|json| {
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .extend(an_item(2));
    })
    .unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains(
            "match $listing has stock $listing_stock_2; $item isa! item; \
             $listing isa! listing, links (product: $item); sort"
        ),
        "{statement}"
    );
}

#[test]
fn a_name_the_select_dropped_keeps_its_kind_and_type() {
    // `select $listing, $min_item_price` after the second match drops the
    // second stock; a third match binds it again.
    let rematched = |patterns: Vec<serde_json::Value>| {
        shelf_edited(move |json| {
            let pipeline = json["pipeline"].as_array_mut().unwrap();
            pipeline.insert(3, serde_json::json!({"kind": "select", "bindings": [0, 6]}));
            pipeline.insert(
                4,
                serde_json::json!({"kind": "match", "patterns": patterns}),
            );
            let capabilities = json["required_capabilities"].as_array_mut().unwrap();
            capabilities.push("query.stage.select".into());
            capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        })
    };
    let refusal = rematched(an_item(7).to_vec()).unwrap_err();
    assert_eq!(refusal, "query_plan_reduce_assigned_bound");
    let plan = rematched(vec![serde_json::json!({
        "kind": "has", "owner": 0, "attribute": 7, "attribute_id": "stock",
    })])
    .unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains(
            "select $listing, $min_item_price; match $listing has stock $listing_stock_2; sort"
        ),
        "{statement}"
    );
}

#[test]
fn a_dropped_value_is_free_to_come_back_as_another_value() {
    // `select $listing, $listing_stock_2` drops the cheapest price (an
    // integer); a second reduce assigns its name the mean stock (a double),
    // as TypeDB allows.
    let plan = shelf_edited(|json| {
        let pipeline = json["pipeline"].as_array_mut().unwrap();
        pipeline.insert(3, serde_json::json!({"kind": "select", "bindings": [0, 7]}));
        pipeline.insert(
            4,
            serde_json::json!({
                "kind": "reduce", "groups": [0],
                "assignments": [{"assigned": 6, "input": 7, "reducer": "mean"}],
            }),
        );
        let capabilities = json["required_capabilities"].as_array_mut().unwrap();
        capabilities.push("query.stage.select".into());
        capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    })
    .unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains(
            "select $listing, $listing_stock_2; \
             reduce $min_item_price = mean($listing_stock_2) groupby $listing; sort"
        ),
        "{statement}"
    );
}

/// `$listing links (seller: $player)`: no type set follows for `$player`.
fn sold_by(player: u64) -> serde_json::Value {
    serde_json::json!({
        "kind": "links", "relation": 0,
        "relation_id": {"kind": "relation", "label": "listing"},
        "players": [{"player": player, "role": {"declaring_relation": "listing", "label": "seller"}}],
    })
}

#[test]
fn a_dropped_item_bound_again_without_its_types_keeps_them() {
    // TypeDB takes `$item` in a later stage for what that stage says of it;
    // a stage that states no type for it leaves it the item it was.
    let item = BindingId::new(2).unwrap();
    let still_an_item = |plan: &QueryPlan| {
        assert_eq!(
            plan.binding_types(item)
                .unwrap()
                .iter()
                .map(|t| t.label().as_str())
                .collect::<Vec<_>>(),
            ["item"]
        );
        round_trips(plan);
    };
    // P2: after the reduce, `$listing links (seller: $item)` binds the item's
    // name again as a seller with no `isa`.
    still_an_item(
        &shelf_edited(|json| {
            json["pipeline"][2]["patterns"]
                .as_array_mut()
                .unwrap()
                .push(sold_by(2));
        })
        .unwrap(),
    );
    // B1: after the reduce, `$item has name $nm` binds the item's name again
    // as an owner with no `isa`.
    still_an_item(
        &shelf_edited(|json| {
            add_binding(json, 8, "nm");
            json["pipeline"][2]["patterns"]
                .as_array_mut()
                .unwrap()
                .push(has(2, 8, "name"));
        })
        .unwrap(),
    );
}

#[test]
fn a_dropped_price_bound_again_as_a_price_keeps_it() {
    // After the reduce, `$item has price $item_price` binds both names
    // again: the item as an owner with no `isa`, the price in the value
    // position, which always names its attribute type. TypeDB 3.16 answers
    // it; both keep what they were.
    let plan = shelf_edited(|json| {
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(has(2, 5, "price"));
    })
    .unwrap();
    let labels = |binding: u16| {
        plan.binding_types(BindingId::new(binding).unwrap())
            .unwrap()
            .iter()
            .map(|t| t.label().as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(2), ["item"]);
    assert_eq!(labels(5), ["price"]);
    round_trips(&plan);
}

#[test]
fn a_visible_name_keeps_its_kind() {
    // A third match states another category for a name the second match
    // bound and nothing dropped. TypeDB 3.16 refuses both with `INF11`:
    // `match $listing has stock $listing_stock_2; match $listing_stock_2
    // isa! store;`, and `match $listing isa! price;`.
    let matched_again = |pattern: serde_json::Value| {
        shelf_edited(move |json| {
            json["pipeline"].as_array_mut().unwrap().insert(
                3,
                serde_json::json!({"kind": "match", "patterns": [pattern]}),
            );
        })
    };
    let isa = |binding: u64, kind: &str, label: &str| {
        serde_json::json!({
            "kind": "isa", "binding": binding, "include_subtypes": false,
            "type_id": {"kind": kind, "label": label},
        })
    };
    assert_eq!(
        matched_again(isa(7, "entity", "store")).unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
    assert_eq!(
        matched_again(isa(0, "attribute", "price")).unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
}

/// The shop with one schema function, `item-label($item: item) -> name`:
/// the item's name, an attribute and not a value.
fn labelled() -> DeclaredSchema {
    let source = format!(
        "{}functions:
  item-label:
    parameters:
      - {{ name: item, type: item }}
    returns: {{ scalar: name }}
    body:
      typeql: |-
        match
          $item has name $n;
        return first $n;
",
        shop::SOURCE
    );
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("shop.yaml").unwrap(), source.as_str())])
            .unwrap();
    normalize_documents(&documents).unwrap()
}

/// `let $assigned = item-label($item);`
fn label_of_item(assigned: u64) -> serde_json::Value {
    serde_json::json!({
        "kind": "function_call", "assigned": assigned, "function": "item-label",
        "arguments": [{"kind": "binding", "binding": 2}],
    })
}

/// The shelf over `labelled()`, its second match binding the item again
/// and then `patterns`.
fn labelled_shelf(
    edit: impl FnOnce(&mut serde_json::Value),
    patterns: Vec<serde_json::Value>,
) -> Result<QueryPlan, String> {
    shelf_in(&labelled(), |json| {
        edit(json);
        let second = json["pipeline"][2]["patterns"].as_array_mut().unwrap();
        second.extend(an_item(2));
        second.extend(patterns);
        let capabilities = json["required_capabilities"].as_array_mut().unwrap();
        capabilities.push("query.pattern.function-call".into());
        capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    })
}

#[test]
fn a_name_a_call_binds_keeps_the_attribute_type_the_function_returns() {
    // `item-label` returns a `name`; the reduce drops the item's price
    // and the store's name. F1: `let $item_price = item-label($item);`
    // after the reduce makes a price a name.
    assert_eq!(
        labelled_shelf(|_| {}, vec![label_of_item(5)]).unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
    // F6, the other order: the first match labels the item as `$label`,
    // the reduce drops it, the second match makes the name a price.
    assert_eq!(
        labelled_shelf(
            |json| {
                add_binding(json, 8, "label");
                json["pipeline"][0]["patterns"]
                    .as_array_mut()
                    .unwrap()
                    .push(label_of_item(8));
            },
            vec![has(2, 8, "price")],
        )
        .unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
    // The store's name bound again as the item's name stays a name.
    let plan = labelled_shelf(|_| {}, vec![label_of_item(4)]).unwrap();
    assert_eq!(
        plan.binding_types(BindingId::new(4).unwrap())
            .unwrap()
            .iter()
            .map(|t| t.label().as_str())
            .collect::<Vec<_>>(),
        ["name"]
    );
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains("let $store_name = item-label($item); sort"),
        "{statement}"
    );
}

#[test]
fn a_visible_label_is_an_attribute_and_a_visible_reduce_value_is_not() {
    // The second match labels the item as `$label`; a third match reads it
    // as the item's name (F8), which TypeDB 3.16 answers.
    let third_match = |patterns: Vec<serde_json::Value>| {
        labelled_shelf(
            |json| {
                add_binding(json, 8, "label");
                json["pipeline"].as_array_mut().unwrap().insert(
                    3,
                    serde_json::json!({"kind": "match", "patterns": patterns}),
                );
            },
            vec![label_of_item(8)],
        )
    };
    let plan = third_match(vec![has(2, 8, "name")]).unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains("let $label = item-label($item); match $item has name $label; sort"),
        "{statement}"
    );
    // F7: a call assigns a fresh name, as a `let` does, not a visible one.
    assert_eq!(
        third_match(vec![label_of_item(8)]).unwrap_err(),
        "query_plan_let_binding_not_fresh"
    );
    // TypeDB REP35: the cheapest price, the reduce's value, assigned again
    // by the call, or named as a stock inside a negation (F9).
    assert_eq!(
        labelled_shelf(|_| {}, vec![label_of_item(6)]).unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
    assert_eq!(
        shelf_edited(|json| negate(json, 2, serde_json::json!([has(0, 6, "stock")]))).unwrap_err(),
        "query_plan_reduce_assigned_bound"
    );
}

fn add_binding(json: &mut serde_json::Value, id: u64, variable: &str) {
    json["bindings"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id": id, "variable": variable}));
}

/// `$owner has <label> $attribute`.
fn has(owner: u64, attribute: u64, label: &str) -> serde_json::Value {
    serde_json::json!({"kind": "has", "owner": owner, "attribute": attribute, "attribute_id": label})
}

/// Add `not { patterns }` to the shelf's stage `stage`.
fn negate(json: &mut serde_json::Value, stage: usize, patterns: serde_json::Value) {
    json["pipeline"][stage]["patterns"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"kind": "not", "patterns": patterns}));
    let capabilities = json["required_capabilities"].as_array_mut().unwrap();
    if !capabilities.contains(&"query.pattern.negation".into()) {
        capabilities.push("query.pattern.negation".into());
        capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    }
}

/// The plan survives its own bytes and lowers.
fn round_trips(plan: &QueryPlan) {
    let bytes = plan.canonical_bytes().unwrap();
    let decoded = decode_query_plan(&bytes, &declared()).unwrap();
    assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
    explain(&decoded).unwrap();
}

#[test]
fn a_name_bound_only_inside_a_negation_is_free_for_later_stages() {
    // TypeDB scopes `$gone` in `not { $item has name $gone; }` to the
    // negation, so a later stage may bind the name as anything.
    let gone = |later: fn(&mut serde_json::Value)| {
        shelf_edited(|json| {
            add_binding(json, 8, "gone");
            negate(json, 0, serde_json::json!([has(2, 8, "name")]));
            later(json);
        })
    };
    // A1 (F35d): a second reduce assigns it the top stock.
    round_trips(
        &gone(|json| {
            json["pipeline"].as_array_mut().unwrap().insert(
                3,
                serde_json::json!({
                    "kind": "reduce", "groups": [0, 6],
                    "assignments": [{"assigned": 8, "input": 7, "reducer": "max"}],
                }),
            );
        })
        .unwrap(),
    );
    // A2: the second match binds it as the listing's stock.
    round_trips(
        &gone(|json| {
            json["pipeline"][2]["patterns"]
                .as_array_mut()
                .unwrap()
                .push(has(0, 8, "stock"))
        })
        .unwrap(),
    );
    // A2b: the second match uses it in its own negation, as a stock.
    round_trips(&gone(|json| negate(json, 2, serde_json::json!([has(0, 8, "stock")]))).unwrap());
}

#[test]
fn a_dropped_name_inside_a_negation_is_not_bound_again() {
    // After the reduce, a negation that names the item or its price makes a
    // name local to it, whatever it says of it: `not { $listing has stock
    // $item_price; }` (A6), `not { $listing links (seller: $item); }` (A6b),
    // `not { $item has price $item_price; }` (A6c), `not { $item isa! item;
    // $listing links (product: $item); }`.
    for patterns in [
        serde_json::json!([has(0, 5, "stock")]),
        serde_json::json!([sold_by(2)]),
        serde_json::json!([has(2, 5, "price")]),
        serde_json::json!(an_item(2)),
    ] {
        let plan = shelf_edited(|json| negate(json, 2, patterns.clone()))
            .unwrap_or_else(|refusal| panic!("{patterns}: {refusal}"));
        round_trips(&plan);
    }
}

#[test]
fn a_binding_outside_a_negation_takes_no_type_from_it() {
    // E1: `$x has name $n; not { $x isa! store; }` leaves `$x` a thing of no
    // known type; E2: so the second match may bind it as an item.
    let x = BindingId::new(8).unwrap();
    let not_a_store = |json: &mut serde_json::Value| {
        add_binding(json, 8, "x");
        json["pipeline"][0]["patterns"]
            .as_array_mut()
            .unwrap()
            .push(has(8, 4, "name"));
        negate(
            json,
            0,
            serde_json::json!([{
                "kind": "isa", "binding": 8, "include_subtypes": false,
                "type_id": {"kind": "entity", "label": "store"},
            }]),
        );
    };
    let plan = shelf_edited(not_a_store).unwrap();
    assert_eq!(plan.binding_types(x), None);
    round_trips(&plan);
    let plan = shelf_edited(|json| {
        not_a_store(json);
        json["pipeline"][2]["patterns"]
            .as_array_mut()
            .unwrap()
            .extend(an_item(8));
    })
    .unwrap();
    assert_eq!(
        plan.binding_types(x)
            .unwrap()
            .iter()
            .map(|t| t.label().as_str())
            .collect::<Vec<_>>(),
        ["item"]
    );
    round_trips(&plan);
}

/// Coke or Pen, each with its listing where it has one and B-bay, the
/// listing and the store each matched in a `try` or not, then `write`:
/// `match $item isa! item, has name $item_name; { $item_name == "Coke"; }
/// or { $item_name == "Pen"; }; try { $listing isa! listing, links
/// (product: $item); }; try { $store isa! store, has name $store_name;
/// $store_name == "B-bay"; }; try { $item has price $item_price; };
/// <write>`. Bindings: 0 item, 1 item_name, 2 listing, 3 store, 4
/// store_name, 5 item_price.
fn bay_takes_over(
    optional_listing: bool,
    optional_store: bool,
    write: Stage,
) -> Result<QueryPlan, type_bridge_contract::diagnostic::Diagnostic> {
    let id = |n: u16| BindingId::new(n).unwrap();
    let named = |binding: u16, name: &str| QueryPattern::Value {
        comparator: ValueComparator::Equal,
        left: shop::value(id(binding)),
        right: QueryOperand::Literal {
            value: CanonicalValue::String(CanonicalString::new(name).unwrap()),
        },
    };
    let isa = |binding: u16, type_id: TypeId| QueryPattern::Isa {
        binding: id(binding),
        include_subtypes: false,
        type_id,
    };
    let has = |owner: u16, attribute: u16, name: &str| QueryPattern::Has {
        owner: id(owner),
        attribute: id(attribute),
        attribute_id: shop::attribute(name),
    };
    let scoped = |optional: bool, patterns: Vec<QueryPattern>| -> Vec<Pattern> {
        if optional {
            vec![QueryPattern::Try { patterns }.into()]
        } else {
            patterns.into_iter().map(Into::into).collect()
        }
    };
    let mut patterns: Vec<Pattern> = vec![
        isa(0, shop::entity("item")).into(),
        has(0, 1, "name").into(),
        QueryPattern::Or {
            branches: vec![vec![named(1, "Coke")], vec![named(1, "Pen")]],
        }
        .into(),
    ];
    patterns.extend(scoped(
        optional_listing,
        vec![
            isa(2, shop::listing_type()),
            QueryPattern::Links {
                relation: id(2),
                relation_id: shop::listing_type(),
                include_subtypes: false,
                players: vec![AssertionRolePlayer::new(shop::role("product"), id(0))],
            },
        ],
    ));
    patterns.extend(scoped(
        optional_store,
        vec![
            isa(3, shop::entity("store")),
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
        inputs: vec![],
        given_rows: None,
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

/// B-bay becomes the seller of each listing: `insert try { $listing links
/// (seller: $store); };`.
fn bay_sells() -> Stage {
    Stage::Attach {
        items: vec![AttachItem::Links {
            optional: true,
            relation: BindingId::new(2).unwrap(),
            role: shop::role("seller"),
            player: BindingId::new(3).unwrap(),
        }],
    }
}

/// B-bay stops selling each listing: `delete try { links (seller: $store)
/// of $listing; };`.
fn bay_stops_selling() -> Stage {
    Stage::Delete {
        items: vec![DeleteItem::Links {
            optional: true,
            relation: BindingId::new(2).unwrap(),
            role: shop::role("seller"),
            player: BindingId::new(3).unwrap(),
        }],
    }
}

#[test]
fn bay_cannot_take_over_listings_when_both_the_listing_and_the_store_may_be_absent() {
    // TypeDB 3.16.0-rc0 panics (`VariableValue is not a Thing: None`) when
    // Coke has a listing, Pen has none and no store matched: the rows
    // differ in the listing with the store absent. Measured 2026-12-04.
    for write in [bay_sells(), bay_stops_selling()] {
        let refusal = bay_takes_over(true, true, write).unwrap_err();
        assert_eq!(
            refusal.code().as_str(),
            "query_plan_optional_links_reserved"
        );
    }
}

#[test]
fn bay_takes_over_listings_when_only_one_of_the_listing_and_the_store_may_be_absent() {
    // Measured safe on 3.16.0-rc0 on mixed rows, insert and delete.
    for (optional_listing, optional_store) in [(true, false), (false, true)] {
        for write in [bay_sells(), bay_stops_selling()] {
            bay_takes_over(optional_listing, optional_store, write).unwrap();
        }
    }
    let plan = bay_takes_over(true, false, bay_sells()).unwrap();
    let statement = explain(&plan).unwrap().statements.remove(0);
    assert!(
        statement.contains("insert try { $listing links (seller: $store); \n};"),
        "{statement}"
    );
}

#[test]
fn an_optional_stock_from_an_optional_price_still_builds() {
    // `insert try { $listing has stock == $item_price; };` with the listing
    // and the price both optional runs on mixed rows on 3.16.0-rc0.
    let plan = bay_takes_over(
        true,
        false,
        Stage::Attach {
            items: vec![AttachItem::Has {
                optional: true,
                owner: BindingId::new(2).unwrap(),
                field: shop::stock(),
                operand: shop::value(BindingId::new(5).unwrap()),
            }],
        },
    );
    plan.unwrap();
}

#[test]
fn a_name_an_insert_bound_may_come_back_as_another_object_type() {
    // B-bay lists a new Pen: `match $store isa! store, has name $store_name;
    // $store_name == "B-bay"; insert $item isa item, has name "Pen"; select
    // $store;`, then a match binds `$item` again. An entity stays an entity
    // (fetched by `iid`), so TypeDB's other type is admitted and recorded.
    let declared = declared();
    let mut builder = PlanBuilder::new();
    let store = builder.exact(shop::entity("store"));
    let store_name = builder.field(store, shop::attribute("name"));
    let bay = builder.bind_value(
        Site::new(store, "name"),
        CanonicalValue::String(CanonicalString::new("B-bay").unwrap()),
    );
    builder.compare(shop::value(store_name), ValueComparator::Equal, bay);
    let pen = builder.insert(shop::entity("item"));
    builder.thing_field(
        pen,
        OwnsFactId::new(shop::entity("item"), shop::attribute("name")).unwrap(),
        QueryOperand::Literal {
            value: CanonicalValue::String(CanonicalString::new("Pen").unwrap()),
        },
    );
    builder.select(vec![store]);
    let plan = builder.build(&declared, semantics(&declared)).unwrap();
    let rematched = |type_label: &str, kind: &str| {
        let mut json: serde_json::Value =
            serde_json::from_slice(&plan.canonical_bytes().unwrap()).unwrap();
        json["pipeline"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "kind": "match",
                "patterns": [{
                    "kind": "isa", "binding": pen.get(), "include_subtypes": false,
                    "type_id": {"kind": kind, "label": type_label},
                }],
            }));
        let capabilities = json["required_capabilities"].as_array_mut().unwrap();
        capabilities.push("query.pipeline.rematch".into());
        capabilities.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        decode_query_plan(&serde_json::to_vec(&json).unwrap(), &declared)
            .map_err(|refusal| refusal.code().as_str().to_owned())
    };
    let types = |plan: QueryPlan| {
        plan.binding_types(pen)
            .unwrap()
            .iter()
            .map(|t| t.label().as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        types(rematched("store", "entity").unwrap()),
        ["item", "store"]
    );
    assert_eq!(types(rematched("item", "entity").unwrap()), ["item"]);
}
