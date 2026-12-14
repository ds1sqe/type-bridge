//! The purchase program of the `writes` SDK conformance suite, in Rust.
//!
//! Every plan is a step statement of the generated crate. When a live target
//! is configured, the program runs them directly and over the proxy: seed,
//! stage the purchase, a touch and a batch of 50 orders in one transaction,
//! commit, and read the state back; then the journeys (a put, an update
//! answering rows, an insert whose players it inserts, a delete) in one
//! transaction, and a second read; last, a doctor staged and rolled back
//! before another is staged and committed in the same transaction. It
//! prints one JSON report. `models` is the crate generated from
//! tests/contracts/sdk_conformance/writes/purchase (or the constraints or
//! subtypes suite, with the feature of that name).

use models::*;
use serde_json::{Map, Value as Json, json};
use type_bridge::step::{IntoPlan, Plan, Read, Staged, Transaction, Write};
use type_bridge::{
    Connection, ConnectionOptions, Database, ProxyConnectionPolicy, ProxyDatabase, ProxyEndpoint,
    Result,
};

// The constraints and subtypes suites use only some kinds.
#[cfg_attr(any(feature = "constraints", feature = "subtypes"), allow(dead_code))]
/// One statement of the program, by what it answers.
enum Statement {
    /// A write that answers how many rows it wrote.
    Written(Plan<u64, Write, AppSchema>),
    /// A write that answers the doctors it updated.
    Updated(type_bridge::step::Set<Doctor>),
    /// A read that answers how many rows match.
    Count(Plan<u64, Read, AppSchema>),
    /// A read that answers whether any row matches.
    Exists(Plan<bool, Read, AppSchema>),
    /// A read that answers the purchases it matches, with their players.
    #[cfg(not(any(feature = "constraints", feature = "subtypes")))]
    Purchases(type_bridge::step::Binding<Purchase>),
}

impl Statement {
    fn plan_bytes(&self) -> Result<Vec<Vec<u8>>> {
        match self {
            Self::Written(plan) => plan.plan_bytes(),
            Self::Updated(plan) => plan.plan_bytes(),
            Self::Count(plan) => plan.plan_bytes(),
            Self::Exists(plan) => plan.plan_bytes(),
            #[cfg(not(any(feature = "constraints", feature = "subtypes")))]
            Self::Purchases(plan) => plan.plan_bytes(),
        }
    }
}

#[cfg_attr(any(feature = "constraints", feature = "subtypes"), allow(dead_code))]
/// A staged statement's answer, read after the commit.
enum Pending {
    Count(Staged<u64>),
    Exists(Staged<bool>),
    Doctors(Staged<Vec<Doctor>>),
    #[cfg(not(any(feature = "constraints", feature = "subtypes")))]
    Purchases(Staged<Vec<Purchase>>),
}

#[cfg(not(any(feature = "constraints", feature = "subtypes")))]
mod purchase {
    use super::*;

    const BATCH_ORDERS: usize = 50;

    /// One item in stock, one funded account and one on-call doctor.
    pub fn seed() -> Statement {
        Statement::Written(
            plan((
                Item::insert().item_id("I1").stock(1).price(40),
                Account::insert().account_id("A1").balance(100),
                Doctor::insert().name("D1").on_call(true),
            ))
            .count(),
        )
    }

    // --8<-- [start:purchase]
    /// The purchase as one statement: take one item at its price, record the order.
    pub fn purchase() -> Plan<u64, Write, AppSchema> {
        let item = Item::where_(Item::ITEM_ID.eq("I1")).where_(Item::STOCK.gt(0));
        let buyer =
            Account::where_(Account::ACCOUNT_ID.eq("A1")).where_(Account::BALANCE.ge(item.price()));
        // The buyer is matched first, so its match holds both checks; an
        // empty match writes nothing and counts 0.
        plan((
            buyer.clone(),
            item.set(Item::STOCK, item.stock() - 1),
            buyer.set(Account::BALANCE, buyer.balance() - item.price()),
            Purchase::insert().order_id("O1").buyer(&buyer).item(&item),
        ))
        .count()
    }
    // --8<-- [end:purchase]

    /// Rewrite every doctor's on-call value with itself, taking its lock.
    pub fn touch() -> Statement {
        let doctor = Doctor::all();
        Statement::Written(doctor.set(Doctor::ON_CALL, doctor.on_call()).count())
    }

    /// Fifty orders of the item by the account, in one statement.
    pub fn batch() -> Statement {
        let item = Item::where_(Item::ITEM_ID.eq("I1"));
        let buyer = Account::where_(Account::ACCOUNT_ID.eq("A1"));
        Statement::Written(
            Purchase::insert_many((1..=BATCH_ORDERS).map(|number| {
                Purchase::insert()
                    .order_id(format!("B{number:02}"))
                    .buyer(&buyer)
                    .item(&item)
            }))
            .count(),
        )
    }

