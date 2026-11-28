//! The SDK plan builder against a live TypeDB 3.13.6 (TYPEDB_ADDRESS /
//! TYPEDB_HTTP_PORT), directly and through an in-process
//! `type-bridge-server` proxy; run it explicitly with `-- --ignored`.
//!
//! The proxy fixture is the server's own staged live fixture, so the server
//! crate keeps no dependency on this SDK.

#[path = "../../server/tests/support/staged_live.rs"]
mod staged_live;

#[path = "support/purchase_models.rs"]
mod purchase_models;

use std::future::Future;
use std::pin::Pin;

use axum::Router;

use staged_live::{
    LivePolicy, call, connect_options, drop_database, proxy_with, row_count, seeded, state,
};

/// The SDK's proxy route: every exchange goes to the in-process router.
struct RouterExchange(Router);

impl type_bridge::ProxyExchange for RouterExchange {
    fn capabilities(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Ok(call(&self.0, "GET", "/v3/capabilities", Vec::new()).await) })
    }

    fn exchange<'a>(
        &'a self,
        request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>> {
        Box::pin(async { Ok(call(&self.0, "POST", "/v3/staged", request.to_vec()).await) })
    }

    fn authority_fingerprint(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Ok(call(&self.0, "GET", "/v3/authority/fingerprint", Vec::new()).await) })
    }

    fn schema_authority(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Ok(call(&self.0, "GET", "/v3/authority", Vec::new()).await) })
    }
}

/// Authority on demand: the proxy's fingerprint names the purchase
/// package's authority, the downloaded bytes verify without the package,
/// and a purchase decoded under them commits over the proxy exactly like
/// the package's purchase does directly.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_downloaded_authority_plans_commit_like_package_plans_over_the_proxy() {
    if !staged_live::given_rows_supported(
        "sdk_downloaded_authority_plans_commit_like_package_plans_over_the_proxy",
    )
    .await
    {
        return;
    }
    use type_bridge::staged::{PlanAnswer, TransactionOptions};
    let package = purchase_models::package();
    let (proxy_name, proxied) = seeded("sdk-downloaded-authority").await;
    let (declared, _) = purchase_models::authority();
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = proxy_with(&proxy_name, policy, false, declared, purchase_models::SCOPE).await;
    let remote = type_bridge::ProxyDatabase::connect(
        type_bridge::ProxyConnectionPolicy::with_exchange(RouterExchange(proxy.router.clone())),
    )
    .await
    .expect("proxy connect");

    // Without a package: fetch, download and verify.
    let fingerprint = remote.authority_fingerprint().await.expect("fingerprint");
    let bytes = remote.schema_authority().await.expect("authority bytes");
    let authority =
        type_bridge::SchemaAuthority::from_bytes(&bytes, &fingerprint).expect("verified");
    assert_eq!(authority.managed_scope(), purchase_models::SCOPE);
    let decoded = type_bridge::plan::Plan::decode(
        &purchase_models::hand_built_purchase("O1", "I1", "A1")
            .canonical_bytes()
            .expect("bytes"),
        &authority,
    )
    .expect("decoded under the downloaded authority");

    let remote = remote.with_schema(package).expect("proxy schema bound");
    let mut tx = remote
        .transaction(TransactionOptions::default())
        .await
        .expect("proxy transaction");
    let pending = tx.stage(&decoded).expect("staged");
    tx.commit().await.expect("proxy commit");
    assert_eq!(*pending.get().expect("answer"), PlanAnswer::Matched(1));
    assert_eq!(state(&proxied).await, (1, 1, 1, 1));
    // The proxy never served the authority on the query path.
    assert_eq!(
        remote.authority_fingerprint().await.expect("again"),
        fingerprint
    );
    drop(proxy);
    drop_database(proxied).await;
}

