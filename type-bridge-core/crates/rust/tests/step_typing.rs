//! Plans as typed step values, offline: each plan's static type is written
//! out, its program builds and explains without a connection, and the
//! core's recorded result fits the type.

#[path = "support/purchase_models.rs"]
mod purchase_models;
#[path = "support/step_models.rs"]
mod step_models;

use purchase_models::Shop;
use std::marker::PhantomData;
use step_models::*;

use type_bridge::step::{
    Decode, IntoPlan, RowStage, Rows, Write, count, cross, max, mean, optional, plan, select, sum,
};

/// The core's recorded result for `plan`, checked against its type.
fn fits<P: IntoPlan>(plan: &P, name: &str) -> String {
    let (step, _) = plan.__statement();
    let program = type_bridge::__steps::program::<P::Schema>(&step)
        .unwrap_or_else(|error| panic!("{name} builds: {error}"));
    plan.explain().expect("explains without a connection");
    assert!(
        <P::Out as Decode>::__accepts(program.result()),
        "{:?} does not fit {}",
        program.result(),
        std::any::type_name::<P::Out>()
    );
    format!("{:?}", program.result())
        .split(['(', ' ', '{'])
        .next()
        .unwrap()
        .to_owned()
}

fn purchase(order: &str) -> Rows<Purchase, Write, Shop> {
    let item = Item::get("I1").where_(Item::STOCK.gt(0));
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
    plan((
        item.set(Item::STOCK, item.stock() - 1),
        buyer.set(Account::BALANCE, buyer.balance() - item.price()),
        Purchase::insert().order_id(order).buyer(&buyer).item(&item),
    ))
}

fn out<P: IntoPlan>(_: &P) -> PhantomData<P::Out> {
    PhantomData
}

/// `plan` fires to `$out`, and the core records `$shape`.
macro_rules! check {
    ($plan:expr => $out:ty, $shape:literal) => {{
        let plan = $plan;
        let _: PhantomData<$out> = out(&plan);
        assert_eq!(
            fits(&plan, stringify!($plan)),
            $shape,
            "{}",
            stringify!($plan)
        );
    }};
}

#[test]
fn every_result_type_fits_what_the_core_records() {
    let item = Item::get("I1");
    let buyer = Account::get("A1");

    check!(purchase("O1") => Vec<Purchase>, "Rows");
    check!(purchase("O1").first() => Option<Purchase>, "Optional");
    check!(purchase("O1").count() => u64, "Count");

    check!(Item::get("I1") => Option<Item>, "Optional");
    check!(Item::get("I1").one() => Item, "One");
    check!(Item::where_(Item::PRICE.ge(10)).limit(10) => Vec<Item>, "Rows");
    check!(Item::all().sort((Item::PRICE.desc(), Item::ITEM_ID)).offset(1).limit(2) => Vec<Item>, "Rows");
    check!(Item::where_(!Item::PRICE.gt(5).or(Item::STOCK.eq(0))) => Vec<Item>, "Rows");
    check!(Item::all().count() => u64, "Count");
    check!(Item::all().exists() => bool, "Exists");
    check!(
        Item::all().reduce((count(), sum(Item::PRICE), max(Item::STOCK), mean(Item::PRICE)))
            => (u64, i64, Option<i64>, Option<f64>),
        "Values"
    );
    check!(Account::all().group_by(Account::BALANCE).reduce((count(),)) => Vec<(i64, (u64,))>, "Values");

    let lines = Purchase::where_(Purchase::BUYER.eq(&buyer));
    check!(select((&buyer, &lines)).limit(10) => Vec<(Account, Purchase)>, "Rows");
    check!(select((&buyer, optional(&lines))) => Vec<(Account, Option<Purchase>)>, "Rows");
    check!(cross((&Account::all(), &Item::all())).limit(10) => Vec<(Account, Item)>, "Rows");

    // An insert of literals is one model; one that reads a binding is rows.
    check!(Item::insert().item_id("M1").price(3) => Item, "One");
    check!(Item::insert().item_id("M2").price(item.price()) => Vec<Item>, "Rows");
    check!(Account::put().account_id("A3") => Account, "One");
    // A literal insert after a match is at most one row; `Vec` widens it.
    check!(plan((item.set(Item::STOCK, 2), Item::insert().item_id("M3"))) => Vec<Item>, "Optional");

    check!(item.set(Item::STOCK, 0).set(Item::PRICE, 5) => Vec<Item>, "Rows");
    check!(item.delete() => Vec<Item>, "Rows");
    check!(item.delete().count() => u64, "Count");
}

/// The design's write that ends in a selection of models types, but the
/// core does not fetch several models after a write yet.
#[test]
fn a_write_ending_in_a_selection_of_models_is_refused_by_the_core() {
    let item = Item::get("I1");
    let order = Purchase::insert().buyer(&Account::get("A1")).item(&item);
    let pairs = plan((item.set(Item::STOCK, 0), &order, select((&order, &item))));
    let _: PhantomData<Vec<(Purchase, Item)>> = out(&pairs);
    let error = pairs.explain().expect_err("refused");
    assert_eq!(error.code().as_str(), "plan_returning_models_after_write");
}

#[test]
fn a_literal_outside_its_domain_fails_when_the_plan_is_explained() {
    let oversize = "x".repeat(2 * 1024 * 1024);
    let plan = Item::where_(Item::ITEM_ID.eq(oversize.as_str())).limit(1);
    let error = plan.explain().expect_err("an oversize string is refused");
    assert_eq!(
        error.code().as_str(),
        "canonical_string_limit_exceeded",
        "{error}"
    );
}

#[test]
fn the_purchase_records_the_core_calls_it_spells() {
    use type_bridge::__steps::{Thing, Value, insert, plan as core_plan};
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::ArithOp;
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};
    let attribute = |name| AttributeId::new(name).unwrap();
    let entity = |name| TypeId::new(TypeKind::Entity, name).unwrap();
    let relation = TypeId::new(TypeKind::Relation, "purchase").unwrap();
    let owns = |owner: &TypeId, name| OwnsFactId::new(owner.clone(), attribute(name)).unwrap();
    let text =
        |value: &str| Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()));
    let long = |value| Value::literal(CanonicalValue::Long(value));
    let item = Thing::get(entity("item"), attribute("item-id"), text("I1"));
    let item = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let buyer = Thing::get(entity("account"), attribute("account-id"), text("A1"));
    let buyer = buyer.and(buyer.field(attribute("balance")).compare(
        ValueComparator::GreaterOrEqual,
        &item.field(attribute("price")),
    ));
    let take = item.set(vec![(
        owns(&entity("item"), "stock"),
        Value::arith(ArithOp::Sub, item.field(attribute("stock")), long(1)),
    )]);
    let charge = buyer.set(vec![(
        owns(&entity("account"), "balance"),
        Value::arith(
            ArithOp::Sub,
            buyer.field(attribute("balance")),
            item.field(attribute("price")),
        ),
    )]);
    let (record, _) = insert(
        relation.clone(),
        vec![(owns(&relation, "order-id"), text("O1"))],
        vec![
            (RoleId::new("purchase", "buyer").unwrap(), buyer),
            (RoleId::new("purchase", "item").unwrap(), item),
        ],
    );
    let native = type_bridge::__steps::program::<Shop>(&core_plan(&[take, charge, record]))
        .expect("native builds");
    let typed = purchase("O1").explain().expect("typed explains");
    assert_eq!(
        typed.canonical_bytes().unwrap(),
        native.explain().unwrap().canonical_bytes().unwrap(),
        "the typed purchase is the native step purchase"
    );
}
