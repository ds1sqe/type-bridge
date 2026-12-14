//! Plans as typed step values, offline: each plan's static type is written
//! out, its program builds and explains without a connection, and the
//! core's recorded result fits the type.

#[path = "support/native_purchase.rs"]
mod native_purchase;
#[path = "support/purchase_models.rs"]
mod purchase_models;
#[path = "support/step_models.rs"]
mod step_models;

use purchase_models::Shop;
use std::marker::PhantomData;
use step_models::*;

use type_bridge::step::{
    Decode, IntoPlan, RowStage, collect, count, cross, max, mean, optional, plan, reachable,
    select, sum,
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

    check!(Item::all() => Vec<Item>, "Rows");
    // A key lookup answers rows, as TypeDB does; only `first()` and
    // `one()` narrow.
    check!(Item::get("I1") => Vec<Item>, "Rows");
    check!(Item::get("I1").first() => Option<Item>, "Optional");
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
    check!(
        Account::all().group_by((Account::BALANCE, Account::ACCOUNT_ID)).reduce((count(),))
            => Vec<((i64, String), (u64,))>,
        "Values"
    );

    // A binding key groups by its things, TypeQL's `groupby $account`: the
    // core answers rows of the model and its reductions.
    let accounts = Account::all();
    check!(accounts.clone().group_by(&accounts).reduce((count(),)) => Vec<(Account, (u64,))>, "Rows");
    check!(
        accounts.clone().group_by((&accounts, Account::BALANCE)).reduce((count(), sum(Account::BALANCE)))
            => Vec<((Account, i64), (u64, i64))>,
        "Rows"
    );

    // A role condition on the player's binding collects a relation's players.
    let (orders, payers) = (Purchase::all(), Account::all());
    let paying = payers.where_(Purchase::BUYER.of(&orders));
    check!(plan((orders.clone(), select((&orders, collect(&paying))))) => Vec<(Purchase, Vec<Account>)>, "Rows");
    let _: std::marker::PhantomData<type_bridge::step::Read> =
        kind(&plan((orders.clone(), select((&orders, collect(&paying))))));

    let lines = Purchase::where_(Purchase::BUYER.eq(&buyer));
    check!(select((&buyer, &lines)).limit(10) => Vec<(Account, Purchase)>, "Rows");
    check!(select((&buyer, optional(&lines))) => Vec<(Account, Option<Purchase>)>, "Rows");
    check!(select((&buyer, collect(&lines))) => Vec<(Account, Vec<Purchase>)>, "Rows");
    check!(cross((&Account::all(), &Item::all())).limit(10) => Vec<(Account, Item)>, "Rows");
    // Cross rows sort by values of both bindings, as TypeQL's `sort $a, $b;`.
    let (left, right) = (Account::all(), Item::all());
    check!(
        cross((&left, &right)).sort((left.balance(), right.item_id().desc())).limit(10)
            => Vec<(Account, Item)>,
        "Rows"
    );
    // An item one purchase away from its buyer, TypeQL's hop chain.
    let (buyers, bought) = (Account::all(), Item::all());
    let hop = reachable(&buyers, &bought, Purchase::BUYER, Purchase::ITEM, 1..=1);
    check!(select((&buyers, &bought.clone().where_(hop))) => Vec<(Account, Item)>, "Rows");

    // Every insert answers its rows, as TypeDB does: an insert of
    // literals one row, one that reads a binding a row per match. Only
    // `one()` and `first()` narrow.
    check!(Item::insert().item_id("M1").price(3) => Vec<Item>, "Rows");
    check!(Item::insert().item_id("M1").price(3).one() => Item, "One");
    let priced = item.clone().where_(Item::PRICE.ge(i64::MIN));
    check!(Item::insert().item_id("M2").price(priced.price()) => Vec<Item>, "Rows");
    check!(Account::put().account_id("A3") => Vec<Account>, "Rows");
    check!(plan((item.set(Item::STOCK, 2), Item::insert().item_id("M3"))) => Vec<Item>, "Rows");

    check!(item.set(Item::STOCK, 0).set(Item::PRICE, 5) => Vec<Item>, "Rows");
    check!(item.delete() => Vec<Item>, "Rows");
    check!(item.delete().count() => u64, "Count");

    // A relation's players change by link and unlink, as in TypeQL.
    let order = Purchase::where_(Purchase::BUYER.eq(&buyer));
    let other = Account::get("A2");
    check!(plan((other.clone(), order.unlink(Purchase::BUYER, &buyer), order.link(Purchase::BUYER, &other))) => Vec<Purchase>, "Rows");
}