/// The SDK plan builder's purchase equals the hand-built plan byte for
/// byte, and the same staged program gives the same answers and state
/// directly and over the proxy: the first purchase matches, the second
/// finds no stock and writes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_plan_builder_purchase_is_golden_and_commits_directly_and_over_the_proxy() {
    if !staged_live::given_rows_supported(
        "sdk_plan_builder_purchase_is_golden_and_commits_directly_and_over_the_proxy",
    )
    .await
    {
        return;
    }
    use type_bridge::staged::{PlanAnswer, TransactionOptions};
    let package = purchase_models::package();
    let first = purchase_models::purchase_plan(&package, "O1", "I1", "A1").expect("plan");
    let second = purchase_models::purchase_plan(&package, "O2", "I1", "A1").expect("plan");
    assert_eq!(
        first.canonical_bytes().expect("bytes"),
        purchase_models::hand_built_purchase("O1", "I1", "A1")
            .canonical_bytes()
            .expect("bytes"),
    );

    let (direct_name, direct) = seeded("sdk-builder-direct").await;
    let (proxy_name, proxied) = seeded("sdk-builder-proxy").await;
    let options = type_bridge::ConnectionOptions::new(
        std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into()),
        direct_name,
    )
    .http_port(connect_options().http_port);
    let db = type_bridge::Database::connect(options)
        .await
        .expect("sdk connect")
        .with_schema(package)
        .expect("schema bound");
    let program = |tx: &mut type_bridge::staged::Transaction<purchase_models::Shop>| {
        [&first, &second].map(|plan| tx.stage(plan).expect("staged"))
    };
    let answers = |pending: &[type_bridge::staged::Pending<PlanAnswer>; 2]| {
        pending
            .iter()
            .map(|answer| (*answer.get().expect("answer")).clone())
            .collect::<Vec<_>>()
    };
    let mut tx = db.transaction(TransactionOptions::default());
    let direct_answers = program(&mut tx);
    tx.commit().await.expect("direct commit");

    let (declared, _) = purchase_models::authority();
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = proxy_with(&proxy_name, policy, false, declared, purchase_models::SCOPE).await;
    let remote = type_bridge::ProxyDatabase::connect(
        type_bridge::ProxyConnectionPolicy::with_exchange(RouterExchange(proxy.router.clone())),
    )
    .await
    .expect("proxy connect")
    .with_schema(package)
    .expect("proxy schema bound");
    let mut remote_tx = remote
        .transaction(TransactionOptions::default())
        .await
        .expect("proxy transaction");
    let remote_answers = program(&mut remote_tx);
    remote_tx.commit().await.expect("proxy commit");

    assert_eq!(
        answers(&direct_answers),
        vec![PlanAnswer::Matched(1), PlanAnswer::Matched(0)]
    );
    assert_eq!(answers(&direct_answers), answers(&remote_answers));
    assert_eq!(state(&direct).await, (1, 1, 1, 1));
    assert_eq!(state(&direct).await, state(&proxied).await);
    drop(proxy);
    drop_database(direct).await;
    drop_database(proxied).await;
}

