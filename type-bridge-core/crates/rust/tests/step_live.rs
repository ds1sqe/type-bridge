//! Plans as typed step values against a live TypeDB (TYPEDB_ADDRESS /
//! TYPEDB_HTTP_PORT), directly and through an in-process
//! `type-bridge-server` proxy; run it explicitly with `-- --ignored`.

#[path = "../../server/tests/support/staged_live.rs"]
mod staged_live;

#[path = "support/purchase_models.rs"]
mod purchase_models;

#[path = "support/step_models.rs"]
mod step_models;

#[path = "support/router_exchange.rs"]
mod router_exchange;

use purchase_models::Shop;
use router_exchange::RouterExchange;
use staged_live::{LivePolicy, connect_options, drop_database, proxy_with, seeded, state};
use step_models::*;
use type_bridge::step::{
    IntoPlan, RowStage, Rows, Write, collect, count, cross, max, mean, optional, plan, select, sum,
};

/// The design's purchase: take the item, charge the buyer, record it.
fn purchase(order: &str) -> Rows<Purchase, Write, Shop> {
    let item = Item::get("I1").where_(Item::STOCK.gt(0));
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
    plan((
        item.set(Item::STOCK, item.stock() - 1),
        buyer.set(Account::BALANCE, buyer.balance() - item.price()),
        Purchase::insert().order_id(order).buyer(&buyer).item(&item),
    ))
}

async fn database(name: String) -> type_bridge::Database<Shop> {
    let options = type_bridge::ConnectionOptions::new(
        std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into()),
        name,
    )
    .http_port(connect_options().http_port);
    type_bridge::Database::connect(options)
        .await
        .expect("sdk connect")
        .with_schema(purchase_models::package())
        .expect("schema bound")
}

async fn proxy_database(name: &str) -> type_bridge::ProxyDatabase<Shop> {
    let (declared, _) = purchase_models::authority();
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = proxy_with(name, policy, false, declared, purchase_models::SCOPE).await;
    type_bridge::ProxyDatabase::connect(type_bridge::ProxyConnectionPolicy::with_exchange(
        RouterExchange(proxy.router),
    ))
    .await
    .expect("proxy connect")
    .with_schema(purchase_models::package())
    .expect("proxy schema bound")
}