#[test]
fn a_write_selects_the_inserted_purchase_and_its_item() {
    let item = Item::get("I1");
    let order = Purchase::insert().buyer(&Account::get("A1")).item(&item);
    let pairs = plan((item.set(Item::STOCK, 0), &order, select((&order, &item))));
    check!(pairs.clone() => Vec<(Purchase, Item)>, "Rows");
    check!(pairs.clone().limit(2) => Vec<(Purchase, Item)>, "Rows");
    check!(pairs.clone().first() => Option<(Purchase, Item)>, "Optional");
    check!(pairs.one() => (Purchase, Item), "One");
}

fn kind<P: IntoPlan>(_: &P) -> PhantomData<P::Kind> {
    PhantomData
}

/// A joined plan runs as TypeDB runs its pipeline: in a read transaction
/// when every stage reads, in a write one when any stage writes.
#[test]
fn a_joined_plan_reads_only_when_every_step_reads() {
    use type_bridge::step::{Read, Write};

    let buyer = Account::all();
    let lines = Purchase::where_(Purchase::BUYER.eq(&buyer));
    let _: PhantomData<Read> = kind(&plan((lines.clone(), select((&buyer, collect(&lines))))));
    let _: PhantomData<Read> = kind(&plan((lines.clone(), buyer.clone())));
    let _: PhantomData<Read> = kind(&plan((
        lines.clone(),
        buyer.clone().group_by(Account::BALANCE).reduce((count(),)),
    )));
    let _: PhantomData<Write> = kind(&plan((buyer.set(Account::BALANCE, 0), lines.clone())));
    let _: PhantomData<Write> = kind(&plan((lines.clone(), buyer.delete())));
    let order = Purchase::insert().buyer(&buyer).item(&Item::get("I1"));
    let _: PhantomData<Write> = kind(&plan((&order, select((&order, &buyer)))));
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
    let typed = purchase("O1").explain().expect("typed explains");
    assert_eq!(
        typed.canonical_bytes().unwrap(),
        native_purchase::native_purchase::<Shop>("O1")
            .canonical_bytes()
            .unwrap(),
        "the typed purchase is the native step purchase"
    );
}

/// The purchase's players set item first: the insert links them in the
/// relation's role order, buyer then item, as Python, TypeScript and C do,
/// so both call orders record the native purchase.
#[test]
fn the_purchase_records_one_plan_whatever_order_its_players_are_set_in() {
    let item = Item::get("I1").where_(Item::STOCK.gt(0));
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
    let item_first = plan((
        buyer.clone(),
        item.set(Item::STOCK, item.stock() - 1),
        buyer.set(Account::BALANCE, buyer.balance() - item.price()),
        Purchase::insert().item(&item).order_id("O1").buyer(&buyer),
    ));
    let native = native_purchase::native_purchase::<Shop>("O1");
    for (order, typed) in [("buyer first", purchase("O1")), ("item first", item_first)] {
        assert_eq!(
            typed.explain().unwrap().canonical_bytes().unwrap(),
            native.canonical_bytes().unwrap(),
            "{order}"
        );
    }
}