    pub fn sold_out() -> Statement {
        Statement::Count(
            Item::where_(Item::ITEM_ID.eq("I1"))
                .where_(Item::STOCK.eq(0))
                .count(),
        )
    }

    pub fn charged() -> Statement {
        Statement::Count(
            Account::where_(Account::ACCOUNT_ID.eq("A1"))
                .where_(Account::BALANCE.eq(60))
                .count(),
        )
    }

    pub fn orders() -> Statement {
        Statement::Count(Purchase::all().count())
    }

    pub fn on_call() -> Statement {
        Statement::Exists(Doctor::where_(Doctor::ON_CALL.eq(true)).exists())
    }

    /// Put a second doctor, off call: created, since none matches.
    pub fn put_doctor() -> Statement {
        Statement::Written(Doctor::put().name("D2").on_call(false).count())
    }

    /// Put the second doctor on call; the write answers the doctor it updated.
    pub fn returns() -> Statement {
        Statement::Updated(Doctor::where_(Doctor::NAME.eq("D2")).set(Doctor::ON_CALL, true))
    }

    /// A purchase whose players are the item and account this write inserts.
    pub fn refer() -> Statement {
        // Each binding is matched where the plan first mentions it: after
        // the inserts, so it finds the new item and account.
        Statement::Written(
            plan((
                Item::insert().item_id("I2").stock(3).price(10),
                Account::insert().account_id("A2").balance(50),
                Purchase::insert()
                    .order_id("R1")
                    .buyer(&Account::where_(Account::ACCOUNT_ID.eq("A2")))
                    .item(&Item::where_(Item::ITEM_ID.eq("I2"))),
            ))
            .count(),
        )
    }

    /// Delete the first purchase.
    pub fn remove() -> Statement {
        Statement::Written(
            Purchase::where_(Purchase::ORDER_ID.eq("O1"))
                .delete()
                .count(),
        )
    }

    // --8<-- [start:read_back]
    /// Read the inserted purchase; the model carries both players.
    pub fn read_back() -> Statement {
        Statement::Purchases(Purchase::where_(Purchase::ORDER_ID.eq("R1")))
    }
    // --8<-- [end:read_back]

    pub fn doctors_on_call() -> Statement {
        Statement::Count(Doctor::where_(Doctor::ON_CALL.eq(true)).count())
    }

    pub fn referred() -> Statement {
        let buyer = Account::where_(Account::ACCOUNT_ID.eq("A2"));
        Statement::Count(
            Purchase::where_(Purchase::ORDER_ID.eq("R1"))
                .where_(Purchase::BUYER.eq(&buyer))
                .count(),
        )
    }

    pub fn removed() -> Statement {
        Statement::Exists(Purchase::where_(Purchase::ORDER_ID.eq("O1")).exists())
    }

    /// A third doctor, on call: staged, then rolled back.
    pub fn ghost() -> Statement {
        Statement::Written(Doctor::insert().name("D3").on_call(true).count())
    }

    /// A fourth doctor, off call: staged after the rollback and committed.
    pub fn kept() -> Statement {
        Statement::Written(Doctor::insert().name("D4").on_call(false).count())
    }
}

#[cfg(feature = "subtypes")]
mod subtypes {
    use super::*;

    /// Purchases, rushes included, and their buyers (`buyer_id` alone if given).
    pub fn bought(buyer_id: Option<&str>) -> Statement {
        let buyer = match buyer_id {
            Some(id) => Account::where_(Account::ACCOUNT_ID.eq(id)),
            None => Account::all(),
        };
        Statement::Count(Purchase::where_(Purchase::BUYER.eq(&buyer)).count())
    }

    /// Exact purchases and their buyers: no rush.
    pub fn bought_exactly() -> Statement {
        Statement::Count(
            Purchase::exact()
                .where_(Purchase::BUYER.eq(&Account::all()))
                .count(),
        )
    }
}

/// The doctor named D1, keyed by its name in the constraints suite.
#[cfg(feature = "constraints")]
fn named_doctor(on_call: bool) -> Statement {
    Statement::Written(Doctor::insert("D1").on_call(on_call).count())
}

type Steps = &'static [(&'static str, &'static [&'static str])];

