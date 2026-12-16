//! Lints in a shop: a statement TypeDB runs as written, whose answer the
//! caller may not expect, is reported with a code; nothing is refused.

#[path = "support/plan.rs"]
#[allow(dead_code)]
mod support;

use support::*;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::{BindingId, ValueComparator};
use type_bridge_contract::query_plan::lint::{
    LINTS, LintLevel, LintLevels, plan_lints, snapshot_lints,
};
use type_bridge_contract::query_plan::{
    ArithOp, BuildSelection, Expr, OrderDirection, OrderTerm, Pattern, PlanBuilder, QueryOperand,
    QueryPlan, Reducer, Stage, decode_query_plan,
};
use type_bridge_contract::query_steps::{
    Column, Condition, Models, Step, Thing, Value, cross, insert, plan, put, select,
};
use type_bridge_contract::schema::{
    AnnotationFact, AnnotationFactId, AnnotationKindId, AnnotationSubjectId, DeclaredSchema,
    OwnsFact, OwnsFactId, RelatesFactId, SchemaAnnotationValue, SchemaFact, TypeFact, ValueFact,
    ValueFactId,
};
use type_bridge_contract::split::SplitLimits;
use type_bridge_contract::value::{CanonicalString, CanonicalValue, Cardinality, ValueTypeTag};

fn attribute(name: &str) -> AttributeId {
    AttributeId::new(name).unwrap()
}

fn item_id(value: &str) -> Value {
    Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()))
}

/// The codes of `step`'s lints, each with the kind of stage it was found at.
fn lints(step: &Step) -> Vec<(&'static str, &'static str)> {
    lints_in(&schema(), step)
}

