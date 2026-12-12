//! The shop checkout of the `writes` SDK conformance suite, in Rust.
//!
//! A checkout takes a whole cart at once: every line must be in stock and
//! the account must cover the total, and then every stock, the balance and
//! the order lines change together. So a cart is one statement, and one
//! statement is one TypeQL query. If any check fails the match is empty,
//! nothing is written, and the statement counts 0 rows: check the answer.
//! Several statements staged in one transaction commit together, and each
//! sees the writes staged before it.
//!
//! The race step has several buyers commit one cart for the last lamp at
//! once; the losers get a retry-safe conflict and run their whole
//! transaction again, where the lamp is gone.
//!
//! When a live target is configured, it runs the steps of
//! tests/contracts/sdk_conformance/writes/shop/program.json directly and over
//! the proxy, and prints one JSON report. `models` is the crate generated
//! from tests/contracts/sdk_conformance/writes/shop.

use std::sync::Arc;

use models::*;
use serde_json::{Map, Value as Json, json};
use tokio::sync::Barrier;
use tokio::task::JoinSet;
use type_bridge::failure::{Failure, Reason};
use type_bridge::step::{AllowedIn, Binding, IntoPlan, Plan, Read, Transaction, Write};
use type_bridge::{
    Connection, ConnectionOptions, Database, ProxyConnectionPolicy, ProxyDatabase, ProxyEndpoint,
    Result,
};

/// A statement that answers how many rows it matched.
type Count<K> = Plan<u64, K, AppSchema>;

/// Three accounts in one statement, counted.
fn seed_accounts() -> Count<Write> {
    let rows = [("A1", 100), ("A2", 30), ("R1", 100)];
    Account::insert_many(
        rows.map(|(key, balance)| Account::insert(key.to_owned()).balance(balance)),
    )
    .count()
}

/// Four items with a price and a stock in one statement, counted.
fn seed_items() -> Count<Write> {
    let rows = [
        ("pen", 3, 10),
        ("book", 40, 1),
        ("mug", 12, 5),
        ("lamp", 10, 1),
    ];
    Item::insert_many(
        rows.map(|(key, price, stock)| Item::insert(key.to_owned()).price(price).stock(stock)),
    )
    .count()
}

// --8<-- [start:checkout]
/// The whole cart in one query: check every line and the total, then write.
fn checkout(account_id: &str, order_id: &str, cart: &[(&str, i64)]) -> Count<Write> {
    let lines: Vec<(Binding<Item>, i64)> = cart
        .iter()
        .map(|&(sku, quantity)| (Item::get(sku).where_(Item::STOCK.ge(quantity)), quantity))
        .collect();
    // Each use of the total reads the prices again, as in the other SDKs.
    let total = || {
        lines
            .iter()
            .map(|(item, quantity)| item.price() * *quantity)
            .reduce(|sum, cost| sum + cost)
            .expect("a cart has at least one line")
    };
    // The buyer is matched first, so its match holds every check.
    let buyer = Account::get(account_id).where_(Account::BALANCE.ge(total()));
    let order = |(item, quantity): &(Binding<Item>, i64)| {
        OrderLine::insert()
            .order_id(order_id)
            .quantity(*quantity)
            .buyer(&buyer)
            .item(item)
    };
    // `plan` takes a tuple, so a cart of any length joins from its last step
    // back: buyer, every stock, the balance, then every order line.
    let (last, rest) = lines.split_last().expect("a cart has at least one line");
    let mut steps = plan((order(last),));
    for line in rest.iter().rev() {
        steps = plan((order(line), steps));
    }
    steps = plan((
        buyer.set(Account::BALANCE, buyer.balance() - total()),
        steps,
    ));
    for (item, quantity) in lines.iter().rev() {
        steps = plan((item.set(Item::STOCK, item.stock() - *quantity), steps));
    }
    plan((buyer, steps)).count()
}
// --8<-- [end:checkout]

/// Count the accounts whose id and balance hold the given values.
fn balance_is(account_id: &str, value: i64) -> Count<Read> {
    Account::get(account_id)
        .where_(Account::BALANCE.eq(value))
        .count()
}

/// Count the items whose sku and stock hold the given values.
fn stock_is(sku: &str, value: i64) -> Count<Read> {
    Item::get(sku).where_(Item::STOCK.eq(value)).count()
}

fn lines() -> Count<Read> {
    OrderLine::all().count()
}

type Steps = &'static [(&'static str, &'static [&'static str])];