/// The typed purchase explains without a connection, buys once directly
/// and then finds nothing to buy, and over the proxy stages a purchase and
/// a counted purchase in one transaction: the 12.2 native test's answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_typed_purchase_commits_directly_and_over_the_proxy() {
    if !staged_live::given_rows_supported("sdk_typed_purchase_commits_directly_and_over_the_proxy")
        .await
    {
        return;
    }
    let explained = purchase("O1").count().explain().expect("explained");
    assert_eq!(explained.steps.len(), 1, "one statement");

    let (direct_name, direct) = seeded("sdk-typed-direct").await;
    let (proxy_name, proxied) = seeded("sdk-typed-proxy").await;
    let db = database(direct_name).await;
    let bought: u64 = db.write(purchase("O1").count()).await.expect("bought");
    assert_eq!(bought, 1);
    let again: Vec<Purchase> = db.write(purchase("O2")).await.expect("nothing left");
    assert!(again.is_empty());

    let remote = proxy_database(&proxy_name).await;
    let mut tx = remote.write_transaction().await.expect("proxy transaction");
    let bought = tx.stage(purchase("O2")).expect("staged");
    let unsold = tx.stage(purchase("O3").count()).expect("staged");
    tx.commit().await.expect("proxy commit");
    let bought: Vec<Purchase> = bought.result().expect("models");
    assert_eq!(bought.len(), 1);
    assert_eq!(bought[0].order_id.as_deref(), Some("O2"));
    assert_eq!(unsold.result().expect("count"), 0);

    assert_eq!(state(&direct).await, (1, 1, 1, 1));
    assert_eq!(state(&direct).await, state(&proxied).await);
    drop_database(direct).await;
    drop_database(proxied).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn joined_writes_return_and_store_their_models_on_both_routes() -> type_bridge::Result<()> {
    use type_bridge::Connection;

    for route in ["direct", "proxy"] {
        let (name, raw) = seeded(&format!("sdk-joined-{route}")).await;
        let db = if route == "direct" {
            Connection::Direct(database(name).await)
        } else {
            Connection::Proxy(proxy_database(&name).await)
        };
        let item = Item::get("I1");
        let order = Purchase::insert()
            .order_id("O1")
            .buyer(&Account::get("A1"))
            .item(&item);
        let pairs: Vec<(Purchase, Item)> = db
            .write(plan((
                item.set(Item::STOCK, 0),
                &order,
                select((&order, &item)),
            )))
            .await?;
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.order_id.as_deref(), Some("O1"));
        assert_eq!(
            (pairs[0].1.item_id.as_deref(), pairs[0].1.stock),
            (Some("I1"), Some(0))
        );
        let bought = Purchase::where_(Purchase::ITEM.eq(&item));
        assert_eq!(pairs, [db.read(select((&bought, &item)).one()).await?]);

        // A literal insert answers TypeDB's rows: a list of one item.
        let added: Vec<Item> = db
            .write(Item::insert().item_id("I2").stock(5).price(40))
            .await?;
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].item_id.as_deref(), Some("I2"));
        let priced: Vec<Item> = db.write(Item::put().price(40)).await?;
        assert_eq!(priced.len(), 2, "the literal put matches both items");
        // A write runs once per row of the match. Behind a match of one
        // item the item is bumped and the literal insert runs once: a list
        // of one account, and one stored.
        let inserted: Vec<Account> = db
            .write(plan((
                item.set(Item::STOCK, item.stock() + 1),
                Account::insert().account_id("A2").balance(7),
            )))
            .await?;
        assert_eq!(inserted.len(), 1);
        assert_eq!(
            (inserted[0].account_id.as_deref(), inserted[0].balance),
            (Some("A2"), Some(7))
        );
        assert_eq!(db.read(Account::get("A2").one()).await?, inserted[0]);
        let stocks = db.read(Item::all().sort(Item::ITEM_ID)).await?;
        assert_eq!(
            stocks.iter().map(|i| i.stock).collect::<Vec<_>>(),
            [Some(1), Some(5)]
        );
        // A set value read from a second scan of items that no pattern
        // connects to the first: TypeDB answers every pair of the two items
        // and sets each item once per pair, so one of the stocks stays.
        let paired: Vec<Item> = db
            .write(Item::all().set(Item::STOCK, Item::all().stock()))
            .await?;
        assert_eq!(paired.len(), 4, "{route}: every pair of two items");
        let stocks = db.read(Item::all().sort(Item::ITEM_ID)).await?;
        assert!(
            stocks
                .iter()
                .all(|item| [Some(1), Some(5)].contains(&item.stock)),
            "{route}: {stocks:?}"
        );

        // TypeDB checks the required account key at commit. The purchase
        // fixture also lets us construct an insert that omits it.
        let mut tx = db.write_transaction().await?;
        tx.stage(Item::all().set(Item::STOCK, 99).count())?;
        tx.stage(Account::insert().balance(200).count())?;
        let refused = tx
            .commit()
            .await
            .expect_err("account without a required key");
        assert_eq!(
            refused.code(),
            "commit_definitely_aborted",
            "{route}: {refused:?}"
        );
        assert_eq!(db.read(Item::all().sort(Item::ITEM_ID)).await?, stocks);
        assert_eq!(db.read(Account::get("A2").one()).await?, inserted[0]);
        assert_eq!(db.read(Account::all().count()).await?, 2);
        drop_database(raw).await;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn clears_optional_fields_on_both_routes() -> type_bridge::Result<()> {
    use type_bridge::Connection;

    for route in ["direct", "proxy"] {
        let (name, raw) = seeded(&format!("sdk-clear-{route}")).await;
        let db = if route == "direct" {
            Connection::Direct(database(name).await)
        } else {
            Connection::Proxy(proxy_database(&name).await)
        };
        db.write(Item::insert().item_id("I2").price(20).stock(5))
            .await?;
        let items = Item::all();
        let before = db.read(items.clone().sort(Item::ITEM_ID)).await?;
        assert_eq!(before.len(), 2);
        assert!(
            before
                .iter()
                .all(|item| item.price.is_some() && item.stock.is_some())
        );

        // The answer proof must roll back the clear on both items.
        let error = db
            .write(items.set(Item::PRICE, None).one())
            .await
            .unwrap_err();
        assert_eq!(error.code(), "query_model_exactly_one");
        assert_eq!(db.read(items.clone().sort(Item::ITEM_ID)).await?, before);

        let first = Item::get("I1");
        let changed = db
            .write(first.set(Item::PRICE, None).set(Item::STOCK, 3))
            .await?;
        let stored = db.read(first.one()).await?;
        assert_eq!((stored.stock, stored.price), (Some(3), None));
        assert_eq!(changed, [stored]);

        let cleared = items.set(Item::STOCK, None).set(Item::PRICE, None);
        assert_eq!(db.write(cleared.count()).await?, 2);
        let stored = db.read(items.sort(Item::ITEM_ID)).await?;
        assert_eq!(stored.len(), 2);
        assert!(
            stored
                .iter()
                .all(|item| item.stock.is_none() && item.price.is_none())
        );
        drop_database(raw).await;
    }
    Ok(())
}