/// A checkout line of two charges the buyer who can pay the item's price
/// times the quantity. Rust's `*` records the core's `mul`, the call
/// Python's `*` and TypeScript's `mul` make; `/` and `%` record `div` and
/// `mod` the same way. As in TypeDB, a quotient is a double and the
/// remainder of two integers an integer.
#[test]
fn a_line_total_is_the_price_times_the_quantity() {
    use type_bridge::__codegen::CanonicalDouble;
    use type_bridge::__steps::{Value, get, plan as native_plan, program};
    use type_bridge::step::Expr;
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::ArithOp;
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};

    let quantity = 2;
    let item = Item::get("I1");
    let _: Expr<Option<CanonicalDouble>, Shop> = item.price() / quantity;
    let _: Expr<Option<i64>, Shop> = item.price() % quantity;
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price() * quantity));
    let checkout = plan((
        buyer.clone(),
        buyer.set(Account::BALANCE, buyer.balance() - item.price() * quantity),
    ));

    let attribute = |name| AttributeId::new(name).unwrap();
    let account = TypeId::new(TypeKind::Entity, "account").unwrap();
    let text = |value| Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()));
    let item = get(
        TypeId::new(TypeKind::Entity, "item").unwrap(),
        attribute("item-id"),
        text("I1"),
    );
    // Each use reads the price afresh, as each `item.price()` call does.
    let total = || {
        Value::arith(
            ArithOp::Mul,
            item.field(attribute("price")),
            Value::literal(CanonicalValue::Long(quantity)),
        )
    };
    let buyer = get(account.clone(), attribute("account-id"), text("A1"));
    let buyer = buyer.and(
        buyer
            .field(attribute("balance"))
            .compare(ValueComparator::GreaterOrEqual, &total()),
    );
    let charge = buyer.set(vec![(
        OwnsFactId::new(account, attribute("balance")).unwrap(),
        Value::arith(ArithOp::Sub, buyer.field(attribute("balance")), total()),
    )]);
    let native = native_plan(&[buyer.step(), charge]);
    assert_eq!(
        checkout.explain().unwrap().canonical_bytes().unwrap(),
        program::<Shop>(&native)
            .unwrap()
            .explain()
            .unwrap()
            .canonical_bytes()
            .unwrap()
    );
}

#[test]
fn clearing_an_optional_field_records_unset_after_assignments() {
    use type_bridge::__steps::{Thing, Value, program};
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::value::CanonicalValue;

    let items = Item::all();
    check!(items.set(Item::PRICE, None) => Vec<Item>, "Rows");
    check!(items.set(Item::PRICE, None).count() => u64, "Count");

    let item = TypeId::new(TypeKind::Entity, "item").unwrap();
    let thing = Thing::subtypes(item.clone());
    let field = |name| OwnsFactId::new(item.clone(), AttributeId::new(name).unwrap()).unwrap();
    let native = thing
        .set(vec![(
            field("stock"),
            Value::literal(CanonicalValue::Long(3)),
        )])
        .unset(&thing, vec![field("price")]);
    let expected = program::<Shop>(&native).unwrap().explain().unwrap();
    for update in [
        items.set(Item::STOCK, 3).set(Item::PRICE, None),
        items.set(Item::PRICE, None).set(Item::STOCK, 3),
    ] {
        assert_eq!(update.explain().unwrap(), expected);
    }
}

#[test]
fn window_before_group_by() {
    let accounts = Account::all();
    let groups = plan((
        accounts.clone().limit(1),
        accounts.group_by(Account::BALANCE).reduce((count(),)),
    ));
    fits(&groups, "group the first account");
}

#[test]
fn a_present_field_is_owned_and_its_negation_owns_none() {
    use type_bridge::__steps::{Thing, program};
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};

    let thing = Thing::subtypes(TypeId::new(TypeKind::Entity, "item").unwrap());
    let price = AttributeId::new("price").unwrap();
    let priced = thing.and(thing.has(price.clone()));
    let unpriced = thing.and(thing.has(price).not());
    for (typed, native) in [
        (Item::where_(Item::PRICE.is_present()), priced),
        (Item::where_(!Item::PRICE.is_present()), unpriced),
    ] {
        let expected = program::<Shop>(&native.step()).unwrap().explain().unwrap();
        assert_eq!(typed.explain().unwrap(), expected);
    }
}