#[cfg(not(any(feature = "constraints", feature = "subtypes")))]
const PURCHASE_STEPS: Steps = &[
    ("seed", &["seed"]),
    ("program", &["purchase", "touch", "batch"]),
    ("read", &["sold_out", "charged", "orders", "on_call"]),
    ("journeys", &["put_doctor", "returns", "refer", "remove"]),
    ("read_back", &["read_back"]),
    ("after", &["doctors_on_call", "referred", "removed"]),
    ("rollback", &["kept"]),
];
#[cfg(feature = "constraints")]
const CONSTRAINTS_STEPS: Steps = &[
    ("seed", &["seed_doctor"]),
    ("reject", &["duplicate_doctor"]),
];
// The provider seeds O1 bought by A1 and R1, a rush (a purchase subtype),
// bought by A2.
#[cfg(feature = "subtypes")]
const SUBTYPES_STEPS: Steps = &[("read", &["bought", "bought_by_a2", "bought_exactly"])];

/// The suite's steps and statements.
fn suite() -> (Steps, Vec<(&'static str, Statement)>) {
    #[cfg(feature = "constraints")]
    {
        (
            CONSTRAINTS_STEPS,
            vec![
                ("seed_doctor", named_doctor(true)),
                ("duplicate_doctor", named_doctor(false)),
            ],
        )
    }
    #[cfg(feature = "subtypes")]
    {
        use subtypes::*;
        (
            SUBTYPES_STEPS,
            vec![
                ("bought", bought(None)),
                ("bought_by_a2", bought(Some("A2"))),
                ("bought_exactly", bought_exactly()),
            ],
        )
    }
    #[cfg(not(any(feature = "constraints", feature = "subtypes")))]
    {
        use purchase::*;
        (
            PURCHASE_STEPS,
            vec![
                ("seed", seed()),
                ("purchase", Statement::Written(purchase())),
                ("touch", touch()),
                ("batch", batch()),
                ("sold_out", sold_out()),
                ("charged", charged()),
                ("orders", orders()),
                ("on_call", on_call()),
                ("put_doctor", put_doctor()),
                ("returns", returns()),
                ("refer", refer()),
                ("remove", remove()),
                ("read_back", read_back()),
                ("doctors_on_call", doctors_on_call()),
                ("referred", referred()),
                ("removed", removed()),
                ("ghost", ghost()),
                ("kept", kept()),
            ],
        )
    }
}

/// Statements a step stages and rolls back before staging its own.
fn rolled_back(step: &str) -> &'static [&'static str] {
    match step {
        "rollback" => &["ghost"],
        _ => &[],
    }
}

fn is_read(step: &str) -> bool {
    matches!(step, "read" | "after" | "read_back")
}

fn named<'a>(statements: &'a [(&str, Statement)], name: &str) -> &'a Statement {
    statements
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, statement)| statement)
        .expect("every step names a statement")
}

fn stage_write(tx: &mut Transaction<AppSchema, Write>, statement: &Statement) -> Result<Pending> {
    Ok(match statement {
        Statement::Written(plan) => Pending::Count(tx.stage(plan.clone())?),
        Statement::Updated(plan) => Pending::Doctors(tx.stage(plan.clone())?),
        _ => panic!("a write step stages writes"),
    })
}

fn stage_read(tx: &mut Transaction<AppSchema, Read>, statement: &Statement) -> Result<Pending> {
    Ok(match statement {
        Statement::Count(plan) => Pending::Count(tx.stage(plan.clone())?),
        Statement::Exists(plan) => Pending::Exists(tx.stage(plan.clone())?),
        #[cfg(not(any(feature = "constraints", feature = "subtypes")))]
        Statement::Purchases(plan) => Pending::Purchases(tx.stage(plan.clone())?),
        _ => panic!("a read step stages reads"),
    })
}

/// One answer as [kind, value]: rows report their count, exists 0 or 1.
// Only the purchase suite reads a snapshot back.
#[cfg_attr(
    any(feature = "constraints", feature = "subtypes"),
    allow(unused_variables)
)]
fn answer(pending: &Pending, snapshot: &mut Json) -> Result<Json> {
    Ok(match pending {
        Pending::Count(count) => json!(["count", count.result()?]),
        Pending::Exists(exists) => json!(["exists", u8::from(exists.result()?)]),
        Pending::Doctors(doctors) => json!(["rows", doctors.result()?.len()]),
        #[cfg(not(any(feature = "constraints", feature = "subtypes")))]
        Pending::Purchases(orders) => {
            let orders = orders.result()?;
            let [order] = &orders[..] else {
                panic!("one purchase R1");
            };
            let label: Json =
                serde_json::from_str(<Purchase as Model>::TYPE_ID_JSON).expect("a type id is JSON");
            *snapshot = json!({
                "type": label["label"],
                "order_id": order.order_id().map(|id| id.value()),
                "buyer": order.buyer().and_then(|buyer| buyer.account_id()).map(|id| id.value()),
                "item": order.item().and_then(|item| item.item_id()).map(|id| id.value()),
            });
            assert_eq!(
                *snapshot,
                json!({"type": "purchase", "order_id": "R1", "buyer": "A2", "item": "I2"})
            );
            json!(["rows", orders.len()])
        }
    })
}