/// A purchase moves to another buyer: one plan unlinks the old buyer and
/// links the new one, and the stored purchase has only the new buyer.
#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn a_purchase_moves_to_another_buyer_on_both_routes() -> type_bridge::Result<()> {
    use type_bridge::Connection;

    for route in ["direct", "proxy"] {
        let (name, raw) = seeded(&format!("sdk-relink-{route}")).await;
        let db = if route == "direct" {
            Connection::Direct(database(name).await)
        } else {
            Connection::Proxy(proxy_database(&name).await)
        };
        db.write(purchase("O1")).await?;
        db.write(Account::insert().account_id("A2").balance(10))
            .await?;
        let (old, new) = (Account::get("A1"), Account::get("A2"));
        let order = Purchase::where_(Purchase::ORDER_ID.eq("O1"));
        let moved = db
            .write(plan((
                new.clone(),
                order.unlink(Purchase::BUYER, &old),
                order.link(Purchase::BUYER, &new),
            )))
            .await?;
        assert_eq!(moved.len(), 1, "{route}");
        let bought_by = |buyer| Purchase::where_(Purchase::BUYER.eq(&buyer)).count();
        assert_eq!(db.read(bought_by(new)).await?, 1, "{route}");
        assert_eq!(db.read(bought_by(old)).await?, 0, "{route}");
        drop_database(raw).await;
    }
    Ok(())
}

/// A checkout line of two at price 40 charges the buyer twice the price:
/// the stored balance is 100 - 40 * 2 = 20.
#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn a_line_of_two_charges_the_price_times_the_quantity() -> type_bridge::Result<()> {
    let (name, raw) = seeded("sdk-line-total").await;
    let db = database(name).await;
    let quantity = 2;
    let item = Item::get("I1");
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price() * quantity));
    let charged = db
        .write(plan((
            buyer.clone(),
            buyer.set(Account::BALANCE, buyer.balance() - item.price() * quantity),
        )))
        .await?;
    let stored = db.read(Account::get("A1").one()).await?;
    assert_eq!(stored.balance, Some(20));
    assert_eq!(charged, [stored]);
    drop_database(raw).await;
    Ok(())
}