fn lints_in(schema: &DeclaredSchema, step: &Step) -> Vec<(&'static str, &'static str)> {
    let recorded = step.record().unwrap();
    let utility_window = recorded.utility_window();
    let plan = recorded.builder.build(schema, semantics()).unwrap();
    plan_lints(&plan, schema, utility_window, recorded.builder.crosses())
        .unwrap()
        .into_iter()
        .map(|lint| {
            let stage = match plan.pipeline()[lint.stage()] {
                Stage::Match { .. } => "match",
                Stage::Delete { .. } => "delete",
                Stage::Limit { .. } => "limit",
                Stage::Offset { .. } => "offset",
                Stage::Update { .. } => "update",
                Stage::Insert { .. } => "insert",
                Stage::Put { .. } => "put",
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
fn the_lamp_or_the_rug_are_two_items_though_each_is_found_by_its_key() {
    let item = Thing::exact(entity("item"));
    let key = item.field(attribute("item-id"));
    let lamp_or_rug = item.and(Condition::any(vec![
        key.compare(ValueComparator::Equal, &item_id("lamp")),
        key.compare(ValueComparator::Equal, &item_id("rug")),
    ]));
    // The lamp and the rug cost the same: TypeDB picks which one is cut.
    assert_eq!(lints(&lamp_or_rug.step().limit(1)), [(WINDOW, "limit")]);
    let price = vec![(item.field(attribute("price")), OrderDirection::Ascending)];
    let by_price = lamp_or_rug.step().sort(price);
    assert_eq!(lints(&by_price.limit(1)), [(WINDOW, "limit")]);
    // The tie-break's sort ends with the item's IID, the cheaper one by IID.
    let cheaper = by_price.tie_break().limit(1);
    assert_eq!(lints(&cheaper), []);
    let built = cheaper
        .record()
        .unwrap()
        .builder
        .build(&schema(), semantics())
        .unwrap();
    let sort = built
        .pipeline()
        .iter()
        .position(|stage| matches!(stage, Stage::Sort { .. }))
        .unwrap();
    let (Stage::Match { patterns }, Stage::Sort { terms }) =
        (&built.pipeline()[sort - 1], &built.pipeline()[sort])
    else {
        panic!("the tie-break's match: {:#?}", built.pipeline());
    };
    assert!(
        matches!(patterns.as_slice(), [Pattern::Let { binding, expr: Expr::Iid { .. } }]
            if Some(*binding) == terms.last().map(OrderTerm::binding)),
        "{:#?}",
        built.pipeline()
    );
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
fn ada_buying_the_lamp_is_one_purchase_so_its_first_row_is_fixed() {
    let lamp = lamp();
    let bought = |buyer: &Thing| {
        let players = vec![
            (role_of("buyer"), buyer.clone()),
            (role_of("item"), lamp.clone()),
        ];
        insert(purchase_type(), vec![], players).0
    };
    // Ada and the lamp, each found by its key, are one row, and the insert
    // writes one purchase per row: `first()` cuts nothing.
    let ada = Thing::get(entity("account"), attribute("id"), item_id("ada"));
    let ada_buys = plan(&[lamp.step(), ada.step(), bought(&ada)]);
    assert_eq!(lints(&ada_buys.first()), []);
    // Every account buys the lamp: a purchase per account, and `first()`
    // keeps the one TypeDB answers first.
    let account = Thing::exact(entity("account"));
    let everyone_buys = plan(&[lamp.step(), account.step(), bought(&account)]);
    assert_eq!(lints(&everyone_buys.first()), [(WINDOW, "limit")]);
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
    snapshot_lints(
        &written,
        &built,
        &schema(),
        utility_window,
        recorded.builder.crosses(),
    )
    .unwrap()
    .into_iter()
    .map(|lint| match built.pipeline()[lint.stage()] {
        Stage::Limit { .. } => "limit",
        Stage::Offset { .. } => "offset",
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
    // Tied prices leave the cut to TypeDB, before the delete or after it.
    for (cut, window) in [
        (by_price.limit(2).delete(&item), "limit"),
        (by_price.delete(&item).first(), "limit"),
        (by_price.offset(1).delete(&item).one(), "offset"),
    ] {
        assert!(cut.record().unwrap().caller_window());
        assert_eq!(snapshot_lints_of(&cut), [window]);
    }
    // The first item deleted, by key, is one item.
    let by_key = item.step().sort(vec![(
        item.field(attribute("item-id")),
        OrderDirection::Ascending,
    )]);
    assert_eq!(
        snapshot_lints_of(&by_key.delete(&item).first()),
        Vec::<&str>::new()
    );
    // Every item, or `one()`'s own `limit 2`: nothing the caller cut, so
    // nothing to lint and one build.
    for whole in [by_price.delete(&item), by_price.delete(&item).one()] {
        assert!(!whole.record().unwrap().caller_window());
    }
}

const SET: &str = "lint_set_values";
const PER_ROW: &str = "lint_write_per_row";

/// Every purchase with its buyer and its item: one row per purchase, so a
/// buyer of two items is in two rows.
fn purchases() -> (Thing, Thing, Thing) {
    let buyer = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let purchase = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let purchase = purchase
        .and(purchase.links(role_of("buyer"), &buyer))
        .and(purchase.links(role_of("item"), &item));
    (purchase, buyer, item)
}

fn lamp() -> Thing {
    Thing::get(entity("item"), attribute("item-id"), item_id("lamp"))
}

#[test]
fn a_balance_taken_from_one_purchase_of_many_keeps_the_last_row() {
    let (purchase, buyer, item) = purchases();
    let balance = |value: Value| vec![(field("balance"), value)];
    let price = item.field(attribute("price"));
    // Ada bought a lamp and a rug: each of her two rows sets her balance,
    // and TypeDB keeps the last row's.
    let each_price = purchase.step().set(&buyer, balance(price.clone()));
    assert_eq!(lints(&each_price), [(SET, "update")]);
    let score_and_price =
        Value::arith(ArithOp::Add, buyer.field(attribute("score")), price.clone());
    assert_eq!(
        lints(&purchase.step().set(&buyer, balance(score_and_price))),
        [(SET, "update")]
    );
    // Totals per buyer and item are still one row per item Ada bought.
    let per_item = purchase.step().reduce(
        vec![Value::thing(&buyer), Value::thing(&item)],
        vec![(Reducer::Sum, Some(price))],
    );
    let total = per_item.outputs().remove(0);
    assert_eq!(
        lints(&per_item.set(&buyer, balance(total))),
        [(SET, "update")]
    );
}

#[test]
fn a_balance_that_is_one_value_per_buyer_is_not_linted() {
    let (purchase, buyer, item) = purchases();
    let balance = |value: Value| vec![(field("balance"), value)];
    // Ada's two rows carry her one score, the lamp's one price, one literal.
    for one_value in [
        buyer.field(attribute("score")),
        lamp().field(attribute("price")),
        Value::literal(CanonicalValue::Long(0)),
    ] {
        assert_eq!(lints(&purchase.step().set(&buyer, balance(one_value))), []);
    }
    // The total of her purchases is one row per buyer.
    let per_buyer = purchase.step().reduce(
        vec![Value::thing(&buyer)],
        vec![(Reducer::Sum, Some(item.field(attribute("price"))))],
    );
    let total = per_buyer.outputs().remove(0);
    assert_eq!(lints(&per_buyer.set(&buyer, balance(total))), []);
}

fn gift_card() -> Vec<(OwnsFactId, Value)> {
    vec![(field_of("item", "item-id"), item_id("gift-card"))]
}

#[test]
fn a_gift_card_written_after_the_purchases_is_written_once_per_purchase() {
    let (purchase, _, _) = purchases();
    // Nothing of a purchase is read: one gift card per purchase, and its
    // key then fails the commit.
    let (inserted, _) = insert(entity("item"), gift_card(), vec![]);
    assert_eq!(
        lints(&plan(&[purchase.step(), inserted])),
        [(PER_ROW, "insert")]
    );
    let (put_card, _) = put(entity("item"), gift_card(), vec![]);
    assert_eq!(
        lints(&plan(&[purchase.step(), put_card])),
        [(PER_ROW, "put")]
    );
    // The lamp's price is one value in every row.
    let priced = vec![
        (field_of("item", "item-id"), item_id("lamp-copy")),
        (field_of("item", "price"), lamp().field(attribute("price"))),
    ];
    let (copied, _) = insert(entity("item"), priced, vec![]);
    assert_eq!(
        lints(&plan(&[purchase.step(), copied])),
        [(PER_ROW, "insert")]
    );
    // The shelf is cleared, then a gift card stocked: the delete leaves a
    // row per item cleared, so a gift card per item.
    let item = Thing::exact(entity("item"));
    let (restocked, _) = insert(entity("item"), gift_card(), vec![]);
    assert_eq!(
        lints(&plan(&[item.step().delete(&item), restocked])),
        [(PER_ROW, "insert")]
    );
}

#[test]
fn a_write_that_reads_its_rows_or_follows_one_row_is_not_linted() {
    let (purchase, buyer, item) = purchases();
    // A repeat purchase of each buyer and item reads its row's players.
    let (repeat, _) = insert(
        TypeId::new(TypeKind::Relation, "purchase").unwrap(),
        vec![],
        vec![(role_of("buyer"), buyer.clone()), (role_of("item"), item)],
    );
    assert_eq!(lints(&plan(&[purchase.step(), repeat])), []);
    // A card per buyer, numbered by their count of purchases.
    let per_buyer = purchase
        .step()
        .reduce(vec![Value::thing(&buyer)], vec![(Reducer::Count, None)]);
    let counted = vec![
        (field_of("item", "item-id"), item_id("loyalty-card")),
        (field_of("item", "stock"), per_buyer.outputs().remove(0)),
    ];
    let (card, _) = insert(entity("item"), counted, vec![]);
    assert_eq!(lints(&plan(&[per_buyer, card])), []);
    // The lamp, found by its key, is one row; so is no match at all.
    let (after_lamp, _) = insert(entity("item"), gift_card(), vec![]);
    assert_eq!(lints(&plan(&[lamp().step(), after_lamp.clone()])), []);
    assert_eq!(lints(&after_lamp), []);
}

/// Ada, found by her key, beside each item low on stock, which there may
/// be none of. Under `optional(..)` her purchase of it is inserted with
/// her as its buyer, and the item is attached after it in a `try`, as
/// TypeQL's `insert $p isa purchase, links (buyer: $a); try { $p links
/// (item: $i); };` does, and so is its count of the low item's stock. Each
/// row's purchase has its own item and count, so neither is linted, as the
/// same insert of an item every row has is not.
#[test]
fn ada_buying_each_low_item_there_may_be_none_of_is_not_linted() {
    use type_bridge_contract::query_steps::optional;
    let ada = Thing::get(entity("account"), attribute("id"), item_id("ada"));
    let item = Thing::exact(entity("item"));
    let low = item.and(item.field(attribute("stock")).compare(
        ValueComparator::Less,
        &Value::literal(CanonicalValue::Long(3)),
    ));
    let purchase = TypeId::new(TypeKind::Relation, "purchase").unwrap();
    let players = vec![
        (role_of("buyer"), ada.clone()),
        (role_of("item"), low.clone()),
    ];
    let (bought, _) = insert(purchase, vec![], players);
    let rows = |low: Column| select(vec![Column::Model(ada.clone()), low]);
    let optional_rows = rows(Column::Optional(low.clone()));
    assert_eq!(
        lints(&optional(&plan(&[optional_rows.clone(), bought.clone()]))),
        []
    );
    assert_eq!(
        lints(&plan(&[rows(Column::Model(low.clone())), bought])),
        []
    );
    // A card counting its stock, inserted beside each low item, attaches
    // the count in a `try` too.
    let stock = low.field(attribute("stock"));
    let counted = vec![
        (field_of("item", "item-id"), item_id("restock-card")),
        (field_of("item", "stock"), stock.clone()),
    ];
    let (card, _) = insert(entity("item"), counted, vec![]);
    let with_stock = select(vec![
        Column::Model(ada),
        Column::Optional(low),
        Column::Value(stock),
    ]);
    assert_eq!(lints(&optional(&plan(&[with_stock, card]))), []);
}

const DISCONNECTED: &str = "lint_disconnected";

/// The lints of a plan over a payer and a payee account that `relate` may
/// connect; `transfer` writes both scores instead of answering the pair.
fn payer_and_payee(
    transfer: bool,
    relate: &dyn Fn(&mut PlanBuilder, BindingId, BindingId),
) -> Vec<&'static str> {
    let mut plan = PlanBuilder::new();
    let payer = plan.exact(entity("account"));
    let payee = plan.exact(entity("account"));
    relate(&mut plan, payer, payee);
    if transfer {
        plan.update(payer, field("score"), literal(1))
            .update(payee, field("score"), literal(2));
    } else {
        plan.returning(vec![payer, payee]);
    }
    let built = plan.build(&schema(), semantics()).unwrap();
    plan_lints(&built, &schema(), false, plan.crosses())
        .unwrap()
        .iter()
        .map(|lint| lint.code().as_str())
        .collect()
}

fn scores(plan: &mut PlanBuilder, payer: BindingId, payee: BindingId) -> [QueryOperand; 2] {
    [payer, payee].map(|account| QueryOperand::Binding {
        binding: plan.field(account, attribute("score")),
    })
}

#[test]
fn a_payer_and_a_payee_nothing_connects_are_every_pair_of_accounts() {
    // Every account with every item.
    let pairs = select(vec![
        Column::Model(Thing::exact(entity("account"))),
        Column::Model(Thing::exact(entity("item"))),
    ]);
    assert_eq!(lints(&pairs), [(DISCONNECTED, "match")]);
    // Nothing relates them: TypeDB answers every pair, and a transfer
    // writes every pair.
    for transfer in [false, true] {
        assert_eq!(payer_and_payee(transfer, &|_, _, _| {}), [DISCONNECTED]);
    }
    // A membership that must not link them connects nothing.
    let unlinked = |plan: &mut PlanBuilder, payer, payee| {
        plan.not();
        let membership = plan.exact(relation());
        plan.links(membership, role(), payer)
            .links(membership, role(), payee)
            .end();
    };
    assert_eq!(payer_and_payee(false, &unlinked), [DISCONNECTED]);
    // Either the payer scores less than the payee, or the payer scores
    // above zero: the second branch leaves them apart.
    let either = |plan: &mut PlanBuilder, payer, payee| {
        let [payer, payee] = scores(plan, payer, payee);
        plan.or()
            .compare(payer.clone(), ValueComparator::Less, payee)
            .or_branch()
            .compare(payer, ValueComparator::Greater, literal(0))
            .end();
    };
    assert_eq!(payer_and_payee(false, &either), [DISCONNECTED]);
    // A score is not a key: many payers can score 3.
    let scored = |plan: &mut PlanBuilder, payer, _| {
        let score = QueryOperand::Binding {
            binding: plan.field(payer, attribute("score")),
        };
        plan.compare(score, ValueComparator::Equal, literal(3));
    };
    assert_eq!(payer_and_payee(true, &scored), [DISCONNECTED]);
}

#[test]
fn a_payer_and_a_payee_compared_linked_found_or_crossed_are_not_linted() {
    // Every account with every item, as the caller says it means.
    let (account, item) = (
        Thing::exact(entity("account")),
        Thing::exact(entity("item")),
    );
    assert_eq!(lints(&cross(&account, &item)), []);
    let crossed = |plan: &mut PlanBuilder, payer, payee| {
        plan.cross(payer, payee);
    };
    let compared = |plan: &mut PlanBuilder, payer, payee| {
        let [payer, payee] = scores(plan, payer, payee);
        plan.compare(payer, ValueComparator::Less, payee);
    };
    let members = |plan: &mut PlanBuilder, payer, payee| {
        let membership = plan.exact(relation());
        plan.links(membership, role(), payer)
            .links(membership, role(), payee);
    };
    // Both branches compare their scores.
    let either = |plan: &mut PlanBuilder, payer, payee| {
        let [payer, payee] = scores(plan, payer, payee);
        plan.or()
            .compare(payer.clone(), ValueComparator::Less, payee.clone())
            .or_branch()
            .compare(payer, ValueComparator::Greater, payee)
            .end();
    };
    for relate in [
        &crossed as &dyn Fn(&mut PlanBuilder, BindingId, BindingId),
        &compared,
        &members,
        &either,
    ] {
        for transfer in [false, true] {
            assert_eq!(payer_and_payee(transfer, relate), [] as [&str; 0]);
        }
    }
    // A transfer that makes them members of one membership relates them.
    let joined = |plan: &mut PlanBuilder, payer, payee| {
        let membership = plan.insert(relation());
        plan.thing_player(membership, role(), payer)
            .thing_player(membership, role(), payee);
    };
    assert_eq!(payer_and_payee(true, &joined), [] as [&str; 0]);
    // The payer found by its key is one account: every payee is one row.
    let found = |plan: &mut PlanBuilder, payer, _| {
        let id = QueryOperand::Binding {
            binding: plan.field(payer, attribute("id")),
        };
        plan.compare(id, ValueComparator::Equal, string("ada"));
    };
    assert_eq!(payer_and_payee(true, &found), [] as [&str; 0]);
}

const DELETED: &str = "lint_deleted_value";

/// The codes `plan` carries.
fn carried(plan: &QueryPlan) -> Vec<&'static str> {
    plan.lints()
        .iter()
        .map(|lint| lint.code().as_str())
        .collect()
}

/// A plan that deletes every item, reading its price in a condition
/// `before` the delete, and answering it `after` it.
fn items_deleted_plan(before: bool, after: bool) -> QueryPlan {
    let mut plan = PlanBuilder::new();
    let item = plan.exact(entity("item"));
    let price = plan.field(item, attribute("price"));
    if before {
        plan.compare(
            QueryOperand::Binding { binding: price },
            ValueComparator::Greater,
            literal(10),
        );
    }
    plan.delete(item);
    if after {
        plan.returning(vec![price]);
    }
    plan.build(&schema(), semantics()).unwrap()
}

/// The lints of [`items_deleted_plan`].
fn items_deleted(before: bool, after: bool) -> Vec<&'static str> {
    let built = items_deleted_plan(before, after);
    plan_lints(&built, &schema(), false, &Default::default())
        .unwrap()
        .iter()
        .map(|lint| lint.code().as_str())
        .collect()
}

#[test]
fn a_price_first_answered_after_its_item_is_deleted_is_the_price_before() {
    // `match $i isa item, has price $p; delete $i;` answering `$p`: TypeDB
    // answers the prices its match read before the delete.
    assert_eq!(items_deleted(false, true), [DELETED]);
}

#[test]
fn a_price_read_before_its_item_is_deleted_or_never_is_not_linted() {
    // The dear items, chosen by their price before the delete.
    assert_eq!(items_deleted(true, true), [] as [&str; 0]);
    assert_eq!(items_deleted(false, false), [] as [&str; 0]);
    // A step that names the item's price after its delete names the item
    // again: it is matched afresh, and the price is the new match's.
    let item = Thing::exact(entity("item"));
    let price = item.field(attribute("price"));
    assert_eq!(
        lints(&plan(&[item.delete(), select(vec![Column::Value(price)])])),
        []
    );
}

const CLEARS: &str = "lint_clear_product";

/// The shop with items that carry several tags and several colours, and
/// purchases of several buyers and several items.
fn several_of_each() -> DeclaredSchema {
    let several = || SchemaAnnotationValue::Cardinality(Cardinality::new(0, None).unwrap());
    let mut facts = schema_facts();
    let color = AttributeId::new("color").unwrap();
    facts.push(SchemaFact::Type(
        TypeFact::new(TypeId::new(TypeKind::Attribute, "color").unwrap()).unwrap(),
    ));
    facts.push(SchemaFact::Value(ValueFact::new(
        ValueFactId::new(color),
        ValueTypeTag::String,
    )));
    facts.push(SchemaFact::Owns(OwnsFact::new(field_of("item", "color"))));
    for field in ["tag", "color"] {
        facts.push(SchemaFact::Annotation(
            AnnotationFact::new(
                AnnotationFactId::new(
                    AnnotationSubjectId::Owns(field_of("item", field)),
                    AnnotationKindId::Card,
                ),
                several(),
            )
            .unwrap(),
        ));
    }
    for role in ["buyer", "item"] {
        let relates = RelatesFactId::new(purchase_type(), role_of(role)).unwrap();
        facts.push(SchemaFact::Annotation(
            AnnotationFact::new(
                AnnotationFactId::new(
                    AnnotationSubjectId::Relates(relates),
                    AnnotationKindId::Card,
                ),
                several(),
            )
            .unwrap(),
        ));
    }
    declare(facts)
}

fn purchase_type() -> TypeId {
    TypeId::new(TypeKind::Relation, "purchase").unwrap()
}

/// The lints of a plan that clears `roles` of every purchase.
fn purchase_cleared_of(roles: &[&str]) -> Vec<&'static str> {
    use type_bridge_contract::query_plan::{DeleteItem, QueryPlan};
    let pipeline = vec![
        Stage::Match {
            patterns: vec![pat(0, purchase_type())],
        },
        Stage::Delete {
            items: roles
                .iter()
                .map(|role| DeleteItem::Players {
                    relation: id(0),
                    role: role_of(role),
                })
                .collect(),
        },
    ];
    let schema = several_of_each();
    let plan = QueryPlan::new(spec(pipeline, vec![]), &schema).unwrap();
    plan_lints(&plan, &schema, false, &Default::default())
        .unwrap()
        .iter()
        .map(|lint| lint.code().as_str())
        .collect()
}

#[test]
fn clearing_an_item_s_tags_and_colours_is_a_row_per_pair_of_them() {
    let item = Thing::exact(entity("item"));
    let both = item.unset(vec![field_of("item", "tag"), field_of("item", "color")]);
    assert_eq!(lints_in(&several_of_each(), &both), [(CLEARS, "delete")]);
    // The same in two steps, and a purchase cleared of its buyers and its
    // items.
    let one_by_one = plan(&[
        item.unset(vec![field_of("item", "tag")]),
        item.unset(vec![field_of("item", "color")]),
    ]);
    assert_eq!(
        lints_in(&several_of_each(), &one_by_one),
        [(CLEARS, "delete")]
    );
    assert_eq!(purchase_cleared_of(&["buyer", "item"]), [CLEARS]);
    // Selecting the items keeps a row per tag cleared.
    let selected = plan(&[
        item.unset(vec![field_of("item", "tag")]),
        select(vec![Column::Model(item.clone())]),
        item.unset(vec![field_of("item", "color")]),
    ]);
    assert_eq!(
        lints_in(&several_of_each(), &selected),
        [(CLEARS, "delete")]
    );
}

#[test]
fn clearing_one_list_of_an_item_or_single_values_is_not_linted() {
    let item = Thing::exact(entity("item"));
    for fields in [
        vec![field_of("item", "tag")],
        vec![field_of("item", "tag"), field_of("item", "stock")],
        vec![field_of("item", "stock"), field_of("item", "price")],
    ] {
        assert_eq!(lints_in(&several_of_each(), &item.unset(fields)), []);
    }
    // A purchase cleared of its buyers alone.
    assert_eq!(purchase_cleared_of(&["buyer"]), [] as [&str; 0]);
    // The tags cleared, then one row per item again: the colours are
    // cleared once per item.
    let one_row_each = plan(&[
        item.unset(vec![field_of("item", "tag")]),
        select(vec![Column::Model(item.clone())]).distinct(),
        item.unset(vec![field_of("item", "color")]),
    ]);
    assert_eq!(lints_in(&several_of_each(), &one_row_each), []);
}

const LINKS: &str = "lint_set_values";

/// The lints of a plan that sets every purchase's buyer to an account
/// `chosen` picks.
fn buyer_set_to(chosen: &dyn Fn(&mut PlanBuilder, BindingId, BindingId)) -> Vec<&'static str> {
    let built = buyer_set_plan(chosen);
    plan_lints(&built, &schema(), false, &Default::default())
        .unwrap()
        .iter()
        .map(|lint| lint.code().as_str())
        .collect()
}

/// A plan that sets each item's purchase's buyer to the `chosen` account.
fn buyer_set_plan(chosen: &dyn Fn(&mut PlanBuilder, BindingId, BindingId)) -> QueryPlan {
    let mut plan = PlanBuilder::new();
    let purchase = plan.exact(purchase_type());
    let item = plan.exact(entity("item"));
    plan.links(purchase, role_of("item"), item);
    let account = plan.exact(entity("account"));
    chosen(&mut plan, item, account);
    plan.update_player(purchase, role_of("buyer"), account);
    plan.build(&schema(), semantics()).unwrap()
}

/// Every account whose score is the item's price.
fn scoring(plan: &mut PlanBuilder, item: BindingId, account: BindingId) {
    let price = plan.field(item, attribute("price"));
    let score = plan.field(account, attribute("score"));
    plan.compare(
        QueryOperand::Binding { binding: score },
        ValueComparator::Equal,
        QueryOperand::Binding { binding: price },
    );
}

#[test]
fn a_buyer_set_from_every_account_scoring_the_price_keeps_the_last_row() {
    // Every account whose score is the item's price is a row of the
    // purchase: TypeDB links each in turn and the last one stays.
    assert_eq!(buyer_set_to(&scoring), [LINKS]);
}

#[test]
fn a_wire_plan_carries_its_statement_s_lints_and_sends_the_same_bytes() {
    // A client sends `match $i isa item, has price $p; delete $i;`
    // answering `$p`, and one setting a purchase's buyer from every
    // account scoring its item's price, as bytes.
    for (built, code) in [
        (items_deleted_plan(false, true), DELETED),
        (buyer_set_plan(&scoring), LINKS),
    ] {
        let bytes = built.canonical_bytes().unwrap();
        let decoded = decode_query_plan(&bytes, &schema()).unwrap();
        assert_eq!(carried(&decoded), [code]);
        // A lint is not part of the plan's bytes.
        assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
    }
    // The dear items' prices, read before the delete, carry none.
    let dear = items_deleted_plan(true, true);
    let decoded = decode_query_plan(&dear.canonical_bytes().unwrap(), &schema()).unwrap();
    assert_eq!(carried(&decoded), [] as [&str; 0]);
}

#[test]
fn every_account_with_every_item_from_a_builder_lints_unless_crossed() {
    let built = |crossed: bool| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let item = plan.exact(entity("item"));
        if crossed {
            plan.cross(account, item);
        }
        plan.returning(vec![account, item]);
        plan.build_selected_plans(
            &schema(),
            semantics(),
            BuildSelection::Recorded,
            SplitLimits::CANONICAL,
        )
        .unwrap()
    };
    let (apart, crossed) = (built(false), built(true));
    assert_eq!(carried(&apart.plans()[0]), [DISCONNECTED]);
    assert_eq!(carried(&crossed.plans()[0]), [] as [&str; 0]);
    // The bytes cannot say the caller crossed them: sent as a wire plan,
    // the crossed statement is every pair again, and lints.
    let bytes = crossed.plans()[0].canonical_bytes().unwrap();
    assert_eq!(bytes, apart.plans()[0].canonical_bytes().unwrap());
    let decoded = decode_query_plan(&bytes, &schema()).unwrap();
    assert_eq!(carried(&decoded), [DISCONNECTED]);
}

#[test]
fn the_first_card_stocked_is_cut_from_as_many_rows_as_the_plan_is_given() {
    use type_bridge_contract::query_plan::InputRow;
    // Stock a card per given code, and answer the first.
    let mut plan = PlanBuilder::new();
    let code = plan.input("code", ValueTypeTag::String, false);
    let card = plan.insert(entity("item"));
    plan.thing_field(
        card,
        field_of("item", "item-id"),
        QueryOperand::Input { column: code },
    );
    plan.limit(1).returning(vec![card]);
    let template = plan
        .build_selected_plans(
            &schema(),
            semantics(),
            BuildSelection::Recorded,
            SplitLimits::CANONICAL,
        )
        .unwrap()
        .plans()[0]
        .clone();
    let given = |codes: &[&str]| {
        codes
            .iter()
            .map(|code| {
                InputRow::new(vec![Some(CanonicalValue::String(
                    CanonicalString::new(*code).unwrap(),
                ))])
            })
            .collect::<Vec<_>>()
    };
    // One code is one card; three are three cards, and which comes first
    // is TypeDB's.
    let gift = template
        .with_given_rows(given(&["gift"]), &schema())
        .unwrap();
    assert_eq!(carried(&gift), [] as [&str; 0]);
    let three = gift
        .with_given_rows(given(&["gift", "loyalty", "promo"]), &schema())
        .unwrap();
    assert_eq!(carried(&three), [WINDOW]);
    let again = three.with_given_rows(given(&["gift"]), &schema()).unwrap();
    assert_eq!(carried(&again), [] as [&str; 0]);
}

#[test]
fn a_buyer_set_to_one_account_found_by_its_key_is_not_linted() {
    let ada = |plan: &mut PlanBuilder, _, account| {
        let id = plan.field(account, attribute("id"));
        plan.compare(
            QueryOperand::Binding { binding: id },
            ValueComparator::Equal,
            string("ada"),
        );
    };
    assert_eq!(buyer_set_to(&ada), [] as [&str; 0]);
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
        .with("query_plan_stage_unknown_binding", LintLevel::Allow)
        .unwrap_err();
    assert_eq!(refused.code(), ErrorCode::UNKNOWN_LINT_CODE);
}

#[test]
fn the_error_table_and_the_reference_name_exactly_the_lints_of_the_lint_table() {
    let mut table: Vec<&str> = ErrorCode::all()
        .map(ErrorCode::as_str)
        .filter(|code| code.starts_with("lint_"))
        .collect();
    table.sort_unstable();
    let mut lints: Vec<&str> = LINTS.iter().map(|lint| lint.code().as_str()).collect();
    lints.sort_unstable();
    assert_eq!(table, lints);

    // The reference's "Lints" section has one table row per lint, its
    // code in the first cell.
    let reference = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../docs/reference/query-plan.md"),
    )
    .unwrap();
    let (_, section) = reference.split_once("\n## Lints\n").unwrap();
    let section = section.split("\n## ").next().unwrap();
    let mut documented: Vec<&str> = section
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|cell| cell.split_once('`'))
        .map(|(code, _)| code)
        .filter(|code| code.starts_with("lint_"))
        .collect();
    documented.sort_unstable();
    assert_eq!(documented, lints);
}

fn field_of(owner: &str, name: &str) -> OwnsFactId {
    OwnsFactId::new(entity(owner), attribute(name)).unwrap()
}

fn role_of(name: &str) -> RoleId {
    RoleId::new("purchase", name).unwrap()
}