/// Two SDK transactions race the builder's purchase for the last item:
/// exactly one buys it, the other matches nothing or is rejected at commit,
/// and the item is never oversold.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_plan_builder_purchase_race_never_oversells() {
    if !staged_live::given_rows_supported("sdk_plan_builder_purchase_race_never_oversells").await {
        return;
    }
    use type_bridge::staged::{PlanAnswer, TransactionOptions};
    let package = purchase_models::package();
    let (name, raw) = seeded("sdk-builder-race").await;
    let options = type_bridge::ConnectionOptions::new(
        std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into()),
        name,
    )
    .http_port(connect_options().http_port);
    let db = type_bridge::Database::connect(options)
        .await
        .expect("sdk connect")
        .with_schema(package)
        .expect("schema bound");
    let racer = |order: &'static str| {
        let plan = purchase_models::purchase_plan(&package, order, "I1", "A1").expect("plan");
        let mut tx = db.transaction(TransactionOptions::default());
        let answer = tx.stage(&plan).expect("staged");
        async move {
            match tx.commit().await {
                Ok(()) => Ok((*answer.get().expect("answer")).clone()),
                Err(error) => Err(error),
            }
        }
    };
    let (left, right) = tokio::join!(racer("O1"), racer("O2"));
    let bought = [&left, &right]
        .into_iter()
        .filter(|outcome| matches!(outcome, Ok(PlanAnswer::Matched(1))))
        .count();
    assert_eq!(bought, 1, "exactly one racer buys: {left:?} / {right:?}");
    for outcome in [&left, &right] {
        match outcome {
            Ok(PlanAnswer::Matched(_)) => {}
            Err(error) => assert!(
                error.failure().is_some(),
                "the loser carries a typed failure: {error}"
            ),
            other => panic!("unexpected answer {other:?}"),
        }
    }
    assert_eq!(
        row_count(&raw, "match $p isa purchase; select $p;").await,
        1
    );
    drop_database(raw).await;
}

/// The design's purchase as three native steps under the purchase models:
/// take the item, charge the buyer, record the purchase.
fn step_purchase(order: &str) -> type_bridge::__steps::Step {
    use type_bridge::__steps::{Thing, Value, insert, plan};
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::ArithOp;
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};
    let attribute = |name| AttributeId::new(name).unwrap();
    let entity = |name| TypeId::new(TypeKind::Entity, name).unwrap();
    let purchase = TypeId::new(TypeKind::Relation, "purchase").unwrap();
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
    let buyer = buyer.and(item.field(attribute("price")).compare(
        ValueComparator::LessOrEqual,
        &buyer.field(attribute("balance")),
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
        purchase.clone(),
        vec![(owns(&purchase, "order-id"), text(order))],
        vec![
            (RoleId::new("purchase", "buyer").unwrap(), buyer),
            (RoleId::new("purchase", "item").unwrap(), item),
        ],
    );
    plan(&[take, charge, record])
}

/// The purchase written as three native steps builds the bytes of the same
/// calls made one by one, explains without a connection, and stages
/// and fires with the walkthrough's answer directly and over the proxy;
/// read back as models it answers the purchase it recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_step_purchase_builds_explains_stages_and_fires_directly_and_over_the_proxy() {
    if !staged_live::given_rows_supported(
        "sdk_step_purchase_builds_explains_stages_and_fires_directly_and_over_the_proxy",
    )
    .await
    {
        return;
    }
    use type_bridge::__steps::{self, StepOutcome};
    use type_bridge::staged::TransactionOptions;
    let package = purchase_models::package();
    let counted =
        __steps::program::<purchase_models::Shop>(&step_purchase("O1").count()).expect("built");
    let (declared, _) = purchase_models::authority();
    assert_eq!(
        counted.plans()[0].canonical_bytes().expect("bytes"),
        purchase_models::step_purchase("O1", "I1", "A1")
            .canonical_bytes()
            .expect("bytes"),
        "the steps record the same calls made one by one"
    );
    let explanation: serde_json::Value = serde_json::from_slice(
        &counted
            .explain()
            .expect("explained without a connection")
            .canonical_bytes()
            .expect("explanation bytes"),
    )
    .expect("explanation json");
    assert_eq!(explanation["steps"].as_array().expect("steps").len(), 1);
    let modelled = __steps::program::<purchase_models::Shop>(&step_purchase("O2")).expect("built");
    let models = |outcome: StepOutcome| match outcome {
        StepOutcome::Models(models) => models.row_count(),
        other => panic!("the purchase answers models, not {other:?}"),
    };

    let (direct_name, direct) = seeded("sdk-steps-direct").await;
    let (proxy_name, proxied) = seeded("sdk-steps-proxy").await;
    let options = type_bridge::ConnectionOptions::new(
        std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into()),
        direct_name,
    )
    .http_port(connect_options().http_port);
    let db = type_bridge::Database::connect(options)
        .await
        .expect("sdk connect")
        .with_schema(package)
        .expect("schema bound");
    // Direct: the walkthrough's answer, then nothing left to buy.
    match __steps::write(&db, &counted)
        .await
        .expect("direct purchase")
    {
        StepOutcome::Count(count) => assert_eq!(count, 1),
        other => panic!("a counted purchase answers its count, not {other:?}"),
    }
    assert_eq!(
        models(__steps::write(&db, &modelled).await.expect("again")),
        0
    );

    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = proxy_with(&proxy_name, policy, false, declared, purchase_models::SCOPE).await;
    let remote = type_bridge::ProxyDatabase::connect(
        type_bridge::ProxyConnectionPolicy::with_exchange(RouterExchange(proxy.router.clone())),
    )
    .await
    .expect("proxy connect")
    .with_schema(package)
    .expect("proxy schema bound");
    let mut tx = remote
        .transaction(TransactionOptions::default())
        .await
        .expect("proxy transaction");
    let bought = __steps::stage(&modelled, &mut tx).expect("staged");
    let unsold = __steps::stage(&counted, &mut tx).expect("staged");
    tx.commit().await.expect("proxy commit");
    assert_eq!(models(bought.outcome().expect("answer")), 1);
    match unsold.outcome().expect("answer") {
        StepOutcome::Count(count) => assert_eq!(count, 0),
        other => panic!("a counted purchase answers its count, not {other:?}"),
    }
    assert_eq!(state(&direct).await, (1, 1, 1, 1));
    assert_eq!(state(&direct).await, state(&proxied).await);
    drop(proxy);
    drop_database(direct).await;
    drop_database(proxied).await;
}

