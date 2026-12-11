//! Lints in a shop: a statement TypeDB runs as written, whose answer the
//! caller may not expect, is reported with a code; nothing is refused.

#[path = "support/plan.rs"]
#[allow(dead_code)]
mod support;

use support::*;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::query_plan::lint::{
    LINTS, LintLevel, LintLevels, plan_lints, snapshot_lints,
};
use type_bridge_contract::query_plan::{OrderDirection, Stage};
use type_bridge_contract::query_steps::{Models, Step, Thing, Value, insert};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

fn attribute(name: &str) -> AttributeId {
    AttributeId::new(name).unwrap()
}

fn item_id(value: &str) -> Value {
    Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()))
}

/// The codes of `step`'s lints, each with the kind of stage it was found at.
fn lints(step: &Step) -> Vec<(&'static str, &'static str)> {
    let recorded = step.record().unwrap();
    let utility_window = recorded.utility_window();
    let plan = recorded.builder.build(&schema(), semantics()).unwrap();
    plan_lints(&plan, &schema(), utility_window)
        .unwrap()
        .into_iter()
        .map(|lint| {
            let stage = match plan.pipeline()[lint.stage()] {
                Stage::Limit { .. } => "limit",
                Stage::Offset { .. } => "offset",
                _ => "other",
            };
            (lint.code().as_str(), stage)
        })
        .collect()
}

const WINDOW: &str = "lint_window_order";

#[test]
fn the_two_cheapest_items_are_fixed_by_their_key_or_iid() {
    let item = Thing::exact(entity("item"));
    let price = (item.field(attribute("price")), OrderDirection::Ascending);
    for tie_break in [item.field(attribute("item-id")), item.iid()] {
        let window = item
            .step()
            .sort(vec![price.clone(), (tie_break, OrderDirection::Ascending)])
            .limit(2);
        assert_eq!(lints(&window), []);
    }
}

#[test]
fn the_two_cheapest_items_are_not_fixed_when_prices_tie() {
    let item = Thing::exact(entity("item"));
    let price = vec![(item.field(attribute("price")), OrderDirection::Ascending)];
    // Any two items; the two cheapest, the cheapest one and the items after
    // the cheapest when two cost the same: TypeDB cuts its own order of
    // the tied rows.
    assert_eq!(lints(&item.step().limit(2)), [(WINDOW, "limit")]);
    let by_price = item.step().sort(price);
    assert_eq!(lints(&by_price.limit(2)), [(WINDOW, "limit")]);
    assert_eq!(lints(&by_price.first()), [(WINDOW, "limit")]);
    assert_eq!(lints(&by_price.offset(1)), [(WINDOW, "offset")]);
    // The tie-break orders the tied items by IID: the cut is fixed.
    assert_eq!(lints(&by_price.tie_break().limit(2)), []);
}

#[test]
fn a_tie_break_is_written_right_after_a_sort() {
    let item = Thing::exact(entity("item"));
    let price = vec![(item.field(attribute("price")), OrderDirection::Ascending)];
    for misplaced in [
        item.step().tie_break(),
        item.step().sort(price).limit(2).tie_break(),
    ] {
        assert_eq!(
            misplaced.record().unwrap_err().code(),
            ErrorCode::QUERY_PLAN_STEP_TIE_BREAK_WITHOUT_SORT
        );
    }
}

#[test]
fn a_window_the_library_writes_or_that_cuts_one_row_is_not_linted() {
    let item = Thing::exact(entity("item"));
    // `one()`'s own `limit 2`, and the row cap of a read with no window.
    assert_eq!(lints(&item.step().one()), []);
    assert_eq!(lints(&item.step()), []);
    // The lamp, found by its key, is one item; a new lamp is one row.
    let lamp = Thing::get(entity("item"), attribute("item-id"), item_id("lamp"));
    assert_eq!(lints(&lamp.step().first()), []);
    let (stocked, _) = insert(
        entity("item"),
        vec![(field_of("item", "item-id"), item_id("rug"))],
        vec![],
    );
    assert_eq!(lints(&stocked.first()), []);
}

