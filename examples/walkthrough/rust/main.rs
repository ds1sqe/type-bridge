//! Typed shop walkthrough. The runner owns schema setup and database cleanup.
use std::sync::{Arc, Mutex};

use models::*;
use serde_json::{Value as Json, json};
use tracing_subscriber::{Layer, layer::SubscriberExt};
use type_bridge::raw::TransactionKind;
use type_bridge::step::{AllowedIn, IntoPlan, Read, Write};
use type_bridge::{ConnectionOptions, Database};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Collect the documented provider TRACE events.
#[derive(Clone, Default)]
struct Statements(Arc<Mutex<Vec<String>>>);
#[derive(Default)]
struct Fields {
    statement: Option<String>,
}
impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "statement" {
            self.statement = Some(value.to_owned());
        }
    }
}
impl<S: tracing::Subscriber> Layer<S> for Statements {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() != "type_bridge.io" {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        if let Some(statement) = fields.statement {
            self.0.lock().unwrap().push(statement);
        }
    }
}
impl Statements {
    fn finish(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
    /// The statements sent since the last check are the explained ones.
    fn check(&self, explained: &[String]) {
        let expected = explained.join("\n\n");
        let expected = expected.split("\n\n").collect::<Vec<_>>();
        assert_eq!(
            self.finish(),
            expected,
            "provider statements differ from explain"
        );
    }
}

fn emit(name: &str, step: &str, value: impl serde::Serialize) {
    println!("{}", json!({"case": name, "step": step, "value": value}));
}

trait Record {
    fn record(&self) -> Json;
}
impl Record for Account {
    fn record(&self) -> Json {
        json!({"type":"account", "iid":self.iid().to_string(), "deleted":self.deleted(), "account_id":self.account_id().value(), "balance":self.balance().map(|x| x.value())})
    }
}
impl Record for Item {
    fn record(&self) -> Json {
        json!({"type":"item", "iid":self.iid().to_string(), "deleted":self.deleted(), "sku":self.sku().value(), "price":self.price().map(|x| x.value()), "stock":self.stock().map(|x| x.value())})
    }
}
impl Record for OrderLine {
    fn record(&self) -> Json {
        json!({"type":"order-line", "iid":self.iid().to_string(), "deleted":self.deleted(), "order_id":self.order_id().map(|x| x.value()), "quantity":self.quantity().map(|x| x.value()), "buyer":self.buyer().map(|p| json!({"type":"account","iid":p.iid().to_string()})), "item":self.item().map(|p| json!({"type":"item","iid":p.iid().to_string()}))})
    }
}
impl Record for DocumentFamily {
    fn record(&self) -> Json {
        json!({"type":self.exact_type(), "iid":self.iid().to_string(), "deleted":self.deleted(), "doc_id":self.doc_id().value(), "status":self.status().value()})
    }
}
fn records<T: Record>(values: &[T]) -> Vec<Json> {
    values.iter().map(Record::record).collect()
}

/// A statement of any answer type, for printing its plans and explain text.
trait Statement {
    fn plans(&self) -> type_bridge::Result<Vec<Vec<u8>>>;
    fn text(&self) -> type_bridge::Result<String>;
}
impl<P: IntoPlan> Statement for P {
    fn plans(&self) -> type_bridge::Result<Vec<Vec<u8>>> {
        self.plan_bytes()
    }
    fn text(&self) -> type_bridge::Result<String> {
        Ok(self.explain()?.text())
    }
}

/// Print a case's call, plans and explanations; return the explanations.
fn describe(name: &str, call: &str, statements: &[&dyn Statement]) -> Result<Vec<String>> {
    emit(name, "call", call);
    let mut plans = Vec::new();
    for statement in statements {
        for bytes in statement.plans()? {
            let mut shape: Json = serde_json::from_slice(&bytes)?;
            shape.as_object_mut().unwrap().remove("given_rows");
            plans.push(shape);
        }
    }
    emit(name, "plan", plans);
    let explained = statements
        .iter()
        .map(|statement| statement.text())
        .collect::<type_bridge::Result<Vec<_>>>()?;
    emit(name, "explain", &explained);
    Ok(explained)
}

/// Fire one statement in its own write transaction.
async fn write<P>(
    db: &Database<AppSchema>,
    capture: &Statements,
    name: &str,
    call: &str,
    statement: P,
) -> Result<P::Out>
where
    P: IntoPlan<Schema = AppSchema>,
    P::Kind: AllowedIn<Write>,
{
    let explained = describe(name, call, &[&statement])?;
    let mut tx = db.write_transaction().await?;
    let pending = tx.stage(statement)?;
    tx.commit().await?;
    capture.check(&explained);
    Ok(pending.result()?)
}

/// Fire one statement in its own read transaction.
async fn read<P>(
    db: &Database<AppSchema>,
    capture: &Statements,
    name: &str,
    call: &str,
    statement: P,
) -> Result<P::Out>
where
    P: IntoPlan<Schema = AppSchema>,
    P::Kind: AllowedIn<Read>,
{
    let explained = describe(name, call, &[&statement])?;
    let mut tx = db.read_transaction().await?;
    let pending = tx.stage(statement)?;
    tx.commit().await?;
    capture.check(&explained);
    Ok(pending.result()?)
}

async fn walkthrough(db: &Database<AppSchema>, capture: &Statements) -> Result<()> {
    let mut tx = db.write_transaction().await?;
    tx.stage(Account::insert("A1").balance(10))?;
    tx.stage(Item::insert("I1").price(3).stock(5))?;
    tx.stage(Report::insert().doc_id("R1").status("archived"))?;
    tx.stage(Memo::insert().doc_id("M1").status("archived"))?;
    tx.commit().await?;
    capture.finish();

    let item = Item::get("I1").where_(Item::STOCK.gt(0));
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
    let bought = write(
        db,
        capture,
        "purchase",
        r#"let item = Item::get("I1").where_(Item::STOCK.gt(0));
let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
let bought: Vec<OrderLine> = db.write(plan((
    buyer.clone(),
    item.set(Item::STOCK, item.stock() - 1),
    buyer.set(Account::BALANCE, buyer.balance() - item.price()),
    OrderLine::insert().order_id("O1").quantity(1).buyer(&buyer).item(&item),
))).await?;"#,
        plan((
            buyer.clone(),
            item.set(Item::STOCK, item.stock() - 1),
            buyer.set(Account::BALANCE, buyer.balance() - item.price()),
            OrderLine::insert()
                .order_id("O1")
                .quantity(1)
                .buyer(&buyer)
                .item(&item),
        )),
    )
    .await?;
    emit("purchase", "models", records(&bought));
    assert_eq!(bought.len(), 1);
    assert_eq!(bought[0].order_id().unwrap().value(), "O1");

    let removed = write(
        db,
        capture,
        "delete_subtypes",
        r#"let removed: Vec<DocumentFamily> =
    db.write(Document::where_(Document::STATUS.eq("archived")).delete()).await?;"#,
        Document::where_(Document::STATUS.eq("archived")).delete(),
    )
    .await?;
    emit("delete_subtypes", "models", records(&removed));
    assert_eq!(removed.len(), 2);
    assert!(removed.iter().all(DocumentFamily::deleted));
    assert_ne!(removed[0].exact_type(), removed[1].exact_type());

    let items = write(
        db,
        capture,
        "bulk_insert",
        r#"let rows = (0..10_000).map(|n| Item::insert(format!("B{n}")).price(3).stock(10));
let items: Vec<Item> = db.write(Item::insert_many(rows)).await?;"#,
        Item::insert_many((0..10_000).map(|n| Item::insert(format!("B{n}")).price(3).stock(10))),
    )
    .await?;
    emit("bulk_insert", "models", records(&items));
    assert_eq!(items.len(), 10_000);
    assert!(
        items
            .iter()
            .enumerate()
            .all(|(n, item)| item.sku().value() == &format!("B{n}"))
    );

    let made = write(
        db,
        capture,
        "insert",
        r#"let made: Vec<Item> = db.write(Item::insert("M1").price(3).stock(5)).await?;"#,
        Item::insert("M1").price(3).stock(5),
    )
    .await?;
    emit("insert", "models", records(&made));
    let iid = &made[0].iid().clone();

    let put = Item::put("M1");
    let update = Item::get("M1").set(Item::PRICE, 3).set(Item::STOCK, 6);
    let explained = describe(
        "put",
        r#"let mut tx = db.write_transaction().await?;
tx.stage(Item::put("M1"))?;
let updated = tx.stage(Item::get("M1").set(Item::PRICE, 3).set(Item::STOCK, 6))?;
tx.commit().await?;
let items: Vec<Item> = updated.result()?;"#,
        &[&put, &update],
    )?;
    let mut tx = db.write_transaction().await?;
    tx.stage(put)?;
    let updated = tx.stage(update)?;
    tx.commit().await?;
    capture.check(&explained);
    emit("put", "models", records(&updated.result()?));

    let found = read(
        db,
        capture,
        "typed_iid",
        "let items: Vec<Item> = db.read(Item::all().where_iid(iid)).await?;",
        Item::all().where_iid(iid),
    )
    .await?;
    emit("typed_iid", "models", records(&found));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].iid(), iid);

    let fetched = read(
        db,
        capture,
        "filtered_fetch",
        r#"let items: Vec<Item> = db.read(Item::where_(Item::SKU.eq("M1"))).await?;"#,
        Item::where_(Item::SKU.eq("M1")),
    )
    .await?;
    emit("filtered_fetch", "models", records(&fetched));

    let updated = write(
        db,
        capture,
        "update",
        "let item = Item::all().where_iid(iid);
let updated: Vec<Item> = db.write(item.set(Item::PRICE, 3).set(Item::STOCK, 8)).await?;",
        Item::all()
            .where_iid(iid)
            .set(Item::PRICE, 3)
            .set(Item::STOCK, 8),
    )
    .await?;
    emit("update", "models", records(&updated));
    assert_eq!(*updated[0].stock().unwrap().value(), 8);

    let lines = write(
        db,
        capture,
        "insert_many",
        r#"let lines: Vec<OrderLine> = db
    .write(OrderLine::insert_many(["L1", "L2"].map(|key| {
        OrderLine::insert().order_id(key).quantity(1).buyer(&Account::get("A1")).item(&Item::get("I1"))
    })))
    .await?;"#,
        OrderLine::insert_many(["L1", "L2"].map(|key| {
            OrderLine::insert()
                .order_id(key)
                .quantity(1)
                .buyer(&Account::get("A1"))
                .item(&Item::get("I1"))
        })),
    )
    .await?;
    emit("insert_many", "models", records(&lines));

    let deleted = write(
        db,
        capture,
        "delete_returning",
        "let deleted: Vec<Item> = db.write(Item::all().where_iid(iid).delete()).await?;",
        Item::all().where_iid(iid).delete(),
    )
    .await?;
    emit("delete_returning", "models", records(&deleted));
    assert!(deleted[0].deleted());

    let new_account = Account::insert("A2").balance(20);
    let new_item = Item::insert("I2").price(4).stock(3);
    let new_order = OrderLine::insert()
        .order_id("O2")
        .quantity(1)
        .buyer(&Account::get("A2"))
        .item(&Item::get("I2"));
    let explained = describe(
        "staged_transaction",
        r#"let mut tx = db.write_transaction().await?;
let account = tx.stage(Account::insert("A2").balance(20))?;
let item = tx.stage(Item::insert("I2").price(4).stock(3))?;
let order = tx.stage(OrderLine::insert().order_id("O2").quantity(1)
    .buyer(&Account::get("A2")).item(&Item::get("I2")))?;
tx.commit().await?;
let (accounts, items, orders) = (account.result()?, item.result()?, order.result()?);"#,
        &[&new_account, &new_item, &new_order],
    )?;
    let mut tx = db.write_transaction().await?;
    let account = tx.stage(new_account)?;
    let item = tx.stage(new_item)?;
    let order = tx.stage(new_order)?;
    tx.commit().await?;
    capture.check(&explained);
    let orders = order.result()?;
    assert_eq!(orders[0].buyer().unwrap().account_id().value(), "A2");
    assert_eq!(orders[0].item().unwrap().sku().value(), "I2");
    emit(
        "staged_transaction",
        "models",
        [
            records(&account.result()?),
            records(&item.result()?),
            records(&orders),
        ]
        .concat(),
    );

    let query = "match $x isa order-line; reduce $n = count;";
    emit(
        "raw_unchecked",
        "call",
        r#"let mut tx = db.raw_transaction(TransactionKind::Read).await?;
let answer = tx.execute_query("match $x isa order-line; reduce $n = count;").await?;"#,
    );
    emit("raw_unchecked", "unchecked", "no plan, no hydration");
    let mut tx = db.raw_transaction(TransactionKind::Read).await?;
    let answer = tx.execute_query(query).await?;
    tx.close().await?;
    emit("raw_unchecked", "raw", answer);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let capture = Statements::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(capture.clone()))?;
    let mut options = ConnectionOptions::new(
        std::env::var("TYPEDB_ADDRESS")?,
        std::env::var("TYPE_BRIDGE_WALKTHROUGH_DATABASE")?,
    )
    .http_port(std::env::var("TYPEDB_HTTP_PORT")?.parse()?);
    if std::env::var_os("TYPEDB_USERNAME").is_some()
        || std::env::var_os("TYPEDB_PASSWORD").is_some()
    {
        options = options.credentials(
            std::env::var("TYPEDB_USERNAME").unwrap_or_default(),
            std::env::var("TYPEDB_PASSWORD").unwrap_or_default(),
        );
    }
    let db = Database::connect(options).await?.with_schema(SCHEMA)?;
    let result = walkthrough(&db, &capture).await;
    db.close()?;
    result
}