/// Reads, reductions, selections and writes answer the types the plans
/// promise, including empty columns and a reduction over no rows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_typed_reads_and_writes_answer_their_types() {
    if !staged_live::given_rows_supported("sdk_typed_reads_and_writes_answer_their_types").await {
        return;
    }
    let (name, raw) = seeded("sdk-typed-reads").await;
    let db = database(name).await;

    // A key lookup answers TypeDB's rows; only one() and first() narrow.
    let found: Vec<Item> = db.read(Item::get("I1")).await.expect("get");
    assert_eq!(found.len(), 1);
    let none: Vec<Item> = db.read(Item::get("none")).await.expect("get");
    assert!(none.is_empty());
    let item: Item = db.read(Item::get("I1").one()).await.expect("get");
    assert_eq!((item.stock, item.price), (Some(1), Some(40)));
    let missing: Option<Item> = db.read(Item::get("none").first()).await.expect("get");
    assert!(missing.is_none());
    let priced: Vec<Item> = db
        .read(Item::where_(Item::PRICE.ge(10)).limit(10))
        .await
        .expect("where");
    assert_eq!(priced.len(), 1);
    let items: u64 = db.read(Item::all().count()).await.expect("count");
    assert_eq!(items, 1);
    assert!(db.read(Item::all().exists()).await.expect("exists"));
    let reduced: (u64, i64, Option<i64>, Option<f64>) = db
        .read(Item::all().reduce((
            count(),
            sum(Item::PRICE),
            max(Item::STOCK),
            mean(Item::PRICE),
        )))
        .await
        .expect("reduce");
    assert_eq!(reduced, (1, 40, Some(1), Some(40.0)));
    let empty: (u64, Option<i64>) = db
        .read(Item::where_(Item::PRICE.gt(1000)).reduce((count(), max(Item::PRICE))))
        .await
        .expect("reduce over no rows");
    assert_eq!(empty, (0, None));

    // A literal insert answers a list; `one()` answers the account.
    let second: Account = db
        .write(Account::insert().account_id("A2").balance(5).one())
        .await
        .expect("one() of an insert of literals");
    assert_eq!(second.balance, Some(5));
    let bought: Vec<Purchase> = db.write(purchase("O1")).await.expect("purchase");
    assert_eq!(bought.len(), 1);

    // An optional column that matches, and one that does not.
    let buyer = Account::get("A1");
    let lines = Purchase::where_(Purchase::BUYER.eq(&buyer));
    let rows: Vec<(Account, Option<Purchase>)> = db
        .read(select((&buyer, optional(&lines))))
        .await
        .expect("optional column");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0.account_id.as_deref(), Some("A1"));
    assert_eq!(
        rows[0].1.as_ref().and_then(|line| line.order_id.as_deref()),
        Some("O1")
    );
    let idle = Account::get("A2");
    let idle_lines = Purchase::where_(Purchase::BUYER.eq(&idle));
    let rows: Vec<(Account, Option<Purchase>)> = db
        .read(select((&idle, optional(&idle_lines))))
        .await
        .expect("absent optional column");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0.account_id.as_deref(), Some("A2"));
    assert!(rows[0].1.is_none(), "A2 bought nothing");

    // A collected column: each row's matching models, empty where none.
    let collected: Vec<(Account, Vec<Purchase>)> = db
        .read(select((&buyer, collect(&lines))))
        .await
        .expect("collected column");
    assert_eq!(collected.len(), 1);
    let orders: Vec<_> = collected[0]
        .1
        .iter()
        .map(|line| line.order_id.as_deref())
        .collect();
    assert_eq!(orders, [Some("O1")]);
    let none: Vec<(Account, Vec<Purchase>)> = db
        .read(select((&idle, collect(&idle_lines))))
        .await
        .expect("empty collected column");
    assert_eq!(none.len(), 1);
    assert!(none[0].1.is_empty(), "A2 bought nothing");
    let pairs: Vec<(Account, Item)> = db
        .read(cross((&Account::all(), &Item::all())).limit(10))
        .await
        .expect("cross");
    assert_eq!(pairs.len(), 2);
    let mut groups: Vec<(i64, (u64,))> = db
        .read(Account::all().group_by(Account::BALANCE).reduce((count(),)))
        .await
        .expect("group_by");
    groups.sort_unstable();
    assert_eq!(groups, vec![(5, (1,)), (60, (1,))]);
    let mut pairs: Vec<((i64, String), (u64,))> = db
        .read(
            Account::all()
                .group_by((Account::BALANCE, Account::ACCOUNT_ID))
                .reduce((count(),)),
        )
        .await
        .expect("group_by a tuple");
    pairs.sort_unstable();
    assert_eq!(
        pairs,
        vec![((5, "A2".to_owned()), (1,)), ((60, "A1".to_owned()), (1,))]
    );

    let mut read = db.read_transaction().await.expect("read block");
    let page = read
        .stage(Account::all().sort(Account::ACCOUNT_ID).offset(1).limit(1))
        .expect("page");
    let total = read.stage(Account::all().count()).expect("total");
    let first = read
        .stage(Account::all().sort(Account::ACCOUNT_ID).first())
        .expect("first");
    read.commit().await.expect("read commit");
    let page: Vec<Account> = page.result().expect("page");
    assert_eq!(page[0].account_id.as_deref(), Some("A2"));
    assert_eq!(total.result().expect("total"), 2);
    let first: Option<Account> = first.result().expect("first");
    assert_eq!(
        first.and_then(|account| account.account_id).as_deref(),
        Some("A1")
    );

    let charged: Vec<Account> = db
        .write(Account::get("A2").set(Account::BALANCE, 7))
        .await
        .expect("set answers the models it wrote");
    assert_eq!(charged[0].balance, Some(7));
    let put: Vec<Account> = db
        .write(Account::put().account_id("A3"))
        .await
        .expect("put");
    let again: Vec<Account> = db
        .write(Account::put().account_id("A3"))
        .await
        .expect("put again");
    assert_eq!(put.len(), 1);
    assert_eq!(put, again, "a put of an existing thing answers it");
    let deleted: Vec<Account> = db
        .write(Account::get("A3").delete())
        .await
        .expect("delete answers the models it deleted");
    assert_eq!(deleted, put);
    let none_deleted: u64 = db
        .write(Account::get("A3").delete().count())
        .await
        .expect("delete count");
    assert_eq!(none_deleted, 0);
    let refused = db
        .read(Account::get("A3").one())
        .await
        .expect_err("one of no rows");
    assert_eq!(refused.code().as_str(), "query_model_exactly_one");

    // A derived handle runs under limits tighter than the parent's.
    let narrow = db.with_limits(type_bridge::QueryExecutionResourceLimits {
        items: 1,
        ..type_bridge::QueryExecutionResourceLimits::default()
    });
    let refused = narrow
        .read(Account::all())
        .await
        .expect_err("two accounts exceed one item");
    assert_eq!(refused.code().as_str(), "processed_item_limit");
    let mut narrow_read = narrow.read_transaction().await.expect("read block");
    let staged = narrow_read.stage(Account::all()).expect("staged");
    let refused = narrow_read
        .commit()
        .await
        .err()
        .map(|error| error.code().as_str().to_owned())
        .or_else(|| {
            staged
                .result()
                .err()
                .map(|error| error.code().as_str().to_owned())
        });
    assert_eq!(refused.as_deref(), Some("processed_item_limit"));
    let accounts: Vec<Account> = db.read(Account::all()).await.expect("parent limits");
    assert_eq!(accounts.len(), 2);
    drop_database(raw).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_derived_proxy_limits_bound_value_plans() {
    if !staged_live::given_rows_supported("sdk_derived_proxy_limits_bound_value_plans").await {
        return;
    }
    let (name, raw) = seeded("sdk-typed-limits").await;
    database(name.clone())
        .await
        .write(Account::insert().account_id("A2").balance(5))
        .await
        .expect("a second account");
    let remote = proxy_database(&name).await;
    let narrow = remote.with_limits(type_bridge::QueryExecutionResourceLimits {
        items: 1,
        ..type_bridge::QueryExecutionResourceLimits::default()
    });
    let models = narrow.read(Account::all()).await;
    let groups = narrow
        .read(Account::all().group_by(Account::BALANCE).reduce((count(),)))
        .await;
    drop_database(raw).await;
    assert_eq!(
        models
            .expect_err("two accounts exceed one item")
            .code()
            .as_str(),
        "processed_item_limit"
    );
    assert_eq!(
        groups
            .expect_err("two groups exceed one item")
            .code()
            .as_str(),
        "processed_item_limit"
    );
}