#[test]
fn purchases_sorted_by_their_item_still_tie_between_buyers() {
    let buyer = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let purchase = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let purchase = purchase
        .and(purchase.links(role_of("buyer"), &buyer))
        .and(purchase.links(role_of("item"), &item));
    let by_item = (item.field(attribute("item-id")), OrderDirection::Ascending);
    let by_purchase = (
        purchase.field(attribute("purchase-id")),
        OrderDirection::Ascending,
    );
    let by_buyer = (buyer.field(attribute("id")), OrderDirection::Ascending);
    // Two buyers of one item tie on the item's key, and on the purchase's
    // key too: the buyer is a thing of the row, ordered by nothing.
    assert_eq!(
        lints(&purchase.step().sort(vec![by_item.clone()]).limit(2)),
        [(WINDOW, "limit")]
    );
    assert_eq!(
        lints(
            &purchase
                .step()
                .sort(vec![by_item.clone(), by_purchase.clone()])
                .limit(2)
        ),
        [(WINDOW, "limit")]
    );
    assert_eq!(
        lints(
            &purchase
                .step()
                .sort(vec![by_item.clone(), by_purchase, by_buyer])
                .limit(2)
        ),
        []
    );
    // The tie-break orders the purchase, its buyer and its item by IID.
    assert_eq!(
        lints(&purchase.step().sort(vec![by_item]).tie_break().limit(2)),
        []
    );
}

/// The kinds of the stages `step`'s lints are found at, judged as the
/// caller wrote them, in the plan that deletes through a snapshot.
fn snapshot_lints_of(step: &Step) -> Vec<&'static str> {
    let mut recorded = step.record().unwrap();
    let utility_window = recorded.utility_window();
    let Models::Written { thing, .. } = recorded.models else {
        panic!("a delete answers what it deleted")
    };
    let written = recorded.builder.build(&schema(), semantics()).unwrap();
    recorded.builder.fetch_held(thing, vec![]);
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    assert!(
        built
            .pipeline()
            .iter()
            .any(|stage| matches!(stage, Stage::Fetch(_))),
        "the delete captures its rows first"
    );
    snapshot_lints(&written, &built, &schema(), utility_window)
        .unwrap()
        .into_iter()
        .map(|lint| match built.pipeline()[lint.stage()] {
            Stage::Limit { .. } => "limit",
            _ => "other",
        })
        .collect()
}

#[test]
fn clearing_the_two_cheapest_items_lints_though_the_snapshot_orders_them() {
    let item = Thing::exact(entity("item"));
    let price = vec![(item.field(attribute("price")), OrderDirection::Ascending)];
    // The snapshot orders the tied items by IID so that its capture and its
    // delete cut the same two; which two the caller meant is still open.
    let cleared = item.step().sort(price.clone()).limit(2).delete(&item);
    assert_eq!(snapshot_lints_of(&cleared), ["limit"]);
    let cleared = item.step().sort(price).tie_break().limit(2).delete(&item);
    assert_eq!(snapshot_lints_of(&cleared), Vec::<&str>::new());
}

#[test]
fn only_a_window_the_caller_wrote_is_judged_without_the_snapshot() {
    let item = Thing::exact(entity("item"));
    let price = vec![(item.field(attribute("price")), OrderDirection::Ascending)];
    let by_price = item.step().sort(price);
    // The caller cut the items: the delete is built once more without its
    // snapshot, to lint the cut as written.
    for cut in [
        by_price.limit(2).delete(&item),
        by_price.delete(&item).first(),
        by_price.offset(1).delete(&item).one(),
    ] {
        assert!(cut.record().unwrap().caller_window());
    }
    // Every item, or `one()`'s own `limit 2`: nothing the caller cut, so
    // nothing to lint and one build.
    for whole in [by_price.delete(&item), by_price.delete(&item).one()] {
        assert!(!whole.record().unwrap().caller_window());
    }
}

#[test]
fn a_level_is_set_for_every_lint_or_for_one_code() {
    let levels = LintLevels::new(LintLevel::Allow)
        .with(WINDOW, LintLevel::Deny)
        .unwrap();
    assert_eq!(levels.level(ErrorCode::LINT_WINDOW_ORDER), LintLevel::Deny);
    assert_eq!(
        LintLevels::default().level(ErrorCode::LINT_WINDOW_ORDER),
        LintLevel::Warn
    );
    let refused = LintLevels::default()
        .with("query_plan_disconnected", LintLevel::Allow)
        .unwrap_err();
    assert_eq!(refused.code(), ErrorCode::UNKNOWN_LINT_CODE);
}

#[test]
fn the_error_table_names_exactly_the_lints_of_the_lint_table() {
    let mut table: Vec<&str> = ErrorCode::all()
        .map(ErrorCode::as_str)
        .filter(|code| code.starts_with("lint_"))
        .collect();
    table.sort_unstable();
    let mut lints: Vec<&str> = LINTS.iter().map(|lint| lint.code().as_str()).collect();
    lints.sort_unstable();
    assert_eq!(table, lints);
}

fn field_of(owner: &str, name: &str) -> type_bridge_contract::schema::OwnsFactId {
    type_bridge_contract::schema::OwnsFactId::new(entity(owner), attribute(name)).unwrap()
}

fn role_of(name: &str) -> RoleId {
    RoleId::new("purchase", name).unwrap()
}