/// A rejected commit answers every statement with its typed failure.
fn rejected(error: type_bridge::Error, names: &[&str]) -> Result<Json> {
    let Some(failure) = error.failure() else {
        return Err(error);
    };
    let host = failure.host_json();
    let failed = json!(["failure", {
        "phase": host["phase"],
        "reason": host["reason"],
        "code": host["code"],
        "retry_safe": error.retry_safe(),
    }]);
    Ok(Json::Object(
        names
            .iter()
            .map(|name| ((*name).to_owned(), failed.clone()))
            .collect(),
    ))
}

/// Stage `names` in one transaction, commit, and read their answers.
/// `discarded` statements are staged first and rolled back; the
/// transaction stays usable for `names`.
async fn run(
    db: &Connection<AppSchema>,
    step: &str,
    names: &[&str],
    statements: &[(&str, Statement)],
    snapshot: &mut Json,
) -> Result<Json> {
    let mut pending = Vec::new();
    let committed = if is_read(step) {
        let mut tx = db.read_transaction().await?;
        for name in names {
            pending.push(stage_read(&mut tx, named(statements, name))?);
        }
        tx.commit().await
    } else {
        let mut tx = db.write_transaction().await?;
        let discarded = rolled_back(step);
        for name in discarded {
            stage_write(&mut tx, named(statements, name))?;
        }
        if !discarded.is_empty() {
            tx.rollback()?;
        }
        for name in names {
            pending.push(stage_write(&mut tx, named(statements, name))?);
        }
        tx.commit().await
    };
    if let Err(error) = committed {
        return rejected(error, names);
    }
    let mut answers = Map::new();
    for (name, item) in names.iter().zip(&pending) {
        answers.insert((*name).to_owned(), answer(item, snapshot)?);
    }
    Ok(Json::Object(answers))
}

async fn steps(
    db: &Connection<AppSchema>,
    suite_steps: Steps,
    statements: &[(&str, Statement)],
    snapshot: &mut Json,
) -> Result<Json> {
    let mut results = Map::new();
    for &(step, names) in suite_steps {
        let answers = run(db, step, names, statements, snapshot).await?;
        results.insert(step.to_owned(), answers);
    }
    Ok(Json::Object(results))
}

/// The statement's plans in execution order, from the plan bytes accessor,
/// as hex: a relation read runs two, the models and then their players.
fn plan_hex(statement: &Statement) -> Result<Json> {
    Ok(statement
        .plan_bytes()?
        .iter()
        .map(|plan| plan.iter().map(|byte| format!("{byte:02x}")).collect())
        .collect::<Vec<String>>()
        .into())
}

#[tokio::main]
async fn main() -> Result<()> {
    let (suite_steps, statements) = suite();
    let mut encoded = Map::new();
    for (name, statement) in &statements {
        encoded.insert((*name).to_owned(), plan_hex(statement)?);
    }
    let mut results = Map::new();
    let mut snapshots = Map::new();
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
        let db = Connection::Direct(Database::connect(options).await?.with_schema(SCHEMA)?);
        let mut snapshot = Json::Null;
        results.insert(
            "direct".to_owned(),
            steps(&db, suite_steps, &statements, &mut snapshot).await?,
        );
        snapshots.insert("direct".to_owned(), snapshot);
    }
    if let Some(endpoint) = std::env::var("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT")
        .ok()
        .filter(|url| !url.is_empty())
    {
        let proxy =
            ProxyDatabase::connect(ProxyConnectionPolicy::new(ProxyEndpoint::new(endpoint)))
                .await?
                .with_schema(SCHEMA)?;
        let db = Connection::Proxy(proxy);
        let mut snapshot = Json::Null;
        results.insert(
            "proxy".to_owned(),
            steps(&db, suite_steps, &statements, &mut snapshot).await?,
        );
        snapshots.insert("proxy".to_owned(), snapshot);
    }
    let mut report = Map::new();
    report.insert("binding".to_owned(), json!("rust"));
    report.insert("plans".to_owned(), Json::Object(encoded));
    report.insert("results".to_owned(), Json::Object(results));
    #[cfg(not(any(feature = "constraints", feature = "subtypes")))]
    {
        report.insert("read_back".to_owned(), Json::Object(snapshots));
        report.insert(
            "explanation".to_owned(),
            json!(purchase::purchase().explain()?),
        );
    }
    #[cfg(any(feature = "constraints", feature = "subtypes"))]
    drop(snapshots);
    println!("{}", Json::Object(report));
    Ok(())
}