/// A native step read with a collected column answers each account once
/// with its purchases, an account without one with none; its window
/// counts accounts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_step_collected_purchases_window_their_accounts() {
    if !staged_live::given_rows_supported("sdk_step_collected_purchases_window_their_accounts")
        .await
    {
        return;
    }
    use type_bridge::__steps::{self, Column, StepOutcome, Thing, select};
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::query_plan::OrderDirection;
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let purchase = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let purchase =
        purchase.and(purchase.links(RoleId::new("purchase", "buyer").unwrap(), &account));
    let read = |limit: u64| {
        let read = select(vec![
            Column::Model(account.clone()),
            Column::Collect(purchase.clone()),
        ])
        .sort(vec![(
            account.field(AttributeId::new("account-id").unwrap()),
            OrderDirection::Ascending,
        )])
        .limit(limit);
        __steps::program::<purchase_models::Shop>(&read).expect("built")
    };
    let (name, seeded_db) = seeded("sdk-steps-collect").await;
    seeded_db
        .execute_raw(
            r#"insert $a2 isa account, has account-id "A2", has balance 10;
               $a3 isa account, has account-id "A3", has balance 10;"#,
            type_bridge_orm::TxType::Write,
        )
        .await
        .expect("accounts");
    seeded_db
        .execute_raw(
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
    let options = type_bridge::ConnectionOptions::new(
        std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into()),
        name,
    )
    .http_port(connect_options().http_port);
    let db = type_bridge::Database::connect(options)
        .await
        .expect("sdk connect")
        .with_schema(purchase_models::package())
        .expect("schema bound");
    for (limit, expected) in [(2, vec![3, 2]), (3, vec![3, 2, 0])] {
        let outcome = __steps::read(&db, &read(limit)).await.expect("read");
        let StepOutcome::Models(models) = outcome else {
            panic!("rows of models, not {outcome:?}")
        };
        let members: Vec<usize> = (0..models.row_count())
            .map(|row| models.collections()[0].members(row).len())
            .collect();
        assert_eq!(members, expected, "limit {limit}");
    }
    drop_database(seeded_db).await;
}