#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn proxy_one_of_two_reports_cardinality() {
    let (name, raw) = seeded("sdk-proxy-one").await;
    let db = database(name.clone()).await;
    db.write(Account::insert().account_id("A2").balance(5))
        .await
        .unwrap();
    let direct = db.read(Account::all().one()).await.unwrap_err();
    let remote = proxy_database(&name)
        .await
        .read(Account::all().one())
        .await
        .unwrap_err();
    drop_database(raw).await;
    assert_eq!(direct.code(), "query_model_exactly_one");
    assert_eq!(remote.code(), direct.code());
}

#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn proxy_delete_answers_deleted_models() {
    let (name, raw) = seeded("sdk-proxy-delete").await;
    let db = proxy_database(&name).await;
    let before = db.read(Account::all()).await.unwrap();
    assert_eq!(before.len(), 1);
    let deleted = db.write(Account::get("A1").delete()).await;
    let left = db.read(Account::all().count()).await.unwrap();
    drop_database(raw).await;
    assert_eq!(left, 0);
    assert_eq!(deleted.unwrap(), before);
}

#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn optional_sum_keeps_every_item_in_counts() {
    let (name, raw) = seeded("sdk-reduce").await;
    let db = database(name).await;
    // I1 has stock 1 and price 40. I2 shares its group; I3 is a group without any price.
    db.write(Item::insert().item_id("I2").stock(1))
        .await
        .unwrap();
    db.write(Item::insert().item_id("I3").stock(2))
        .await
        .unwrap();
    let total = db
        .read(Item::all().reduce((count(), sum(Item::PRICE))))
        .await
        .unwrap();
    let mut groups = db
        .read(
            Item::all()
                .group_by(Item::STOCK)
                .reduce((count(), sum(Item::PRICE))),
        )
        .await
        .unwrap();
    drop_database(raw).await;
    groups.sort_unstable();
    assert_eq!((total, groups), ((3, 40), vec![(1, (2, 40)), (2, (1, 0))]));
}