const STEPS: Steps = &[
    ("seed", &["seed_accounts", "seed_items"]),
    ("checkout", &["checkout_a1"]),
    (
        "checked_out",
        &["a1_paid", "book_sold_out", "pens_left", "lines"],
    ),
    ("sold_out", &["checkout_a2"]),
    ("short", &["checkout_short"]),
    ("unchanged", &["mugs_kept", "a2_kept", "lines"]),
    ("two_carts", &["checkout_a2_mug", "checkout_a2_pens"]),
    ("final", &["a2_spent", "pens_final", "mugs_final", "lines"]),
    ("race", &["race_lamp"]),
    ("raced", &["lamp_sold_out", "r1_paid_once", "lines"]),
];
/// The race step: this many buyers commit its one statement at once.
const BUYERS: usize = 8;
const ATTEMPTS: usize = 20;

/// The program's statements: writes run in write transactions, the counts
/// that check the state in read transactions.
struct Statements {
    writes: Vec<(&'static str, Count<Write>)>,
    reads: Vec<(&'static str, Count<Read>)>,
}

fn named<T: Clone>(statements: &[(&'static str, T)], names: &[&str]) -> Vec<T> {
    names
        .iter()
        .map(|name| {
            statements
                .iter()
                .find(|(candidate, _)| candidate == name)
                .map(|(_, statement)| statement.clone())
                .expect("every step names a statement")
        })
        .collect()
}

// --8<-- [start:stage]
/// Stage `statements` in one transaction, commit once, and read their counts.
async fn run<K: AllowedIn<K> + AllowedIn<Write>>(
    mut tx: Transaction<AppSchema, K>,
    statements: Vec<Count<K>>,
) -> Result<Vec<u64>> {
    let mut staged = Vec::new();
    for statement in statements {
        staged.push(tx.stage(statement)?);
    }
    tx.commit().await?;
    // The transaction committed; each answer is known only now.
    staged.iter().map(|count| count.result()).collect()
}
// --8<-- [end:stage]

// --8<-- [start:race]
/// One buyer: stage `statement`, wait for every buyer on the first attempt,
/// then commit; rerun the whole transaction after a retry-safe conflict.
/// Answers the statement's count and how many conflicts it retried.
async fn buyer(
    db: Arc<Connection<AppSchema>>,
    statement: Count<Write>,
    ready: Arc<Barrier>,
) -> Result<(u64, usize)> {
    let mut conflicts = 0;
    for attempt in 0..ATTEMPTS {
        let staged = match db.write_transaction().await {
            Ok(mut tx) => tx.stage(statement.clone()).map(|bought| (tx, bought)),
            Err(error) => Err(error),
        };
        if attempt == 0 {
            // Wait even when staging failed, so the other buyers never hang.
            ready.wait().await;
        }
        let (mut tx, bought) = staged?;
        match tx.commit().await {
            Ok(()) => return Ok((bought.result()?, conflicts)),
            Err(error) => {
                let conflict = error.failure().is_some_and(|failure| {
                    error.retry_safe()
                        && matches!(
                            failure,
                            Failure::Rejected {
                                reason: Reason::Conflict { .. },
                                ..
                            }
                        )
                });
                if !conflict || attempt + 1 == ATTEMPTS {
                    return Err(error);
                }
                conflicts += 1;
            }
        }
    }
    unreachable!("the last attempt returns")
}

/// BUYERS buyers commit `statement` at once; answer the sum of their counts.
///
/// Each buyer stages the statement in its own transaction and waits until
/// every buyer has staged, so the commits overlap. A buyer that loses the
/// race gets a retry-safe conflict and nothing it staged is stored; it runs
/// the whole transaction again on a fresh snapshot, where the lamp is gone.
async fn race(db: &Arc<Connection<AppSchema>>, statement: &Count<Write>) -> Result<u64> {
    let ready = Arc::new(Barrier::new(BUYERS));
    let mut buyers = JoinSet::new();
    for _ in 0..BUYERS {
        buyers.spawn(buyer(Arc::clone(db), statement.clone(), Arc::clone(&ready)));
    }
    let mut bought = 0;
    let mut conflicts = 0;
    let mut first_error = None;
    while let Some(joined) = buyers.join_next().await {
        match joined.expect("a buyer task panicked") {
            Ok((count, retried)) => {
                bought += count;
                conflicts += retried;
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    // Diagnostic only: how many commits lost and were retried varies by run.
    eprintln!("race: {conflicts} conflicts retried");
    Ok(bought)
}
// --8<-- [end:race]

/// Run every step; the race step runs its statement once per buyer at once.
async fn steps(db: &Arc<Connection<AppSchema>>, statements: &Statements) -> Result<Json> {
    let mut results = Map::new();
    for &(step, names) in STEPS {
        let counts = if step == "race" {
            let [statement] = &named(&statements.writes, names)[..] else {
                panic!("the race step races one statement");
            };
            vec![race(db, statement).await?]
        } else if matches!(step, "checked_out" | "unchanged" | "final" | "raced") {
            let tx = db.read_transaction().await?;
            run(tx, named(&statements.reads, names)).await?
        } else {
            let tx = db.write_transaction().await?;
            run(tx, named(&statements.writes, names)).await?
        };
        let answers = names
            .iter()
            .zip(counts)
            .map(|(name, count)| ((*name).to_owned(), json!(["count", count])));
        results.insert(step.to_owned(), Json::Object(answers.collect()));
    }
    Ok(Json::Object(results))
}

/// The statement's one plan, from the plan bytes accessor, as hex.
fn plan_hex(statement: &impl IntoPlan) -> Result<Json> {
    let [plan] = &statement.plan_bytes()?[..] else {
        panic!("a shop statement is one plan");
    };
    Ok(Json::String(
        plan.iter().map(|byte| format!("{byte:02x}")).collect(),
    ))
}

#[tokio::main]
async fn main() -> Result<()> {
    let statements = Statements {
        writes: vec![
            ("seed_accounts", seed_accounts()),
            ("seed_items", seed_items()),
            (
                "checkout_a1",
                checkout("A1", "O1", &[("pen", 2), ("book", 1)]),
            ),
            (
                "checkout_a2",
                checkout("A2", "O2", &[("mug", 1), ("book", 1)]),
            ),
            ("checkout_short", checkout("A2", "O3", &[("mug", 3)])),
            ("checkout_a2_mug", checkout("A2", "O4", &[("mug", 1)])),
            ("checkout_a2_pens", checkout("A2", "O5", &[("pen", 6)])),
            ("race_lamp", checkout("R1", "L1", &[("lamp", 1)])),
        ],
        reads: vec![
            ("a1_paid", balance_is("A1", 54)),
            ("book_sold_out", stock_is("book", 0)),
            ("pens_left", stock_is("pen", 8)),
            ("lines", lines()),
            ("mugs_kept", stock_is("mug", 5)),
            ("a2_kept", balance_is("A2", 30)),
            ("a2_spent", balance_is("A2", 0)),
            ("pens_final", stock_is("pen", 2)),
            ("mugs_final", stock_is("mug", 4)),
            ("lamp_sold_out", stock_is("lamp", 0)),
            ("r1_paid_once", balance_is("R1", 90)),
        ],
    };
    let mut encoded = Map::new();
    for (name, statement) in &statements.writes {
        encoded.insert((*name).to_owned(), plan_hex(statement)?);
    }
    for (name, statement) in &statements.reads {
        encoded.insert((*name).to_owned(), plan_hex(statement)?);
    }
    let mut results = Map::new();
    if let Some(database) = std::env::var("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE")
        .ok()
        .filter(|name| !name.is_empty())
    {
        let env =
            |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.into());
        let mut options = ConnectionOptions::new(env("TYPEDB_ADDRESS", "localhost:1729"), database)
            .http_port(
                env("TYPEDB_HTTP_PORT", "8000")
                    .parse()
                    .expect("TYPEDB_HTTP_PORT"),
            );
        if std::env::var_os("TYPEDB_USERNAME").is_some()
            || std::env::var_os("TYPEDB_PASSWORD").is_some()
        {
            options = options.credentials(
                std::env::var("TYPEDB_USERNAME").unwrap_or_default(),
                std::env::var("TYPEDB_PASSWORD").unwrap_or_default(),
            );
        }
        let db = Database::connect(options).await?.with_schema(SCHEMA)?;
        let db = Arc::new(Connection::Direct(db));
        results.insert("direct".to_owned(), steps(&db, &statements).await?);
    }
    if let Some(endpoint) = std::env::var("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT")
        .ok()
        .filter(|url| !url.is_empty())
    {
        let proxy =
            ProxyDatabase::connect(ProxyConnectionPolicy::new(ProxyEndpoint::new(endpoint)))
                .await?
                .with_schema(SCHEMA)?;
        let db = Arc::new(Connection::Proxy(proxy));
        results.insert("proxy".to_owned(), steps(&db, &statements).await?);
    }
    let report = json!({"binding": "rust", "plans": encoded, "results": results});
    println!("{report}");
    Ok(())
}