#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn proxy_one_of_zero_reports_cardinality() {
    let (name, raw) = seeded("sdk-proxy-one-zero").await;
    let db = proxy_database(&name).await;
    let result = db.read(Account::get("absent").one()).await;
    drop_database(raw).await;
    assert_eq!(result.unwrap_err().code(), "query_model_exactly_one");
}

/// A collected column under a window: the limit counts accounts, not
/// purchases, and an account without a purchase collects none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn collected_purchases_window_their_accounts() {
    if !staged_live::given_rows_supported("collected_purchases_window_their_accounts").await {
        return;
    }
    let (name, raw) = seeded("sdk-steps-collect").await;
    raw.execute_raw(
        r#"insert $a2 isa account, has account-id "A2", has balance 10;
           $a3 isa account, has account-id "A3", has balance 10;"#,
        type_bridge_orm::TxType::Write,
    )
    .await
    .expect("accounts");
    raw.execute_raw(
        r#"match $a1 isa account, has account-id "A1"; $a2 isa account, has account-id "A2";
           $i isa item, has item-id "I1";
           insert (buyer: $a1, item: $i) isa purchase, has order-id "O1";
           (buyer: $a1, item: $i) isa purchase, has order-id "O2";
           (buyer: $a1, item: $i) isa purchase, has order-id "O3";
           (buyer: $a2, item: $i) isa purchase, has order-id "O4";
           (buyer: $a2, item: $i) isa purchase, has order-id "O5";"#,
        type_bridge_orm::TxType::Write,
    )
    .await
    .expect("purchases");
    let db = database(name).await;
    let account = Account::all();
    let purchases = Purchase::where_(Purchase::BUYER.eq(&account));
    let bought = |id: Option<&str>| match id {
        Some("A1") => 3,
        Some("A2") => 2,
        _ => 0,
    };
    for limit in [2, 3] {
        let rows: Vec<(Account, Vec<Purchase>)> = db
            .read(select((&account, collect(&purchases))).limit(limit))
            .await
            .expect("collected window");
        assert_eq!(rows.len() as u64, limit, "the limit counts accounts");
        for (account, purchases) in &rows {
            assert_eq!(purchases.len(), bought(account.account_id.as_deref()));
        }
    }
    drop_database(raw).await;
}
