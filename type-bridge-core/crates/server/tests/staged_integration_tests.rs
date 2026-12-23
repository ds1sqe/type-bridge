//! `/v3/staged` against a live TypeDB 3.16 (TYPEDB_ADDRESS /
//! TYPEDB_HTTP_PORT); run it explicitly with `-- --ignored`.
//!
//! The scenarios are the one-query race programs shared with the ORM's
//! live plan execution test, executed through the proxy and directly. The
//! Rust SDK's live step tests share the same proxy fixture from
//! `crates/rust/tests/step_live.rs`.

#[path = "support/staged_live.rs"]
mod staged_live;

#[path = "support/deadline_live.rs"]
mod deadline_live;

#[path = "../../rust/tests/support/purchase_plan.rs"]
mod purchase_plan;

#[path = "../../orm/tests/support/plan_shop.rs"]
mod shop;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use type_bridge_contract::query_plan::InputRow;
use type_bridge_contract::query_plan::{Operation, QueryPlan};
use type_bridge_contract::query_remote::RemoteCapabilities;
use type_bridge_contract::query_remote::{
    StagedAnswer, StagedLimits, StagedPlan, StagedRequest, StagedRequestSpec, VerifiedStagedReply,
};
use type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_core_lib::version::semantic_profile_id;
use type_bridge_orm::TxType;
use type_bridge_orm::remote_signing::Ed25519RemoteReplyVerifier;
use type_bridge_orm::session::staged::TransactionOptions;

use staged_live::{
    LivePolicy, Proxy, SEQUENCE, call, drop_database, proxy, race, row_count, seed, seeded, state,
};

fn text(value: &str) -> Option<CanonicalValue> {
    Some(CanonicalValue::String(
        CanonicalString::new(value).expect("text"),
    ))
}

/// A staged entry: the purchase template bound to one order, or a plan as is.
fn purchase_entry(proxy: &Proxy, order: &str, item: &str, account: &str) -> StagedPlan {
    let row = InputRow::new(vec![text(order), text(item), text(account)]);
    StagedPlan::new(&race::purchase_template(), vec![row], &proxy.declared).expect("entry")
}

fn plain_entry(proxy: &Proxy, plan: &QueryPlan) -> StagedPlan {
    StagedPlan::new(plan, vec![], &proxy.declared).expect("entry")
}

fn request(proxy: &Proxy, plans: Vec<StagedPlan>) -> StagedRequest {
    let nonce = format!(
        "tb-live-staged-nonce-{}-{:06}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let spec = StagedRequestSpec {
        nonce,
        kind: None,
        limits: StagedLimits::default(),
        plans,
        prepared_at_unix_ms: u64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_millis(),
        )
        .expect("millis"),
    };
    StagedRequest::new(spec, &proxy.declared, &proxy.advertisement).expect("staged request")
}

async fn post(proxy: &Proxy, request: &StagedRequest) -> Vec<u8> {
    let body = request.encode().expect("request bytes");
    call(&proxy.router, "POST", "/v3/staged", body).await
}

fn verify(proxy: &Proxy, request: &StagedRequest, reply: &[u8]) -> VerifiedStagedReply {
    VerifiedStagedReply::decode(
        reply,
        request,
        &proxy.advertisement,
        proxy.advertisement.reply_key(),
        &Ed25519RemoteReplyVerifier,
    )
    .expect("signed staged reply verifies")
}

fn failure_code(reply: &VerifiedStagedReply) -> String {
    reply.diagnostic().expect("failed reply").code().to_owned()
}

#[tokio::test]
async fn mismatching_bulk_documents_roll_back_direct_and_signed_proxy_writes() {
    use std::sync::Mutex;
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::query_plan::PlanBuilder;
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::OrmError;
    use type_bridge_orm::session::backend::{
        BoxFuture, DriverBackend, GivenRowsSpec, QueryResult, TransactionOps,
    };
    use type_bridge_orm::session::database::Database;

    #[derive(Default)]
    struct State {
        committed: usize,
        events: Vec<&'static str>,
    }
    struct Backend(Arc<Mutex<State>>);
    struct Transaction {
        state: Arc<Mutex<State>>,
        pending: usize,
    }
    impl DriverBackend for Backend {
        fn open_transaction(
            &self,
            _: &str,
            _: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            let transaction = Transaction {
                state: Arc::clone(&self.0),
                pending: 0,
            };
            Box::pin(async { Ok(Box::new(transaction) as Box<dyn TransactionOps>) })
        }
        fn is_open(&self) -> bool {
            true
        }
        fn supports_given_rows(&self) -> bool {
            true
        }
        fn server_version(&self) -> Option<type_bridge_core_lib::version::Version> {
            "3.16.0".parse().ok()
        }
        fn schema_text(&self, _: &str) -> BoxFuture<'_, Result<String, OrmError>> {
            let schema = race::SCHEMA_TYPEQL
                .replace(" @key", "")
                .replace(" @card(0..1)", "");
            Box::pin(async move { Ok(schema) })
        }
    }
    impl TransactionOps for Transaction {
        fn query(&mut self, _: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            self.pending += 1;
            self.state.lock().unwrap().events.push("query");
            Box::pin(async {
                Ok(QueryResult::Documents(vec![
                    serde_json::json!({"_iid":"0x01","_type":"item","attributes":{"item-id":"I1","stock":999}}),
                ]))
            })
        }
        fn query_with_rows(
            &mut self,
            query: &str,
            _: GivenRowsSpec,
        ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            self.query(query)
        }
        fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            let mut state = self.state.lock().unwrap();
            state.committed += self.pending;
            self.pending = 0;
            state.events.push("commit");
            Box::pin(async { Ok(()) })
        }
        fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            self.pending = 0;
            self.state.lock().unwrap().events.push("rollback");
            Box::pin(async { Ok(()) })
        }
        fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            self.state.lock().unwrap().events.push("close");
            Box::pin(async { Ok(()) })
        }
    }
    let mut builder = PlanBuilder::new();
    let item = TypeId::new(TypeKind::Entity, "item").unwrap();
    let created = builder.insert(item.clone());
    let field = |name| OwnsFactId::new(item.clone(), AttributeId::new(name).unwrap()).unwrap();
    builder
        .bind_model_rows(
            created,
            vec![vec![
                (field("item-id"), text("I1").unwrap()),
                (field("stock"), CanonicalValue::Long(1)),
            ]],
        )
        .fetch_held(created, vec![]);
    let built = builder
        .build_plans(
            &race::schema(),
            race::purchase_template().managed_semantics().clone(),
            false,
            type_bridge_contract::split::SplitLimits::CANONICAL,
        )
        .unwrap();
    let plan = &built.plans()[0];
    for proxy_transport in [false, true] {
        let state = Arc::new(Mutex::new(State::default()));
        let database = Database::with_backend(
            Box::new(Backend(Arc::clone(&state))),
            "type_bridge_bulk_validation",
        );
        if proxy_transport {
            let proxy = staged_live::proxy_with_database(
                "type_bridge_bulk_validation",
                LivePolicy {
                    vouch: true,
                    ..Default::default()
                },
                false,
                race::schema(),
                "type_bridge_bulk_validation",
                database,
            )
            .await;
            let entry = StagedPlan::new(plan, plan.given_rows().unwrap().to_vec(), &proxy.declared)
                .unwrap();
            let request = request(&proxy, vec![entry]);
            let reply = verify(&proxy, &request, &post(&proxy, &request).await);
            assert!(!reply.committed());
            assert_eq!(failure_code(&reply), "query_remote_document_value");
        } else {
            let mut transaction = database.transaction(TransactionOptions::default());
            let pending = transaction.stage_plan(plan).unwrap();
            assert_eq!(
                transaction
                    .commit()
                    .await
                    .unwrap_err()
                    .diagnostic()
                    .code()
                    .as_str(),
                "query_remote_document_value"
            );
            assert!(pending.get().is_err());
        }
        let state = state.lock().unwrap();
        assert_eq!(state.committed, 0);
        assert_eq!(state.events, ["query", "rollback", "close"]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn staged_purchase_matches_direct_transaction_answers_and_state() {
    if !staged_live::given_rows_supported(
        "staged_purchase_matches_direct_transaction_answers_and_state",
    )
    .await
    {
        return;
    }
    let (_, direct) = staged_live::seeded_keyless("direct").await;
    let (proxy_name, proxied) = staged_live::seeded_keyless("proxy").await;
    let proxy = proxy(&proxy_name, LivePolicy::default(), true).await;

    // Two transactions, the same plans each way: the purchase that takes the
    // last item, then a refused second purchase with reads and a delete.
    let reads = [
        race::stock_read(Operation::Count),
        race::stock_read(Operation::Exists),
        race::drop_price(),
    ];
    let mut direct_answers = Vec::new();
    let mut tx = direct.transaction(TransactionOptions::default());
    let bought = tx
        .stage_plan(&race::purchase("O1", "I1", "A1"))
        .expect("stage");
    tx.commit().await.expect("commit");
    let first = race::purchase_template();
    direct_answers.push(bought.get().expect("answer").to_staged(&first).expect("v3"));
    let refused = tx
        .stage_plan(&race::purchase("O2", "I1", "A1"))
        .expect("stage");
    let pending = reads
        .iter()
        .map(|plan| tx.stage_plan(plan).expect("stage"))
        .collect::<Vec<_>>();
    tx.commit().await.expect("commit");
    direct_answers.push(
        refused
            .get()
            .expect("answer")
            .to_staged(&first)
            .expect("v3"),
    );
    for (answer, plan) in pending.iter().zip(&reads) {
        direct_answers.push(answer.get().expect("answer").to_staged(plan).expect("v3"));
    }

    let mut proxy_answers: Vec<StagedAnswer> = Vec::new();
    let first_request = request(&proxy, vec![purchase_entry(&proxy, "O1", "I1", "A1")]);
    let reply = verify(&proxy, &first_request, &post(&proxy, &first_request).await);
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    proxy_answers.extend_from_slice(reply.answers());
    let mut entries = vec![purchase_entry(&proxy, "O2", "I1", "A1")];
    entries.extend(reads.iter().map(|plan| plain_entry(&proxy, plan)));
    let second_request = request(&proxy, entries);
    let reply = verify(
        &proxy,
        &second_request,
        &post(&proxy, &second_request).await,
    );
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    proxy_answers.extend_from_slice(reply.answers());

    assert_eq!(
        direct_answers,
        [
            StagedAnswer::Matched { value: 1 },
            StagedAnswer::Matched { value: 0 },
            StagedAnswer::Count { value: 1 },
            StagedAnswer::Exists { value: true },
            StagedAnswer::Matched { value: 1 },
        ]
    );
    assert_eq!(proxy_answers, direct_answers);
    assert_eq!(state(&direct).await, (1, 1, 1, 0));
    assert_eq!(state(&proxied).await, state(&direct).await);

    drop(proxy);
    drop_database(direct).await;
    drop_database(proxied).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn library_entry_purchase_matches_the_router() {
    if !staged_live::given_rows_supported("library_entry_purchase_matches_the_router").await {
        return;
    }
    let (routed_name, routed) = staged_live::seeded_keyless("routed").await;
    let (entered_name, entered) = staged_live::seeded_keyless("entered").await;
    let through_router = proxy(&routed_name, LivePolicy::default(), true).await;
    let through_entry = proxy(&entered_name, LivePolicy::default(), true).await;

    let reads = [
        race::stock_read(Operation::Count),
        race::stock_read(Operation::Exists),
    ];
    let mut entries = vec![purchase_entry(&through_router, "O1", "I1", "A1")];
    entries.extend(reads.iter().map(|plan| plain_entry(&through_router, plan)));
    let routed_request = request(&through_router, entries);
    let routed_reply = verify(
        &through_router,
        &routed_request,
        &post(&through_router, &routed_request).await,
    );
    assert!(routed_reply.committed(), "{:?}", routed_reply.diagnostic());

    let mut entries = vec![purchase_entry(&through_entry, "O1", "I1", "A1")];
    entries.extend(reads.iter().map(|plan| plain_entry(&through_entry, plan)));
    let entered_request = request(&through_entry, entries);
    let outcome = through_entry
        .execute_direct(entered_request.encode().expect("request bytes"))
        .await;
    assert_eq!(
        outcome.kind,
        type_bridge_server::transport::staged::StagedOutcomeKind::Committed
    );
    assert_eq!(outcome.code, "ok");
    let entered_reply = verify(&through_entry, &entered_request, &outcome.reply);
    assert!(
        entered_reply.committed(),
        "{:?}",
        entered_reply.diagnostic()
    );

    assert_eq!(entered_reply.answers(), routed_reply.answers());
    assert_eq!(
        entered_reply.answers(),
        [
            StagedAnswer::Matched { value: 1 },
            StagedAnswer::Count { value: 1 },
            StagedAnswer::Exists { value: true },
        ]
    );
    assert_eq!(state(&entered).await, state(&routed).await);
    assert_eq!(
        through_entry.commits.lock().expect("commits").len(),
        through_router.commits.lock().expect("commits").len()
    );

    drop(through_router);
    drop(through_entry);
    drop_database(routed).await;
    drop_database(entered).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn unauthenticated_staged_write_is_refused_and_writes_nothing() {
    let (name, db) = staged_live::seeded_keyless("unauthenticated").await;
    let proxy = proxy(&name, LivePolicy::default(), false).await;
    let staged = request(&proxy, vec![purchase_entry(&proxy, "O1", "I1", "A1")]);
    let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "staged_write_not_authorized");
    assert_eq!(state(&db).await, (0, 0, 0, 1));
    drop(proxy);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn resent_write_bytes_apply_once_and_read_as_unknown() {
    if !staged_live::given_rows_supported("resent_write_bytes_apply_once_and_read_as_unknown").await
    {
        return;
    }
    let (name, db) = staged_live::seeded_keyless("resent").await;
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = proxy(&name, policy, false).await;
    // A fresh stock so a second application would also match and write.
    db.execute_raw(
        r#"match $i isa item, has item-id "I1", has stock $s; update $i has stock 5;"#,
        TxType::Write,
    )
    .await
    .expect("restock");
    let staged = request(&proxy, vec![purchase_entry(&proxy, "O1", "I1", "A1")]);
    let first = verify(&proxy, &staged, &post(&proxy, &staged).await);
    assert!(first.committed(), "{:?}", first.diagnostic());
    // The same bytes again: the spent nonce refuses them, and the earlier
    // copy committed, so the refusal reads as unknown, never as nothing
    // applied.
    let resent = verify(&proxy, &staged, &post(&proxy, &staged).await);
    assert_eq!(failure_code(&resent), "commit_outcome_unknown");
    assert_eq!(row_count(&db, "match $p isa purchase; select $p;").await, 1);
    assert_eq!(
        row_count(
            &db,
            r#"match $i isa item, has item-id "I1", has stock 4; select $i;"#
        )
        .await,
        1
    );
    assert_eq!(proxy.commits.lock().expect("commits").len(), 1);
    drop(proxy);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn reply_withheld_after_commit_reports_an_unknown_outcome() {
    if !staged_live::given_rows_supported("reply_withheld_after_commit_reports_an_unknown_outcome")
        .await
    {
        return;
    }
    let (name, db) = staged_live::seeded_keyless("withheld").await;
    let withhold = Arc::new(AtomicBool::new(false));
    let policy = LivePolicy {
        vouch: true,
        withhold_next_reply: Arc::clone(&withhold),
        ..LivePolicy::default()
    };
    let proxy = proxy(&name, policy, false).await;
    withhold.store(true, Ordering::SeqCst);
    let staged = request(&proxy, vec![purchase_entry(&proxy, "O1", "I1", "A1")]);
    let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
    // The purchase committed, so the withheld reply must not read as a
    // safe-to-retry policy refusal.
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "commit_outcome_unknown");
    assert_eq!(row_count(&db, "match $p isa purchase; select $p;").await, 1);
    assert_eq!(proxy.commits.lock().expect("commits").len(), 1);
    drop(proxy);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn plan_policy_refuses_a_staged_delete_and_nothing_commits() {
    let (name, db) = staged_live::seeded_keyless("policy").await;
    let policy = LivePolicy {
        vouch: true,
        refuse: Some("query.write.delete"),
        ..LivePolicy::default()
    };
    let proxy = proxy(&name, policy, false).await;
    // The purchase comes first; the delete refusal must still drop it.
    let entries = vec![
        purchase_entry(&proxy, "O1", "I1", "A1"),
        plain_entry(&proxy, &race::drop_price()),
    ];
    let staged = request(&proxy, entries);
    let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "query_remote_policy_rejected");
    assert_eq!(state(&db).await, (0, 0, 0, 1));
    // Refused before anything executed, so the commit observer never runs.
    assert!(proxy.commits.lock().expect("commits").is_empty());
    drop(proxy);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn commit_hook_observes_an_stc2_conflict_between_racing_staged_purchases() {
    if !staged_live::given_rows_supported(
        "commit_hook_observes_an_stc2_conflict_between_racing_staged_purchases",
    )
    .await
    {
        return;
    }
    let (name, db) = staged_live::seeded_keyless("race").await;
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = Arc::new(proxy(&name, policy, false).await);
    // Two purchases of the same last item race; when their snapshots
    // overlap, one commits and the other is rejected with STC2. Overlap is
    // timing dependent, so race fresh items until one round conflicts.
    for round in 0..40 {
        let (item, account) = (format!("R{round}"), format!("B{round}"));
        seed(&db, &item, &account).await;
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let racers = ["a", "b"].map(|side| {
            let proxy = Arc::clone(&proxy);
            let barrier = Arc::clone(&barrier);
            let order = format!("O{round}{side}");
            let (item, account) = (item.clone(), account.clone());
            tokio::spawn(async move {
                let staged = request(
                    &proxy,
                    vec![purchase_entry(&proxy, &order, &item, &account)],
                );
                let body = staged.encode().expect("request bytes");
                barrier.wait().await;
                let reply = call(&proxy.router, "POST", "/v3/staged", body).await;
                verify(&proxy, &staged, &reply)
            })
        });
        let mut replies = Vec::new();
        for racer in racers {
            replies.push(racer.await.expect("racer"));
        }
        let bought = row_count(
            &db,
            &format!(r#"match $i isa item, has item-id "{item}"; $p isa purchase, links (item: $i); select $p;"#),
        )
        .await;
        assert_eq!(bought, 1, "exactly one racer buys the last item");
        let conflicted = replies.iter().filter(|reply| !reply.committed()).count();
        if conflicted == 0 {
            continue;
        }
        assert_eq!(conflicted, 1);
        let failed = replies
            .iter()
            .find(|reply| !reply.committed())
            .expect("failed");
        assert_eq!(failure_code(failed), "commit_definitely_aborted");
        let commits = proxy.commits.lock().expect("commits").clone();
        assert!(
            commits.contains(&(
                false,
                "commit_definitely_aborted".to_owned(),
                Some(SdkCommitFailureOutcome::DefinitelyAborted),
                Some("STC2".to_owned()),
            )),
            "{commits:?}"
        );
        drop(proxy);
        drop_database(db).await;
        return;
    }
    panic!("no racing round produced an STC2 conflict");
}

// The SDK seam: the core `Transaction` over the proxy route.

/// A staged transaction whose exchange posts to the in-process router.
/// `drop_first` loses the first reply after the server handled it.
fn sdk_transaction(
    proxy: &Proxy,
    drop_first: bool,
) -> (
    type_bridge_orm::session::staged::Transaction,
    Arc<AtomicU64>,
) {
    let sent = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&sent);
    let router = proxy.router.clone();
    let dropped = Arc::new(AtomicBool::new(!drop_first));
    let exchange: type_bridge_orm::session::StagedExchangeFn = Arc::new(move |bytes| {
        let router = router.clone();
        let counter = Arc::clone(&counter);
        let dropped = Arc::clone(&dropped);
        Box::pin(async move {
            counter.fetch_add(1, Ordering::SeqCst);
            let reply = call(&router, "POST", "/v3/staged", bytes).await;
            if dropped.swap(true, Ordering::SeqCst) {
                Ok(reply)
            } else {
                Err(
                    type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic::provider_failure(
                        type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write,
                    ),
                )
            }
        })
    });
    let advertisement = call_blocking_free(&proxy.advertisement);
    let tx = type_bridge_orm::session::staged::Transaction::over_proxy(
        proxy.declared.clone(),
        &advertisement,
        exchange,
        TransactionOptions::default(),
    )
    .expect("proxy transaction");
    (tx, sent)
}

fn call_blocking_free(advertisement: &RemoteCapabilities) -> Vec<u8> {
    advertisement.encode().expect("advertisement bytes")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_staged_purchase_over_the_proxy_matches_direct() {
    if !staged_live::given_rows_supported("sdk_staged_purchase_over_the_proxy_matches_direct").await
    {
        return;
    }
    use type_bridge_orm::session::staged::PlanAnswer;
    let (_, direct) = staged_live::seeded_keyless("sdk-direct").await;
    let (name, proxied) = staged_live::seeded_keyless("sdk-proxy").await;
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = proxy(&name, policy, false).await;
    let plans = [
        race::purchase("O1", "I1", "A1"),
        race::stock_read(Operation::Count),
        race::stock_read(Operation::Exists),
    ];
    let mut tx = direct.transaction(TransactionOptions::default());
    let direct_pending: Vec<_> = plans
        .iter()
        .map(|plan| tx.stage_plan(plan).expect("stage"))
        .collect();
    tx.commit().await.expect("direct commit");
    let (mut remote, sent) = sdk_transaction(&proxy, false);
    let remote_pending: Vec<_> = plans
        .iter()
        .map(|plan| remote.stage_plan(plan).expect("stage"))
        .collect();
    remote.commit().await.expect("proxy commit");
    let answers = |pending: &[type_bridge_orm::session::staged::Pending<PlanAnswer>]| {
        pending
            .iter()
            .map(|answer| (*answer.get().expect("answer")).clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(answers(&direct_pending), answers(&remote_pending));
    assert_eq!(answers(&remote_pending)[0], PlanAnswer::Matched(1));
    assert_eq!(state(&direct).await, state(&proxied).await);
    assert_eq!(sent.load(Ordering::SeqCst), 1);
    // A raw query never travels over the proxy.
    assert!(
        remote
            .stage(type_bridge_orm::session::staged::StagedQuery::new(
                "match $x isa item;",
                false
            ))
            .is_err()
    );
    drop(proxy);
    drop_database(direct).await;
    drop_database(proxied).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_dropped_reply_is_unknown_and_the_database_tells() {
    if !staged_live::given_rows_supported("sdk_dropped_reply_is_unknown_and_the_database_tells")
        .await
    {
        return;
    }
    let (name, db) = staged_live::seeded_keyless("sdk-lost-reply").await;
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = proxy(&name, policy, false).await;
    let (mut tx, sent) = sdk_transaction(&proxy, true);
    let bought = tx
        .stage_plan(&race::purchase("O1", "I1", "A1"))
        .expect("stage");
    let error = tx.commit().await.expect_err("the reply was dropped");
    assert_eq!(error.diagnostic().code().as_str(), "commit_outcome_unknown");
    assert!(
        bought.get().is_err(),
        "an unknown outcome publishes nothing"
    );
    // The caller reads the database: the purchase applied once.
    assert_eq!(sent.load(Ordering::SeqCst), 1);
    assert_eq!(row_count(&db, "match $p isa purchase; select $p;").await, 1);
    assert_eq!(proxy.commits.lock().expect("commits").len(), 1);
    drop(proxy);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn sdk_unauthenticated_write_is_refused_with_a_typed_error() {
    let (name, db) = staged_live::seeded_keyless("sdk-unauthenticated").await;
    let proxy = proxy(&name, LivePolicy::default(), false).await;
    let (mut tx, _) = sdk_transaction(&proxy, false);
    let bought = tx
        .stage_plan(&race::purchase("O1", "I1", "A1"))
        .expect("stage");
    let error = tx.commit().await.expect_err("refused");
    // The signed refusal keeps its code and applied nothing.
    assert_eq!(
        error.error.commit_failure_certainty(),
        Some(type_bridge_orm::error::CommitFailureCertainty::DefinitelyAborted)
    );
    assert_eq!(
        error.diagnostic().code().as_str(),
        "staged_write_not_authorized"
    );
    assert!(bought.get().is_err());
    assert_eq!(state(&db).await, (0, 0, 0, 1));
    drop(proxy);
    drop_database(db).await;
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The `writes` SDK conformance program's schema and managed scope.
const WRITES_BINDINGS: [&str; 4] = ["python", "node", "rust", "c"];

/// One suite of the `writes` SDK conformance suite: its schema fragment,
/// workspace, managed scope, live TypeQL and state checks.
struct WritesSuite {
    document: &'static str,
    schema: &'static str,
    workspace: &'static str,
    scope: &'static str,
    /// Live TypeQL, matching the declared schema exactly.
    typeql: fn() -> String,
    /// Data the provider writes into every database before serving.
    seed: Option<&'static str>,
    /// The program's state as the provider sees it, one count per check.
    state: &'static [(&'static str, &'static str)],
}

/// The purchase schema without keys or cardinalities.
fn purchase_typeql() -> String {
    race::SCHEMA_TYPEQL
        .replace(" @key", "")
        .replace(" @card(0..1)", "")
}

const WRITES_SUITES: [(&str, WritesSuite); 5] = [
    (
        "scenarios",
        WritesSuite {
            document: "shelf.yaml",
            schema: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/scenarios/schema/fragments/shelf.yaml"
            ),
            workspace: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/scenarios/typebridge.yaml"
            ),
            scope: "sdk-writes-scenarios",
            typeql: || {
                let preview =
                    std::fs::read_to_string(std::env::var("TB_SDK_WRITES_SCHEMA").unwrap())
                        .unwrap();
                format!(
                    "define {}",
                    preview
                        .trim()
                        .split("\n\n")
                        .map(|statement| statement
                            .strip_prefix("define ")
                            .expect("initial schema definition"))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            },
            seed: None,
            state: &[],
        },
    ),
    (
        "purchase",
        WritesSuite {
            document: "purchase.yaml",
            schema: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/purchase/schema/fragments/purchase.yaml"
            ),
            workspace: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/purchase/typebridge.yaml"
            ),
            scope: "sdk-writes-purchase",
            typeql: purchase_typeql,
            seed: None,
            state: &[
                (
                    "sold_out",
                    r#"match $i isa item, has item-id "I1", has stock 0; select $i;"#,
                ),
                (
                    "charged",
                    r#"match $a isa account, has account-id "A1", has balance 60; select $a;"#,
                ),
                ("orders", "match $p isa purchase; select $p;"),
                (
                    "on_call",
                    "match $d isa doctor, has on-call true; select $d;",
                ),
            ],
        },
    ),
    (
        "constraints",
        WritesSuite {
            document: "constraints.yaml",
            schema: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/constraints/schema/fragments/constraints.yaml"
            ),
            workspace: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/constraints/typebridge.yaml"
            ),
            scope: "sdk-writes-constraints",
            typeql: || race::SCHEMA_TYPEQL.to_owned(),
            seed: None,
            state: &[
                ("doctors", "match $d isa doctor; select $d;"),
                (
                    "on_call",
                    "match $d isa doctor, has on-call true; select $d;",
                ),
            ],
        },
    ),
    (
        "shop",
        WritesSuite {
            document: "shop.yaml",
            schema: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/shop/schema/fragments/shop.yaml"
            ),
            workspace: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/shop/typebridge.yaml"
            ),
            scope: "sdk-writes-shop",
            typeql: || SHOP_SCHEMA_TYPEQL.to_owned(),
            seed: None,
            state: &[
                (
                    "a1_balance_54",
                    r#"match $a isa account, has account-id "A1", has balance 54; select $a;"#,
                ),
                (
                    "a2_balance_0",
                    r#"match $a isa account, has account-id "A2", has balance 0; select $a;"#,
                ),
                (
                    "book_stock_0",
                    r#"match $i isa item, has sku "book", has stock 0; select $i;"#,
                ),
                (
                    "pen_stock_2",
                    r#"match $i isa item, has sku "pen", has stock 2; select $i;"#,
                ),
                (
                    "mug_stock_4",
                    r#"match $i isa item, has sku "mug", has stock 4; select $i;"#,
                ),
                (
                    "lamp_stock_0",
                    r#"match $i isa item, has sku "lamp", has stock 0; select $i;"#,
                ),
                (
                    "r1_balance_90",
                    r#"match $a isa account, has account-id "R1", has balance 90; select $a;"#,
                ),
                ("order_lines", "match $l isa order-line; select $l;"),
            ],
        },
    ),
    (
        "subtypes",
        WritesSuite {
            document: "subtypes.yaml",
            schema: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/subtypes/schema/fragments/subtypes.yaml"
            ),
            workspace: include_str!(
                "../../../../tests/contracts/sdk_conformance/writes/subtypes/typebridge.yaml"
            ),
            scope: "sdk-writes-subtypes",
            typeql: || purchase_typeql() + "\nrelation rush sub purchase;",
            // A1 bought purchase O1; A2 bought R1, a rush, which is a purchase.
            seed: Some(
                r#"insert $a1 isa account, has account-id "A1"; $a2 isa account, has account-id "A2";
                (buyer: $a1) isa purchase, has order-id "O1"; (buyer: $a2) isa rush, has order-id "R1";"#,
            ),
            // The provider's own answers to what the program reads.
            state: &[
                (
                    "bought",
                    "match $o isa purchase, links (buyer: $b); $b isa account; select $o, $b;",
                ),
                (
                    "bought_by_a2",
                    r#"match $o isa purchase, links (buyer: $b); $b isa account, has account-id "A2"; select $o, $b;"#,
                ),
                (
                    "bought_exactly",
                    "match $o isa! purchase, links (buyer: $b); $b isa account; select $o, $b;",
                ),
                ("rushes", "match $r isa rush; select $r;"),
            ],
        },
    ),
];

/// The live schema of the `shop` writes suite, exactly its `shop.yaml`.
const SHOP_SCHEMA_TYPEQL: &str = "define
attribute account-id, value string; attribute balance, value integer;
attribute sku, value string; attribute price, value integer; attribute stock, value integer;
attribute order-id, value string; attribute quantity, value integer;
entity account, owns account-id @key, owns balance @card(0..1), plays order-line:buyer;
entity item, owns sku @key, owns price @card(0..1), owns stock @card(0..1), plays order-line:item;
relation order-line, relates buyer, relates item, owns order-id @card(0..1), owns quantity @card(0..1);";

async fn shop_documents(
    db: &type_bridge_orm::session::database::Database,
    query: &str,
) -> Vec<serde_json::Value> {
    let type_bridge_orm::session::backend::QueryResult::Documents(documents) = db
        .execute_raw(query, TxType::Read)
        .await
        .expect("read shop documents")
    else {
        panic!("shop read must fetch documents")
    };
    documents
}

/// Each shop thing's key by its IID, as the scenarios read them.
async fn shop_keys(
    db: &type_bridge_orm::session::database::Database,
    query: &str,
) -> serde_json::Value {
    let mut names = serde_json::Map::new();
    for row in shop_documents(db, query).await {
        names.insert(row["iid"].as_str().unwrap().to_owned(), row["key"].clone());
    }
    names.into()
}

async fn writes_state(
    suite: &WritesSuite,
    scenario_reads: Option<&serde_json::Value>,
    db: &type_bridge_orm::session::database::Database,
) -> serde_json::Value {
    let mut state = serde_json::Map::new();
    if let Some(reads) = scenario_reads {
        for (name, query) in reads.as_object().expect("named raw reads") {
            state.insert(
                name.clone(),
                shop_documents(db, query.as_str().unwrap()).await.into(),
            );
        }
    }
    for (name, query) in suite.state {
        state.insert((*name).to_owned(), row_count(db, query).await.into());
    }
    serde_json::Value::Object(state)
}

/// Not a test: the live fixture of the `writes` SDK conformance suite. With
/// `TB_SDK_WRITES_FIXTURE_DIR` set, for the suite `TB_SDK_WRITES_SUITE`
/// names (default `purchase`), it creates, per binding, a direct database
/// and a database behind a vouching proxy, both holding the suite schema
/// and seed and nothing else; the proxy serves the suite's declared schema under its
/// managed scope, so plans built from the generated packages verify there.
/// It writes `fixture.json`, serves until a `stop` file appears, then
/// writes `observed.json` (proxy commits, the state of every database and,
/// for a shop story, its keys again) and drops the databases.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "SDK writes fixture; requires TB_SDK_WRITES_FIXTURE_DIR and a live TypeDB"]
async fn sdk_writes_fixture_serves_until_stopped() {
    let Ok(dir) = std::env::var("TB_SDK_WRITES_FIXTURE_DIR") else {
        return;
    };
    let suite_name = std::env::var("TB_SDK_WRITES_SUITE").unwrap_or_else(|_| "purchase".into());
    let (_, suite) = WRITES_SUITES
        .iter()
        .find(|(name, _)| *name == suite_name)
        .expect("a known writes suite");
    assert!(
        suite
            .workspace
            .contains(&format!("managed-scope: {}\n", suite.scope)),
        "the fixture serves the workspace's managed scope"
    );
    let dir = std::path::PathBuf::from(dir);
    let documents = type_bridge_schema::SchemaDocumentSet::parse([(
        type_bridge_contract::schema::DocumentId::new(suite.document).expect("document id"),
        suite.schema,
    )])
    .expect("suite schema parses");
    let declared = type_bridge_schema::normalize_documents(&documents).expect("suite schema");
    // The live-authority check is exact: the live schema is the declared one.
    let typeql = (suite.typeql)();
    let stories: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/contracts/sdk_conformance/writes/scenarios/scenarios.json"
    ))
    .expect("shop scenarios");
    let mut seeds = Vec::from_iter(suite.seed.map(str::to_owned));
    let mut race = false;
    let mut read_only = false;
    let scenario_reads = (suite_name == "scenarios").then(|| {
        let name = std::env::var("TB_SDK_WRITES_SCENARIO").expect("scenario name");
        let story = &stories["scenarios"][name];
        race = story["race"] == true;
        read_only = story["read_only"] == true;
        let setup = story["setup_from"]
            .as_str()
            .map_or(story, |name| &stories["scenarios"][name]);
        let givens = setup["givens"].as_array().expect("scenario givens");
        for query in std::iter::once(&stories["seed"]).chain(givens) {
            let lines = query.as_array().expect("lines of TypeQL");
            seeds.push(
                lines
                    .iter()
                    .map(|line| line.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        &stories["read_state"]
    });
    let mut bindings = serde_json::Map::new();
    let mut held = Vec::new();
    let mut server_version = None;
    let bindings_needed = if race {
        &WRITES_BINDINGS[..1]
    } else {
        &WRITES_BINDINGS[..]
    };
    for &binding in bindings_needed {
        let mut databases = Vec::new();
        let mut keys = serde_json::Map::new();
        let mut before = serde_json::Map::new();
        for transport in ["direct", "proxy"] {
            let prefix = std::env::var("TB_SDK_WRITES_DATABASE_PREFIX")
                .unwrap_or_else(|_| "tb_sdk_writes".to_owned());
            let name = format!(
                "{prefix}_{binding}_{transport}_{}_{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            );
            let db = staged_live::connect(&name).await;
            db.create_database().await.expect("database created");
            db.execute_raw(&typeql, TxType::Schema)
                .await
                .expect("schema");
            for seed in &seeds {
                db.execute_raw(seed, TxType::Write).await.expect("seed");
            }
            server_version.get_or_insert_with(|| db.server_version().expect("server version"));
            if scenario_reads.is_some() {
                let names = shop_keys(&db, stories["read_keys"].as_str().unwrap()).await;
                keys.insert(transport.to_owned(), names);
            }
            if race || read_only {
                before.insert(
                    transport.to_owned(),
                    writes_state(suite, scenario_reads, &db).await,
                );
            }
            databases.push((name, db));
        }
        let policy = LivePolicy {
            vouch: true,
            record_writes_only: race,
            ..LivePolicy::default()
        };
        let proxy = staged_live::proxy_with(
            &databases[1].0,
            policy,
            false,
            declared.clone(),
            suite.scope,
        )
        .await;
        let port = serve(&proxy).await;
        bindings.insert(
            binding.to_owned(),
            serde_json::json!({
                "direct_database": databases[0].0,
                "keys": keys,
                "before": before,
                "proxy_database": databases[1].0,
                "proxy_endpoint": format!("http://127.0.0.1:{port}"),
            }),
        );
        held.push((binding, proxy, databases));
    }
    let server_version = server_version.expect("writes fixture has bindings");
    let fixture = serde_json::json!({
        "profile": semantic_profile_id(&server_version).expect("supported profile"),
        "server_version": server_version.to_string(),
        "scope": suite.scope,
        "bindings": bindings,
    });
    std::fs::write(dir.join("fixture.json"), fixture.to_string()).expect("fixture written");
    while !dir.join("stop").exists() {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let mut observed = serde_json::Map::new();
    for (binding, proxy, databases) in &held {
        let commits: Vec<_> = proxy
            .commits
            .lock()
            .expect("commits")
            .iter()
            .filter_map(|(committed, code, _, failure)| {
                if race {
                    Some(failure.as_ref().unwrap_or(code).clone())
                } else if failure.as_deref() == Some("STC2") {
                    None
                } else {
                    Some(format!("{committed}:{code}"))
                }
            })
            .collect();
        let mut seen = serde_json::json!({
            "proxy_commits": commits,
            "direct_state": writes_state(suite, scenario_reads, &databases[0].1).await,
            "proxy_state": writes_state(suite, scenario_reads, &databases[1].1).await,
        });
        // A story's statement may insert a keyed thing: name it afterwards.
        if scenario_reads.is_some() {
            let query = stories["read_keys"].as_str().unwrap();
            seen["direct_keys"] = shop_keys(&databases[0].1, query).await;
            seen["proxy_keys"] = shop_keys(&databases[1].1, query).await;
        }
        observed.insert((*binding).to_owned(), seen);
    }
    std::fs::write(
        dir.join("observed.json"),
        serde_json::Value::Object(observed).to_string(),
    )
    .expect("observed written");
    for (_, proxy, databases) in held {
        drop(proxy);
        for (_, db) in databases {
            drop_database(db).await;
        }
    }
}

/// Serve one live proxy over HTTP. A request carrying `x-tb-drop-reply`
/// loses its first reply after the server handled it, as a dropped
/// connection would.
async fn serve(proxy: &Proxy) -> u16 {
    let dropped = Arc::new(AtomicBool::new(false));
    let router = proxy.router.clone().layer(axum::middleware::from_fn(
        move |request: Request<Body>, next: axum::middleware::Next| {
            let dropped = Arc::clone(&dropped);
            async move {
                let drop_reply = request.headers().contains_key("x-tb-drop-reply")
                    && request.uri().path() == "/v3/staged";
                let response = next.run(request).await;
                if drop_reply && !dropped.swap(true, Ordering::SeqCst) {
                    let _ = response.into_body().collect().await;
                    return axum::response::Response::builder()
                        .status(StatusCode::BAD_GATEWAY)
                        .body(Body::from("reply lost"))
                        .expect("lost reply");
                }
                response
            }
        },
    ));
    static NEXT_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let listener = if let Ok(range) = std::env::var("TB_STAGED_PROXY_PORT_RANGE") {
        let (first, last) = range.split_once('-').expect("proxy port range first-last");
        let first = first.parse::<u16>().expect("first proxy port");
        let last = last.parse::<u16>().expect("last proxy port");
        assert!(first > 0 && first <= last, "invalid proxy port range");
        loop {
            let port = first
                .checked_add(NEXT_PORT.fetch_add(1, Ordering::Relaxed))
                .filter(|port| *port <= last)
                .expect("assigned proxy port range exhausted");
            match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
                Ok(listener) => break listener,
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
                Err(error) => panic!("proxy bind: {error}"),
            }
        }
    } else {
        tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind")
    };
    let port = listener.local_addr().expect("address").port();
    tokio::spawn(async move { axum::serve(listener, router).await });
    port
}

/// Not a test: the live fixture the Node and Python SDK suites stage
/// against. With `TB_STAGED_FIXTURE_DIR` set it seeds four databases,
/// serves a vouching proxy (purchase), a vouching proxy that loses one
/// reply on request (lost_reply) and a non-vouching proxy (refusal), writes
/// `fixture.json` there and serves until a `stop` file appears.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "SDK live fixture; requires TB_STAGED_FIXTURE_DIR and a live TypeDB"]
async fn sdk_staged_fixture_serves_until_stopped() {
    let Ok(dir) = std::env::var("TB_STAGED_FIXTURE_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let (direct_name, direct) = seeded("fixture-direct").await;
    let (_, declared) = step_projection();
    let mut proxies = serde_json::Map::new();
    let mut held = Vec::new();
    for (role, vouch) in [("purchase", true), ("lost_reply", true), ("refused", false)] {
        let (name, db) = seeded(&format!("fixture-{role}")).await;
        let policy = LivePolicy {
            vouch,
            ..LivePolicy::default()
        };
        let proxy = staged_live::proxy_with(
            &name,
            policy,
            false,
            declared.clone(),
            &format!("server-live-{name}"),
        )
        .await;
        let port = serve(&proxy).await;
        let commits = Arc::clone(&proxy.commits);
        proxies.insert(
            role.to_owned(),
            serde_json::json!({
                "database": name,
                "endpoint": format!("http://127.0.0.1:{port}"),
                "scope": format!("server-live-{name}"),
            }),
        );
        held.push((proxy, db, commits));
    }
    let profile = semantic_profile_id(&direct.server_version().expect("server version"))
        .expect("supported profile");
    let plan = |plan: QueryPlan| hex(&plan.canonical_bytes().expect("plan bytes"));
    let fixture = serde_json::json!({
        "direct_database": direct_name,
        "profile": profile,
        "declared_hex": hex(
            &type_bridge_contract::schema::encode_declared_schema(&declared)
                .expect("declared bytes"),
        ),
        "plans_hex": {
            "purchase": plan(race::purchase("O1", "I1", "A1")),
            "count": plan(race::stock_read(Operation::Count)),
            "exists": plan(race::stock_read(Operation::Exists)),
        },
        "proxies": proxies,
    });
    std::fs::write(dir.join("fixture.json"), fixture.to_string()).expect("fixture written");
    while !dir.join("stop").exists() {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    // Commits the proxies observed, one line per proxy, for the caller to check.
    let observed: Vec<_> = held
        .iter()
        .map(|(_, _, commits)| {
            commits
                .lock()
                .expect("commits")
                .iter()
                .map(|(committed, code, ..)| format!("{committed}:{code}"))
                .collect::<Vec<_>>()
        })
        .collect();
    let mut states = Vec::new();
    for (_, db, _) in &held {
        states.push(format!("{:?}", state(db).await));
    }
    std::fs::write(
        dir.join("observed.json"),
        serde_json::json!({ "commits": observed, "states": states, "direct": format!("{:?}", state(&direct).await) }).to_string(),
    )
    .expect("observed written");
    for (proxy, db, _) in held {
        drop(proxy);
        drop_database(db).await;
    }
    drop_database(direct).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn staged_fetch_documents_equal_direct_answers_with_role_evidence() {
    let (name, db) = staged_live::seeded_keyless("fetch_docs").await;
    let proxy = proxy(&name, LivePolicy::default(), true).await;
    let mut tx = db.transaction(TransactionOptions::default());
    tx.stage_plan(&race::purchase("O1", "I1", "A1")).unwrap();
    tx.commit().await.unwrap();
    let insert = race::insert_doctor_fetch("bob");
    let inserted_request = request(&proxy, vec![plain_entry(&proxy, &insert)]);
    let inserted_reply = verify(
        &proxy,
        &inserted_request,
        &post(&proxy, &inserted_request).await,
    );
    assert!(
        inserted_reply.committed(),
        "{:?}",
        inserted_reply.diagnostic()
    );
    assert!(
        matches!(&inserted_reply.answers()[0], StagedAnswer::Documents { documents } if documents.len() == 1)
    );
    // Reading the same persisted things preserves their exact identities.
    for plan in [race::touch_fetch(), race::purchase_fetch()] {
        let pending = tx.stage_plan(&plan).unwrap();
        tx.commit().await.unwrap();
        let expected = pending.get().unwrap().to_staged(&plan).unwrap();
        assert!(
            matches!(&expected, StagedAnswer::Documents { documents } if !documents.is_empty())
        );
        let request = request(&proxy, vec![plain_entry(&proxy, &plan)]);
        let reply = verify(&proxy, &request, &post(&proxy, &request).await);
        assert!(reply.committed(), "{:?}", reply.diagnostic());
        assert_eq!(reply.answers(), [expected]);
    }
    db.execute_raw(
        "match $p isa purchase, links (item: $i); delete links (item: $i) of $p;",
        TxType::Write,
    )
    .await
    .unwrap();
    let plan = race::purchase_fetch();
    let pending = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    let expected = pending.get().unwrap().to_staged(&plan).unwrap();
    let mut limits = plan.limits();
    limits.structural.predicate_nodes = plan.predicate_nodes();
    let tight = type_bridge_contract::query_plan::decode_query_plan_with_limits(
        &plan.canonical_bytes().unwrap(),
        &proxy.declared,
        limits,
    )
    .unwrap();
    let mut selector = type_bridge_contract::query_plan::PlanBuilder::new();
    let purchase = selector.exact(
        type_bridge_contract::id::TypeId::new(
            type_bridge_contract::id::TypeKind::Relation,
            "purchase",
        )
        .unwrap(),
    );
    selector.returning(vec![purchase]);
    let selector = selector
        .build(&proxy.declared, plan.managed_semantics().clone())
        .unwrap();
    let mut exact = db.transaction(TransactionOptions::default());
    let pending = exact
        .stage_plan_stack(
            vec![
                plain_entry(&proxy, &selector),
                StagedPlan::new_with_hydration(
                    &tight,
                    type_bridge_contract::query_remote::StagedHydration {
                        source_plan: 0,
                        source_column: 0,
                        provider_bytes: None,
                    },
                    &proxy.declared,
                )
                .unwrap(),
            ],
            Arc::new(proxy.declared.clone()),
        )
        .unwrap();
    exact.commit().await.unwrap();
    assert_eq!(
        pending[1].get().unwrap().to_staged(&tight).unwrap(),
        expected
    );
    let optional_request = request(&proxy, vec![plain_entry(&proxy, &plan)]);
    let reply = verify(
        &proxy,
        &optional_request,
        &post(&proxy, &optional_request).await,
    );
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    assert_eq!(reply.answers(), [expected]);

    // Exercise a result-dependent fetch against the same persisted item as
    // the direct fetch. Its IID is first known inside the staged transaction.
    let semantics = race::purchase_template().managed_semantics().clone();
    let item =
        type_bridge_contract::id::TypeId::new(type_bridge_contract::id::TypeKind::Entity, "item")
            .unwrap();
    let mut selection = type_bridge_contract::query_plan::PlanBuilder::new();
    let root = selection.exact(item.clone());
    selection.returning(vec![root]);
    let selection = selection.build(&proxy.declared, semantics.clone()).unwrap();
    let mut fetch = type_bridge_contract::query_plan::PlanBuilder::new();
    let root = fetch.exact(item);
    fetch.fetch(root, vec![]);
    let fetch = fetch.build(&proxy.declared, semantics).unwrap();
    let direct = tx.stage_plan(&fetch).unwrap();
    tx.commit().await.unwrap();
    let expected = direct.get().unwrap().to_staged(&fetch).unwrap();
    let dependency = type_bridge_contract::query_remote::StagedHydration {
        source_plan: 0,
        source_column: 0,
        provider_bytes: Some(4096),
    };
    let hydrated = request(
        &proxy,
        vec![
            plain_entry(&proxy, &selection),
            StagedPlan::new_with_hydration(&fetch, dependency, &proxy.declared).unwrap(),
        ],
    );
    let reply = verify(&proxy, &hydrated, &post(&proxy, &hydrated).await);
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    assert_eq!(reply.answers()[1], expected);

    let exhausted = request(
        &proxy,
        vec![
            plain_entry(&proxy, &selection),
            StagedPlan::new_with_hydration(
                &fetch,
                type_bridge_contract::query_remote::StagedHydration {
                    provider_bytes: Some(0),
                    ..dependency
                },
                &proxy.declared,
            )
            .unwrap(),
        ],
    );
    let mut direct = db.transaction(TransactionOptions::default());
    direct
        .stage_plan_stack(exhausted.plans().to_vec(), Arc::new(proxy.declared.clone()))
        .unwrap();
    let direct_failure = direct.commit().await.unwrap_err().diagnostic();
    let refused = verify(&proxy, &exhausted, &post(&proxy, &exhausted).await);
    assert_eq!(
        refused.diagnostic().unwrap().host_json().unwrap()["details"],
        serde_json::to_value(direct_failure.host_json()).unwrap()["details"],
    );
    assert_eq!(
        failure_code(&refused),
        type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT.as_str()
    );

    let large_name = "x".repeat(10_000);
    db.execute_raw(
        &format!("insert $d isa doctor, has name \"{large_name}\", has on-call true;"),
        TxType::Write,
    )
    .await
    .unwrap();
    let plan = race::touch_fetch();
    let mut bounded = db.transaction(TransactionOptions::default().with_answer_limits(
        type_bridge_orm::session::backend::BoundedAnswerLimits {
            max_bytes: 4096,
            ..Default::default()
        },
    ));
    bounded.stage_plan(&plan).unwrap();
    let direct_failure = bounded.commit().await.unwrap_err().diagnostic();
    let mut bounded_spec = request(&proxy, vec![plain_entry(&proxy, &plan)])
        .encode()
        .unwrap();
    let mut wire: serde_json::Value = serde_json::from_slice(&bounded_spec).unwrap();
    wire["limits"]["max_bytes"] = 4096.into();
    bounded_spec = type_bridge_contract::codec::to_canonical_json(&wire).unwrap();
    let bounded_request =
        StagedRequest::decode(&bounded_spec, &proxy.declared, &proxy.advertisement).unwrap();
    let reply = verify(
        &proxy,
        &bounded_request,
        &post(&proxy, &bounded_request).await,
    );
    assert_eq!(
        failure_code(&reply),
        type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT.as_str()
    );
    let remote_failure = reply.diagnostic().unwrap().host_json().unwrap();
    let direct_failure = serde_json::to_value(direct_failure.host_json()).unwrap();
    assert_eq!(remote_failure["details"], direct_failure["details"]);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB"]
async fn staged_deletion_snapshots_equal_direct_pre_images() {
    let (name, db) = staged_live::seeded_keyless("delete_snapshots").await;
    db.execute_raw(
        "insert $d isa doctor, has name \"alice\", has on-call true;",
        TxType::Write,
    )
    .await
    .unwrap();
    let proxy = proxy(&name, LivePolicy::default(), true).await;
    let plan = race::delete_doctors_returning();
    let mut direct = db.transaction(TransactionOptions::default().with_never_commit(true));
    let pending = direct.stage_plan(&plan).unwrap();
    direct.commit().await.unwrap();
    let expected = pending.get().unwrap().to_staged(&plan).unwrap();
    assert!(matches!(&expected, StagedAnswer::Documents { documents } if !documents.is_empty()));
    let deletion = request(&proxy, vec![plain_entry(&proxy, &plan)]);
    let reply = verify(&proxy, &deletion, &post(&proxy, &deletion).await);
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    assert_eq!(reply.answers(), [expected]);
    let empty = request(&proxy, vec![plain_entry(&proxy, &plan)]);
    let reply = verify(&proxy, &empty, &post(&proxy, &empty).await);
    assert!(reply.committed());
    assert!(
        matches!(&reply.answers()[0], StagedAnswer::Documents { documents } if documents.is_empty())
    );
    drop_database(db).await;
}

/// Includes commit and answer materialization; setup is outside the timed region.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires TYPE_BRIDGE_COST_LIVE=1 and a live TypeDB"]
async fn deletion_snapshot_cost_direct_and_staged() {
    use std::time::Instant;
    use type_bridge_orm::{GivenRowsSpec, GivenValue};

    if std::env::var("TYPE_BRIDGE_COST_LIVE").as_deref() != Ok("1") {
        return;
    }
    let (name, db) = staged_live::seeded_keyless("delete_cost").await;
    let proxy = proxy(&name, LivePolicy::default(), true).await;
    let plans = [race::delete_doctors(), race::delete_doctors_returning()];
    let mut samples = [[Vec::new(), Vec::new()], [Vec::new(), Vec::new()]];
    // One warm-up and three measured runs; alternate operation order.
    for run in 0..4 {
        for (route, route_samples) in samples.iter_mut().enumerate() {
            for operation in if run % 2 == 0 { [0, 1] } else { [1, 0] } {
                let tx = db.transaction_context(TxType::Write).await.unwrap();
                tx.query_with_rows(
                    "given $name: string; insert $d isa doctor, has name == $name, has on-call true;",
                    GivenRowsSpec {
                        variables: vec!["name".into()],
                        rows: (0..5000)
                            .map(|index| vec![GivenValue::String(format!("cost-{index}"))])
                            .collect(),
                    },
                )
                .await
                .unwrap();
                tx.commit_classified().await.unwrap();
                let plan = &plans[operation];
                let (elapsed, answer) = if route == 0 {
                    let mut transaction = db.transaction(TransactionOptions::default());
                    let pending = transaction.stage_plan(plan).unwrap();
                    let started = Instant::now();
                    transaction.commit().await.unwrap();
                    let answer = pending.get().unwrap().to_staged(plan).unwrap();
                    (started.elapsed().as_secs_f64(), answer)
                } else {
                    let request = request(&proxy, vec![plain_entry(&proxy, plan)]);
                    let started = Instant::now();
                    let reply = verify(&proxy, &request, &post(&proxy, &request).await);
                    assert!(reply.committed(), "{:?}", reply.diagnostic());
                    (started.elapsed().as_secs_f64(), reply.answers()[0].clone())
                };
                match answer {
                    StagedAnswer::Documents { documents } => assert_eq!(documents.len(), 5000),
                    StagedAnswer::Matched { value } => assert_eq!(value, 5000),
                    _ => panic!("unexpected deletion answer"),
                }
                let remaining = db
                    .execute_raw(
                        "match $d isa doctor; fetch { \"iid\": iid($d) };",
                        TxType::Read,
                    )
                    .await
                    .unwrap();
                assert!(
                    matches!(remaining, type_bridge_orm::session::backend::QueryResult::Documents(documents) if documents.is_empty())
                );
                if run != 0 {
                    route_samples[operation].push(elapsed);
                }
            }
        }
    }
    for (route, mut samples) in samples.into_iter().enumerate() {
        for values in &mut samples {
            values.sort_by(f64::total_cmp);
        }
        let plain = samples[0][1];
        let returning = samples[1][1];
        println!(
            "delete-cost route={} rows=5000 runs=3 plain_median_s={plain:.6} returning_median_s={returning:.6} overhead_percent={:.2}",
            if route == 0 {
                "direct"
            } else {
                "staged-router"
            },
            (returning / plain - 1.0) * 100.0
        );
    }
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB"]
async fn deletion_snapshots_preserve_subtypes_and_players_across_routes() {
    use type_bridge_contract::query_remote::RemoteFieldValue;
    let (name, db) = staged_live::seeded_keyless("delete_subtypes").await;
    db.execute_raw(
        "define entity doctor-report sub doctor; entity doctor-memo sub doctor;",
        TxType::Schema,
    )
    .await
    .unwrap();
    db.execute_raw(
        "insert $a isa doctor-report, has name \"report\", has on-call true; $b isa doctor-memo, has name \"memo\", has on-call true;",
        TxType::Write,
    ).await.unwrap();
    db.execute_raw(
        "match $a isa account; $i isa item; insert $p isa purchase, links (buyer: $a, item: $i), has order-id \"snapshot\";",
        TxType::Write,
    ).await.unwrap();
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy::default(),
        true,
        race::deletion_subtype_schema(),
        "delete-subtypes",
    )
    .await;
    let plans = [
        race::delete_doctor_subtypes_returning(),
        race::delete_purchases_returning(true),
    ];
    let mut direct = db.transaction(TransactionOptions::default().with_never_commit(true));
    let pending = plans
        .iter()
        .map(|plan| direct.stage_plan(plan).unwrap())
        .collect::<Vec<_>>();
    direct.commit().await.unwrap();
    let mut expected = pending
        .iter()
        .zip(&plans)
        .map(|(pending, plan)| pending.get().unwrap().to_staged(plan).unwrap())
        .collect::<Vec<_>>();
    let StagedAnswer::Documents { documents } = &expected[0] else {
        panic!("expected subtype snapshots")
    };
    let mut labels = documents
        .iter()
        .map(|document| {
            let RemoteFieldValue::Scalar {
                value: CanonicalValue::String(label),
            } = &document["_type"]
            else {
                panic!("expected exact type")
            };
            label.as_str().to_owned()
        })
        .collect::<Vec<_>>();
    labels.sort();
    assert_eq!(labels, ["doctor-memo", "doctor-report"]);
    let StagedAnswer::Documents { documents } = &expected[1] else {
        panic!("expected relation snapshot")
    };
    assert_eq!(documents.len(), 1);
    for (index, label, attributes) in [
        (
            0,
            "account",
            vec![
                ("account-id", text("A1").unwrap()),
                ("balance", CanonicalValue::Long(100)),
            ],
        ),
        (
            1,
            "item",
            vec![
                ("item-id", text("I1").unwrap()),
                ("stock", CanonicalValue::Long(1)),
                ("price", CanonicalValue::Long(40)),
            ],
        ),
    ] {
        let RemoteFieldValue::Documents { documents: players } =
            &documents[0][&format!("_role_{index}_players")]
        else {
            panic!("expected a player list")
        };
        let [player] = players.as_slice() else {
            panic!("expected one player")
        };
        let RemoteFieldValue::Scalar {
            value: CanonicalValue::String(iid),
        } = &player["_iid"]
        else {
            panic!("expected a present player IID")
        };
        assert!(type_bridge_contract::id::is_canonical_thing_iid(
            iid.as_str()
        ));
        assert_eq!(
            player["_type"],
            RemoteFieldValue::Scalar {
                value: text(label).unwrap()
            }
        );
        let RemoteFieldValue::Document { fields } = &player["attributes"] else {
            panic!("expected stored player attributes")
        };
        for (name, expected) in attributes {
            match &fields[name] {
                RemoteFieldValue::Scalar { value } => assert_eq!(value, &expected),
                RemoteFieldValue::List { values } => assert_eq!(values, &[expected]),
                _ => panic!("expected a present player attribute: {name}"),
            }
        }
    }
    let deletion = request(
        &proxy,
        plans.iter().map(|plan| plain_entry(&proxy, plan)).collect(),
    );
    let reply = verify(&proxy, &deletion, &post(&proxy, &deletion).await);
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    let mut actual = reply.answers().to_vec();
    // This plan has no ordering stage; compare the complete document sets.
    for answers in [&mut expected, &mut actual] {
        for answer in answers {
            if let StagedAnswer::Documents { documents } = answer {
                documents.sort_by_cached_key(|document| serde_json::to_string(document).unwrap());
            }
        }
    }
    assert_eq!(actual, expected);
    let absent = request(
        &proxy,
        plans.iter().map(|plan| plain_entry(&proxy, plan)).collect(),
    );
    let reply = verify(&proxy, &absent, &post(&proxy, &absent).await);
    assert!(reply.committed());
    assert!(reply.answers().iter().all(
        |answer| matches!(answer, StagedAnswer::Documents { documents } if documents.is_empty())
    ));
    for label in ["account", "item"] {
        let answer = db
            .execute_raw(
                &format!("match $p isa {label}; fetch {{ \"iid\": iid($p) }};"),
                TxType::Read,
            )
            .await
            .unwrap();
        assert!(
            matches!(answer, type_bridge_orm::session::backend::QueryResult::Documents(documents) if documents.len() == 1)
        );
    }
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn string_comparator_plans_and_semantic_limits_match_direct_and_staged() {
    use tracing::instrument::WithSubscriber;
    use tracing_subscriber::layer::SubscriberExt;
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_orm::session::backend::AnswerLimits;
    let name = staged_live::live_database::name("strings");
    let db = staged_live::connect(&name).await;
    db.create_database().await.unwrap();
    db.execute_raw(
        &race::SCHEMA_TYPEQL
            .replace(" @key", "")
            .replace(" @card(0..1)", ""),
        TxType::Schema,
    )
    .await
    .unwrap();
    db.execute_raw(r#"insert $a isa doctor, has name "Ada.L", has on-call true; $b isa doctor, has name "Grace", has on-call false;"#, TxType::Write).await.unwrap();
    let proxy = proxy(&name, LivePolicy::default(), true).await;
    for (comparator, needles) in [
        (ValueComparator::Contains, vec!["Ada", "Grace"]),
        (ValueComparator::StartsWith, vec!["Ada."]),
        (ValueComparator::EndsWith, vec![".L"]),
        (ValueComparator::Like, vec!["^Ada.*", "^Grace$"]),
    ] {
        let plan = race::string_read(comparator, &needles);
        let mut tx = db.transaction(TransactionOptions::default());
        let pending = tx.stage_plan(&plan).unwrap();
        let records = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = Arc::clone(&records);
        let dispatch = type_bridge_orm::debug::scoped(
            tracing_subscriber::registry()
                .with(tracing_subscriber::EnvFilter::new("type_bridge=trace"))
                .with(type_bridge_orm::debug::DebugLayer(Arc::new(move |event| {
                    captured.lock().unwrap().push(event.clone());
                }))),
        );
        tx.commit().with_subscriber(dispatch).await.unwrap();
        let statements: Vec<_> = records
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| {
                event
                    .fields
                    .get("statement")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(
            statements,
            type_bridge_orm::plan_explain::explain(&plan)
                .unwrap()
                .statements
        );
        let direct = pending.get().unwrap().to_staged(&plan).unwrap();
        let entry =
            StagedPlan::new(&plan, plan.given_rows().unwrap().to_vec(), &proxy.declared).unwrap();
        let staged = request(&proxy, vec![entry]);
        let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
        assert_eq!(reply.answers(), &[direct]);
    }
    let type_bridge_orm::session::backend::QueryResult::Documents(identities) = db
        .execute_raw(
            r#"match $doctor isa doctor; fetch {"iid":iid($doctor)};"#,
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("IID probe must return documents")
    };
    for (iid, name) in [
        (identities[0]["iid"].as_str().unwrap(), "nobody"),
        ("0x1e0000000000000000ffff", "Grace"),
    ] {
        let plan = race::doctor_iid_or_name(iid, name);
        let explanation = type_bridge_orm::plan_explain::explain(&plan).unwrap();
        assert!(!explanation.statements.join("\n").contains(iid));
        let mut tx = db.transaction(TransactionOptions::default());
        let pending = tx.stage_plan(&plan).unwrap();
        tx.commit().await.unwrap();
        let direct = pending.get().unwrap().to_staged(&plan).unwrap();
        assert!(matches!(&direct, StagedAnswer::Documents { documents } if documents.len() == 1));
        let entry =
            StagedPlan::new(&plan, plan.given_rows().unwrap().to_vec(), &proxy.declared).unwrap();
        let staged = request(&proxy, vec![entry]);
        let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
        assert_eq!(reply.answers(), &[direct]);
    }
    let plan = race::rematch_doctor_window();
    let mut tx = db.transaction(TransactionOptions::default());
    let pending = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    let direct = pending.get().unwrap().to_staged(&plan).unwrap();
    assert!(matches!(&direct, StagedAnswer::Documents { documents } if documents.len() == 1));
    let entry = StagedPlan::new(&plan, vec![], &proxy.declared).unwrap();
    let staged = request(&proxy, vec![entry]);
    let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
    assert_eq!(reply.answers(), &[direct]);
    let plan = race::string_read(ValueComparator::Contains, &["Ada"]);
    let mut tx = db.transaction(
        TransactionOptions::default().with_answer_limits(AnswerLimits {
            max_attribute_values: 0,
            ..AnswerLimits::default()
        }),
    );
    tx.stage_plan(&plan).unwrap();
    let error = tx.commit().await.unwrap_err();
    assert_eq!(
        error.diagnostic().code().as_str(),
        "hydrated_attribute_value_limit"
    );
    let entry =
        StagedPlan::new(&plan, plan.given_rows().unwrap().to_vec(), &proxy.declared).unwrap();
    let staged = StagedRequest::new(
        StagedRequestSpec {
            nonce: format!(
                "tb270-04a-limits-{}",
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ),
            kind: None,
            limits: StagedLimits {
                max_attribute_values: Some(0),
                ..StagedLimits::default()
            },
            plans: vec![entry],
            prepared_at_unix_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64,
        },
        &proxy.declared,
        &proxy.advertisement,
    )
    .unwrap();
    let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
    assert_eq!(failure_code(&reply), "hydrated_attribute_value_limit");
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn one_shot_read_stack_matches_borrowed_and_staged_answers() {
    use type_bridge_orm::session::backend::AnswerCancellation;
    use type_bridge_orm::{QueryExecutionDeadline, QueryExecutionResourceLimits};
    let name = staged_live::live_database::name("stack");
    let db = staged_live::connect(&name).await;
    db.create_database().await.unwrap();
    db.execute_raw(
        &race::SCHEMA_TYPEQL
            .replace(" @key", "")
            .replace(" @card(0..1)", ""),
        TxType::Schema,
    )
    .await
    .unwrap();
    seed(&db, "I1", "A1").await;
    db.execute_raw(
        r#"insert $d isa doctor, has name "alice", has on-call true;"#,
        TxType::Write,
    )
    .await
    .unwrap();
    let proxy = proxy(&name, LivePolicy::default(), true).await;
    let plans = [
        race::string_read(
            type_bridge_contract::migration_assertion::ValueComparator::Contains,
            &["alice"],
        ),
        race::stock_reduce_count(),
    ];
    let policy = QueryExecutionResourceLimits::default();
    let cancellation = AnswerCancellation::default();
    let direct = db
        .execute_plans(
            &plans,
            &policy,
            &cancellation,
            QueryExecutionDeadline::for_limits(policy),
        )
        .await
        .unwrap();
    let context = db.transaction_context(TxType::Read).await.unwrap();
    let borrowed = context
        .execute_plans(
            &plans,
            &policy,
            &cancellation,
            QueryExecutionDeadline::for_limits(policy),
        )
        .await
        .unwrap();
    context.close().await.unwrap();
    assert_eq!(direct, borrowed);
    assert!(
        matches!(&direct[0], type_bridge_orm::session::staged::PlanAnswer::Documents(documents) if documents.len() == 1)
    );
    let staged = request(
        &proxy,
        plans
            .iter()
            .map(|plan| {
                StagedPlan::new(
                    plan,
                    plan.given_rows().unwrap_or(&[]).to_vec(),
                    &proxy.declared,
                )
                .unwrap()
            })
            .collect(),
    );
    let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
    let remote = reply
        .answers()
        .iter()
        .zip(&plans)
        .map(|(answer, plan)| {
            type_bridge_orm::session::staged::PlanAnswer::from_staged(answer, plan).unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(direct, remote);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn explicitly_raised_string_limits_round_trip_large_values_direct_and_staged() {
    use type_bridge_contract::limits::QueryLimits;
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_orm::session::staged::PlanAnswer;
    println!("WIDE_RUNNER pid={}", std::process::id());
    let name = staged_live::live_database::name("wide");
    let db = staged_live::connect(&name).await;
    db.create_database().await.unwrap();
    db.execute_raw(
        &race::SCHEMA_TYPEQL
            .replace(" @key", "")
            .replace(" @card(0..1)", ""),
        TxType::Schema,
    )
    .await
    .unwrap();
    let large = "x".repeat(1024 * 1024 + 1);
    db.execute_raw(
        &format!("insert $d isa doctor, has name \"{large}\", has on-call true;"),
        TxType::Write,
    )
    .await
    .unwrap();
    let limits =
        QueryLimits::from_overrides([("canonical_string_bytes", 2 * 1024 * 1024)]).unwrap();
    let proxy = proxy(
        &name,
        LivePolicy {
            query_limits: Some(limits),
            ..Default::default()
        },
        true,
    )
    .await;
    let plan = race::string_read_with_limits(ValueComparator::Equal, &[&large], limits);
    let mut direct_tx = db.transaction(TransactionOptions::default().with_never_commit(true));
    let pending = direct_tx.stage_plan(&plan).unwrap();
    direct_tx.commit().await.unwrap();
    let direct = pending.get().unwrap();
    assert!(matches!(&*direct, PlanAnswer::Documents(documents) if documents.len() == 1));
    let request_spec = || StagedRequestSpec {
        nonce: format!("tb270-04a-wide-request-{}", std::process::id()),
        kind: None,
        limits: StagedLimits::default(),
        plans: vec![
            StagedPlan::new(&plan, plan.given_rows().unwrap().to_vec(), &proxy.declared).unwrap(),
        ],
        prepared_at_unix_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64,
    };
    assert!(StagedRequest::new(request_spec(), &proxy.declared, &proxy.advertisement).is_err());
    let staged = StagedRequest::new_with_limits(
        request_spec(),
        &proxy.declared,
        &proxy.advertisement,
        limits,
    )
    .unwrap();
    let reply = verify(&proxy, &staged, &post(&proxy, &staged).await);
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    assert_eq!(reply.answers(), [direct.to_staged(&plan).unwrap()]);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn generated_manager_filter_targets_share_answers_and_one_staged_exchange() {
    use std::sync::Mutex;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::projection::{
        BindingTarget, ProjectedTokenIdentity, ProjectionConfig, ProjectionHandler,
    };
    use type_bridge_contract::query_remote::StagedKind;
    use type_bridge_contract::schema::{DocumentId, OwnsFactId};
    use type_bridge_orm::plan_authority::QueryAuthority;
    use type_bridge_orm::projected_crud::ProjectedCrudInvocationControl;
    use type_bridge_orm::{
        AnswerCancellation, InstalledRuntimeProjection, ProjectedAttributeValue,
        ProjectedCrudExecutor, ProjectedManagerComparison, ProjectedManagerFilter,
        ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl, ProxyEndpoint,
        ProxyQueryConnection, QueryExecutionResourceLimits, QueryTarget,
    };
    let name = staged_live::live_database::name("manager_filter_proxy");
    let database = staged_live::connect(&name).await;
    database.create_database().await.unwrap();
    database.execute_raw("define attribute filter-key, value string; entity filter-person, owns filter-key @key, plays filter-edge:member; relation filter-edge, owns filter-key @key, relates member @card(0..2);", TxType::Schema).await.unwrap();
    database.execute_raw("insert $a isa filter-person, has filter-key \"alice\"; $b isa filter-person, has filter-key \"bob\"; $e isa filter-edge, has filter-key \"pair\", links (member: $a, member: $b);", TxType::Write).await.unwrap();
    let documents = type_bridge_schema::SchemaDocumentSet::parse([(
        DocumentId::new("manager-filter-live.yaml").unwrap(),
        "format: typebridge.schema/v2\nattributes:\n  filter-key: { value: string }\nentities:\n  filter-person:\n    owns:\n      filter-key: { key: true }\nrelations:\n  filter-edge:\n    owns:\n      filter-key: { key: true }\n    relates:\n      member: { card: { min: 0, max: 2 } }\nplays:\n  filter-person:\n    filter-edge: [member]\n",
    )]).unwrap();
    let declared = type_bridge_schema::normalize_documents(&documents).unwrap();
    let profile =
        SemanticProfileId::new(semantic_profile_id(&database.server_version().unwrap()).unwrap())
            .unwrap();
    let resolved = type_bridge_schema::resolve(&declared, &profile).unwrap();
    let installed = InstalledRuntimeProjection::try_new(
        type_bridge_schema::project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &[ProjectionHandler::rust_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap();
    let scope = format!("manager-filter-{name}");
    let context = type_bridge_schema::ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new(&scope).unwrap(),
        profile.clone(),
        type_bridge_schema::schema_authority_capability_vocabulary(),
    );
    let verified = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &context,
    )
    .unwrap();
    let installed = installed.with_schema_authority(&verified);

    let mut proxy = staged_live::proxy_with(
        &name,
        LivePolicy::default(),
        false,
        declared.clone(),
        &scope,
    )
    .await;
    fn record_staged(proxy: &mut Proxy) -> Arc<Mutex<Vec<Vec<u8>>>> {
        let requests = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let captured = Arc::clone(&requests);
        proxy.router = proxy.router.clone().layer(axum::middleware::from_fn(
            move |request: Request<Body>, next: axum::middleware::Next| {
                let captured = Arc::clone(&captured);
                async move {
                    if request.uri().path() == "/v3/staged" {
                        let (parts, body) = request.into_parts();
                        let bytes = body.collect().await.unwrap().to_bytes();
                        captured.lock().unwrap().push(bytes.to_vec());
                        next.run(Request::from_parts(parts, Body::from(bytes)))
                            .await
                    } else {
                        next.run(request).await
                    }
                }
            },
        ));
        requests
    }
    use tracing::instrument::WithSubscriber;
    use tracing_subscriber::layer::SubscriberExt;
    let statements = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&statements);
    let server_dispatch = type_bridge_orm::debug::scoped(
        tracing_subscriber::registry()
            .with(tracing_subscriber::EnvFilter::new("type_bridge=trace"))
            .with(type_bridge_orm::debug::DebugLayer(Arc::new(move |event| {
                if event.name == "type_bridge.io.provider.statement"
                    && let Some(statement) = event
                        .fields
                        .get("statement")
                        .and_then(serde_json::Value::as_str)
                {
                    observed.lock().unwrap().push(statement.to_owned());
                }
            }))),
    );
    proxy.router = proxy.router.clone().layer(axum::middleware::from_fn(
        move |request: Request<Body>, next: axum::middleware::Next| {
            next.run(request).with_subscriber(server_dispatch.clone())
        },
    ));
    let requests = record_staged(&mut proxy);
    let port = serve(&proxy).await;
    let authority = Arc::new(
        QueryAuthority::from_declared_bytes(
            &type_bridge_contract::schema::encode_declared_schema(&declared).unwrap(),
            &scope,
            profile.as_str(),
        )
        .unwrap(),
    );
    let policy = QueryExecutionResourceLimits {
        items: 100,
        ..QueryExecutionResourceLimits::default()
    };
    let connection = ProxyQueryConnection::connect(
        &ProxyEndpoint::new(format!("http://127.0.0.1:{port}")),
        Some(proxy.advertisement.encode().unwrap()),
        Arc::clone(&authority),
        policy,
        policy,
        &AnswerCancellation::default(),
    )
    .await
    .unwrap();
    let control =
        || ProjectedManagerFilterInvocationControl::capture(policy, AnswerCancellation::default());
    let model = TypeId::new(TypeKind::Entity, "filter-person").unwrap();
    let all = ProjectedManagerFilter::try_new(&installed, model.clone()).unwrap();
    let key = OwnsFactId::new(model.clone(), AttributeId::new("filter-key").unwrap()).unwrap();
    let by_key = |text: &str| {
        let value = ProjectedAttributeValue::try_new(
            &installed,
            TypeId::new(TypeKind::Attribute, "filter-key").unwrap(),
            CanonicalValue::String(CanonicalString::new(text).unwrap()),
        )
        .unwrap();
        all.try_and(
            &installed,
            &ProjectedTokenIdentity::Field {
                owner: model.clone(),
                field: key.clone(),
            },
            ProjectedManagerComparison::Eq,
            &value,
        )
        .unwrap()
    };
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let direct = executor
        .all_with_control(&database, &all, control())
        .await
        .unwrap();
    let remote = executor
        .all_on_target(QueryTarget::Proxy(&connection), &all, control())
        .await
        .unwrap();
    assert_eq!(direct.len(), 2);
    assert_eq!(remote.len(), 2);
    for thing in &remote {
        let expected = direct
            .iter()
            .find(|candidate| candidate.iid() == thing.iid())
            .unwrap();
        assert_eq!(thing.fields(), expected.fields());
        assert!(thing.origin_carrier().is_some());
    }
    let direct = executor
        .first_with_control(&database, &by_key("alice"), control())
        .await
        .unwrap()
        .unwrap();
    let remote = executor
        .first_on_target(QueryTarget::Proxy(&connection), &by_key("alice"), control())
        .await
        .unwrap()
        .unwrap();
    let explained = executor
        .explain_on_target(
            QueryTarget::Proxy(&connection),
            &by_key("alice"),
            type_bridge_orm::ProjectedManagerReadTerminal::First,
            control(),
        )
        .unwrap();
    let json = String::from_utf8(explained.canonical_bytes().unwrap()).unwrap();
    assert!(!json.contains("alice"));
    let observed = statements.lock().unwrap().clone();
    assert!(
        observed
            .iter()
            .any(|statement| statement.contains("given") && statement.contains("filter-key")),
        "{observed:?}"
    );
    assert!(
        observed
            .iter()
            .all(|statement| !statement.contains("alice") && !statement.contains("bob"))
    );
    assert_eq!(remote.iid(), direct.iid());
    assert_eq!(remote.fields(), direct.fields());
    assert_eq!(
        executor
            .count_with_control(&database, &all, control())
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        executor
            .count_on_target(QueryTarget::Proxy(&connection), &all, control())
            .await
            .unwrap(),
        2
    );
    assert!(
        executor
            .exists_with_control(&database, &all, control())
            .await
            .unwrap()
    );
    assert!(
        executor
            .exists_on_target(QueryTarget::Proxy(&connection), &all, control())
            .await
            .unwrap()
    );
    assert!(
        executor
            .first_on_target(
                QueryTarget::Proxy(&connection),
                &by_key("missing"),
                control()
            )
            .await
            .unwrap()
            .is_none()
    );
    let crud = ProjectedCrudExecutor::new(&installed);
    let crud_control =
        || ProjectedCrudInvocationControl::capture(policy, AnswerCancellation::default());
    let edge_model = TypeId::new(TypeKind::Relation, "filter-edge").unwrap();
    let edges = executor
        .all_with_control(
            &database,
            &ProjectedManagerFilter::try_new(&installed, edge_model.clone()).unwrap(),
            control(),
        )
        .await
        .unwrap();
    assert_eq!(edges.len(), 1);
    for (model, iid, expected_count) in
        [(&model, direct.iid(), 2), (&edge_model, edges[0].iid(), 1)]
    {
        let direct_thing = crud
            .get_by_iid_on_target(QueryTarget::Database(&database), model, iid, crud_control())
            .await
            .unwrap()
            .unwrap();
        let remote_thing = crud
            .get_by_iid_on_target(QueryTarget::Proxy(&connection), model, iid, crud_control())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(remote_thing.iid(), direct_thing.iid());
        assert_eq!(remote_thing.fields(), direct_thing.fields());
        assert!(remote_thing.origin_carrier().is_some());
        if model.kind() == TypeKind::Relation {
            let direct_players = direct_thing
                .roles()
                .values()
                .flatten()
                .map(|player| player.iid())
                .collect::<Vec<_>>();
            let remote_players = remote_thing
                .roles()
                .values()
                .flatten()
                .map(|player| player.iid())
                .collect::<Vec<_>>();
            assert_eq!(remote_players, direct_players);
            assert_eq!(remote_players.len(), 2);
        }
        assert_eq!(
            crud.count_on_target(QueryTarget::Database(&database), model, crud_control())
                .await
                .unwrap(),
            expected_count
        );
        assert_eq!(
            crud.count_on_target(QueryTarget::Proxy(&connection), model, crud_control())
                .await
                .unwrap(),
            expected_count
        );
        assert!(
            crud.get_by_iid_on_target(
                QueryTarget::Proxy(&connection),
                model,
                "0xffff",
                crud_control()
            )
            .await
            .unwrap()
            .is_none()
        );
    }
    {
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 11);
        for bytes in captured.iter() {
            let request = StagedRequest::decode(bytes, &declared, &proxy.advertisement).unwrap();
            assert_eq!(request.kind(), StagedKind::Read);
            assert_eq!(request.plans().len(), 1);
        }
    }
    assert_eq!(proxy.commits.lock().unwrap().len(), 11);
    let defaults =
        QueryExecutionResourceLimits::default_for(type_bridge_orm::AnswerTransport::Proxy);
    let default_connection = ProxyQueryConnection::connect(
        &ProxyEndpoint::new(format!("http://127.0.0.1:{port}")),
        Some(proxy.advertisement.encode().unwrap()),
        Arc::clone(&authority),
        defaults,
        defaults,
        &AnswerCancellation::default(),
    )
    .await
    .unwrap()
    .with_caller_item_limit(None);
    assert_eq!(
        executor
            .all_on_target(
                QueryTarget::Proxy(&default_connection),
                &all,
                ProjectedManagerFilterInvocationControl::capture(
                    Default::default(),
                    Default::default()
                )
            )
            .await
            .unwrap()
            .len(),
        2
    );
    {
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 12);
        let request =
            StagedRequest::decode(captured.last().unwrap(), &declared, &proxy.advertisement)
                .unwrap();
        assert_eq!(request.limits().max_items, 65_536);
        assert!(
            request.plans()[0]
                .plan()
                .pipeline()
                .iter()
                .any(|stage| matches!(
                    stage,
                    type_bridge_contract::query_plan::Stage::Limit { rows: 100_001 }
                ))
        );
    }
    assert_eq!(proxy.commits.lock().unwrap().len(), 12);
    for expected in [&direct, &edges[0]] {
        let remote = crud
            .get_by_iid_on_target(
                QueryTarget::Proxy(&default_connection),
                expected.type_id(),
                expected.iid(),
                None,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(remote.iid(), expected.iid());
        assert_eq!(remote.fields(), expected.fields());
        assert_eq!(
            remote
                .roles()
                .values()
                .flatten()
                .map(|player| player.iid())
                .collect::<Vec<_>>(),
            expected
                .roles()
                .values()
                .flatten()
                .map(|player| player.iid())
                .collect::<Vec<_>>()
        );
        assert!(remote.origin_carrier().is_some());
    }
    {
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 14);
        for bytes in &captured[12..] {
            let request = StagedRequest::decode(bytes, &declared, &proxy.advertisement).unwrap();
            assert_eq!(request.kind(), StagedKind::Read);
            assert_eq!(request.plans().len(), 1);
            assert_eq!(request.limits().max_items, 65_536);
        }
    }
    assert_eq!(proxy.commits.lock().unwrap().len(), 14);
    let mut bounded = staged_live::proxy_with(
        &name,
        LivePolicy {
            answer_limits: Some(QueryExecutionResourceLimits {
                items: 1,
                ..defaults
            }),
            ..Default::default()
        },
        false,
        declared.clone(),
        &scope,
    )
    .await;
    let bounded_requests = record_staged(&mut bounded);
    let bounded_port = serve(&bounded).await;
    let bounded_connection = ProxyQueryConnection::connect(
        &ProxyEndpoint::new(format!("http://127.0.0.1:{bounded_port}")),
        Some(bounded.advertisement.encode().unwrap()),
        Arc::clone(&authority),
        policy,
        policy,
        &AnswerCancellation::default(),
    )
    .await
    .unwrap();
    let diagnostic = executor
        .all_on_target(QueryTarget::Proxy(&bounded_connection), &all, control())
        .await
        .unwrap_err()
        .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read);
    assert_eq!(
        diagnostic.code().as_str(),
        type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT.as_str()
    );
    {
        let captured = bounded_requests.lock().unwrap();
        assert_eq!(captured.len(), 1);
        let request =
            StagedRequest::decode(&captured[0], &declared, &bounded.advertisement).unwrap();
        assert_eq!(request.limits().max_items, 1);
        assert!(
            request.plans()[0]
                .plan()
                .pipeline()
                .iter()
                .any(|stage| matches!(
                    stage,
                    type_bridge_contract::query_plan::Stage::Limit { rows: 101 }
                ))
        );
    }
    {
        let bounded_outcomes = bounded.commits.lock().unwrap();
        assert_eq!(bounded_outcomes.len(), 1);
        assert!(!bounded_outcomes[0].0);
    }
    drop(bounded_connection);
    drop(bounded);
    drop(default_connection);
    drop(connection);
    drop(proxy);
    drop_database(database).await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn staged_reads_use_the_old_fence_until_the_import_publishes_the_new_mirror() {
    use type_bridge_contract::reserved::{
        IMPORT_LEGACY_MANAGED_FENCE_SCHEMA_TYPEQL, MANAGED_FENCE_SCHEMA_TYPEQL,
    };
    let (name, db) = staged_live::seeded_keyless("import_pending").await;
    let scope = format!("server-live-{name}");
    db.execute_raw(IMPORT_LEGACY_MANAGED_FENCE_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let old_control = format!(
        "insert $c isa typebridge-internal-v2-migration-control, has typebridge-internal-v2-control-scope {}, has typebridge-internal-v2-lease-fence \"1\", has typebridge-internal-v2-lease-state \"free\";",
        serde_json::to_string(&scope).unwrap()
    );
    db.execute_raw(&old_control, TxType::Write).await.unwrap();
    use type_bridge_schema_migration::{ExecutionScope, LeaseHolderId, MigrationLeaseStore};
    use type_bridge_schema_migration_typedb::{
        TypeDbExecutionBinding, TypeDbMigrationStore, VerifiedMigrationCatalog,
    };
    let old = db.derived_legacy_journal_database();
    old.create_database().await.unwrap();
    old.execute_raw(
        type_bridge_contract::reserved::IMPORT_LEGACY_JOURNAL_CONTROL_SCHEMA_TYPEQL,
        TxType::Schema,
    )
    .await
    .unwrap();
    old.execute_raw(&format!(
        "insert $o isa typebridge-internal-v2-journal-owner, has typebridge-internal-v2-journal-owner-key \"typebridge-journal-owner/v1\", has typebridge-internal-v2-journal-owner-managed-database {}, has typebridge-internal-v2-journal-owner-managed-scope {}; $c isa typebridge-internal-v2-migration-control, has typebridge-internal-v2-control-scope {}, has typebridge-internal-v2-lease-fence \"1\", has typebridge-internal-v2-lease-state \"free\", has typebridge-internal-v2-next-sequence \"1\";",
        serde_json::to_string(&name).unwrap(), serde_json::to_string(&scope).unwrap(), serde_json::to_string(&scope).unwrap(),
    ), TxType::Write).await.unwrap();
    let managed = Arc::new(db.clone());
    let journal = Arc::new(db.derived_journal_database());
    let profile = type_bridge_contract::fingerprint::SemanticProfileId::new(
        semantic_profile_id(&db.server_version().unwrap()).unwrap(),
    )
    .unwrap();
    let scope_id = type_bridge_contract::managed_scope::ManagedScopeId::new(&scope).unwrap();
    let context = type_bridge_schema::ManagedDeltaContext::new(
        scope_id.clone(),
        profile,
        type_bridge_schema_migration_typedb::execution_capability_vocabulary().unwrap(),
    );
    let binding = TypeDbExecutionBinding::new(managed, Arc::clone(&journal), context).unwrap();
    let catalog = VerifiedMigrationCatalog::new(std::iter::empty::<
        &type_bridge_schema_migration::VerifiedSchemaMigrationManifest,
    >())
    .unwrap();
    let store = TypeDbMigrationStore::new(&binding, catalog).unwrap();
    let execution_scope = ExecutionScope::new(scope_id);
    let proxy = proxy(
        &name,
        LivePolicy {
            managed_control: true,
            ..Default::default()
        },
        false,
    )
    .await;
    for phase in 0..3 {
        if phase == 1 {
            db.execute_raw(MANAGED_FENCE_SCHEMA_TYPEQL, TxType::Schema)
                .await
                .unwrap();
        } else if phase == 2 {
            let lease = store
                .acquire(&execution_scope, &LeaseHolderId::new("importer").unwrap())
                .await
                .unwrap();
            store.release(&lease).await.unwrap();
        }

        let request = request(
            &proxy,
            vec![plain_entry(&proxy, &race::stock_read(Operation::Count))],
        );
        let reply = verify(&proxy, &request, &post(&proxy, &request).await);
        assert!(reply.committed(), "phase {phase}: {:?}", reply.diagnostic());
    }
    let lease = store
        .acquire(
            &execution_scope,
            &LeaseHolderId::new("active-migrator").unwrap(),
        )
        .await
        .unwrap();
    let request = request(
        &proxy,
        vec![plain_entry(&proxy, &race::stock_read(Operation::Count))],
    );
    let reply = verify(&proxy, &request, &post(&proxy, &request).await);
    assert!(
        reply.committed(),
        "an imported database must follow the fresh-3.0 path during migrations: {:?}",
        reply.diagnostic()
    );
    store.release(&lease).await.unwrap();
    journal.delete_database().await.unwrap();
    old.delete_database().await.unwrap();
    drop_database(db).await;
}

/// Keyless put through the proxy is TypeQL put: a batch row whose pattern
/// matches two tags answers both in its place, inserts nothing and commits
/// with the rows around it. A single put of that pattern answers both too
/// and commits. Distinct rows share one staged plan, so
/// 1000 rows commit in one request; 65 equal rows each need a plan that
/// sees the previous insert and are refused before anything runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn keyless_put_over_the_proxy_answers_every_match_of_a_batch_row() {
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::schema::{DocumentId, OwnsFactId};
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_orm::plan_authority::QueryAuthority;
    use type_bridge_orm::{
        AnswerCancellation, InstalledRuntimeProjection, ProjectedAttributeValue, ProjectedBatch,
        ProjectedBatchExecutor, ProjectedBatchInvocationControl, ProjectedBatchOperation,
        ProjectedBatchResult, ProjectedBatchRow, ProjectedCreate, ProjectedCrudExecutor,
        ProxyEndpoint, ProxyQueryConnection, QueryExecutionResourceLimits, QueryTarget,
    };
    let name = staged_live::live_database::name("keyless_put_proxy");
    let database = staged_live::connect(&name).await;
    database.create_database().await.unwrap();
    database
        .execute_raw(
            "define attribute ktitle, value string; entity ktag, owns ktitle @card(0..1);",
            TxType::Schema,
        )
        .await
        .unwrap();
    database
        .execute_raw(
            "insert $a isa ktag, has ktitle \"dup\"; $b isa ktag, has ktitle \"dup\";",
            TxType::Write,
        )
        .await
        .unwrap();
    let documents = type_bridge_schema::SchemaDocumentSet::parse([(
        DocumentId::new("keyless-put-proxy.yaml").unwrap(),
        "format: typebridge.schema/v2\nattributes:\n  ktitle: { value: string }\nentities:\n  ktag:\n    owns:\n      ktitle: { card: { min: 0, max: 1 } }\n",
    )])
    .unwrap();
    let declared = type_bridge_schema::normalize_documents(&documents).unwrap();
    let profile =
        SemanticProfileId::new(semantic_profile_id(&database.server_version().unwrap()).unwrap())
            .unwrap();
    let resolved = type_bridge_schema::resolve(&declared, &profile).unwrap();
    let scope = format!("keyless-put-{name}");
    let verified = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &type_bridge_schema::ManagedDeltaContext::new(
            type_bridge_contract::managed_scope::ManagedScopeId::new(&scope).unwrap(),
            profile.clone(),
            type_bridge_schema::schema_authority_capability_vocabulary(),
        ),
    )
    .unwrap();
    let installed = InstalledRuntimeProjection::try_new(
        type_bridge_schema::project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &[ProjectionHandler::rust_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap()
    .with_schema_authority(&verified);
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let commits = Arc::clone(&policy.commits);
    let proxy = staged_live::proxy_with(&name, policy, false, declared.clone(), &scope).await;
    let port = serve(&proxy).await;
    let limits = QueryExecutionResourceLimits::default();
    let connection = ProxyQueryConnection::connect(
        &ProxyEndpoint::new(format!("http://127.0.0.1:{port}")),
        Some(proxy.advertisement.encode().unwrap()),
        Arc::new(
            QueryAuthority::from_declared_bytes(
                &type_bridge_contract::schema::encode_declared_schema(&declared).unwrap(),
                &scope,
                profile.as_str(),
            )
            .unwrap(),
        ),
        limits,
        limits,
        &AnswerCancellation::default(),
    )
    .await
    .unwrap();
    let model = TypeId::new(TypeKind::Entity, "ktag").unwrap();
    let field = OwnsFactId::new(model.clone(), AttributeId::new("ktitle").unwrap()).unwrap();
    let tag = |title: &str| {
        ProjectedCreate::try_new(
            &installed,
            model.clone(),
            vec![(
                field.clone(),
                vec![
                    ProjectedAttributeValue::try_new(
                        &installed,
                        TypeId::new(TypeKind::Attribute, "ktitle").unwrap(),
                        CanonicalValue::String(CanonicalString::new(title).unwrap()),
                    )
                    .unwrap(),
                ],
            )],
            vec![],
        )
        .unwrap()
    };
    let control =
        || ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default());
    let count = |title: &str| {
        let query = format!("match $t isa ktag, has ktitle \"{title}\"; select $t;");
        let database = &database;
        async move { row_count(database, &query).await }
    };
    let put_many = |titles: &[&str]| {
        let batch = ProjectedBatch::try_new(
            &installed,
            model.clone(),
            ProjectedBatchOperation::Put,
            titles
                .iter()
                .map(|title| ProjectedBatchRow::Create(tag(title)))
                .collect(),
        )
        .unwrap();
        let connection = &connection;
        let installed = &installed;
        async move {
            ProjectedBatchExecutor::new(installed)
                .execute_on_target_mapped(
                    QueryTarget::Proxy(connection),
                    &batch,
                    control(),
                    ProjectedBatchResult::Deleted,
                    Ok,
                )
                .await
        }
    };

    // Identical rows chain; the batch commits once.
    let ProjectedBatchResult::Things(things) = put_many(&["same", "same"]).await.unwrap() else {
        panic!("things");
    };
    assert_eq!(things.items()[0].iid(), things.items()[1].iid());
    assert_eq!(count("same").await, 1);

    // Two tags titled "dup". A batch row of that title answers both, in
    // its place, and the rows around it are put; each batch commits.
    let iids = |result: ProjectedBatchResult| {
        let ProjectedBatchResult::Things(things) = result else {
            panic!("things");
        };
        things
            .items()
            .iter()
            .map(|thing| thing.iid().to_owned())
            .collect::<Vec<_>>()
    };
    let before = commits.lock().unwrap().len();
    let leading = iids(put_many(&["dup", "lead", "trail"]).await.unwrap());
    let middle = iids(put_many(&["before", "dup", "after"]).await.unwrap());
    assert_eq!(leading.len(), 4);
    assert_eq!(middle.len(), 4);
    assert_ne!(leading[0], leading[1]);
    assert_eq!(leading[..2], middle[1..3]);
    for title in ["lead", "trail", "before", "after"] {
        assert_eq!(count(title).await, 1, "{title}");
    }
    assert_eq!(count("dup").await, 2);
    {
        let commits = commits.lock().unwrap();
        assert_eq!(commits.len(), before + 2, "{commits:?}");
        assert!(
            commits[before..].iter().all(|(committed, ..)| *committed),
            "{commits:?}"
        );
    }

    // A single put of "dup" answers the same two tags and commits.
    let crud = ProjectedCrudExecutor::new(&installed);
    let single = crud
        .single_controlled_write_batch(
            &model,
            ProjectedBatchOperation::Put,
            ProjectedBatchRow::Create(tag("dup")),
            &control(),
        )
        .unwrap();
    let before = commits.lock().unwrap().len();
    let answered = crud
        .execute_single_write_on_target(QueryTarget::Proxy(&connection), &single, control(), Ok)
        .await
        .unwrap();
    let mut single_iids = answered
        .items()
        .iter()
        .map(|thing| thing.iid().to_owned())
        .collect::<Vec<_>>();
    let mut stored = leading[..2].to_vec();
    single_iids.sort();
    stored.sort();
    assert_eq!(single_iids, stored);
    {
        let commits = commits.lock().unwrap();
        assert_eq!(commits.len(), before + 1, "{commits:?}");
        assert!(commits[before].0, "{commits:?}");
    }
    assert_eq!(count("dup").await, 2);

    // 1000 distinct rows are one staged plan: one request, one commit, 1000
    // models in call-row order.
    let rows = (0..1000)
        .map(|row| format!("wide-{row}"))
        .collect::<Vec<_>>();
    let before = commits.lock().unwrap().len();
    let ProjectedBatchResult::Things(things) =
        put_many(&rows.iter().map(String::as_str).collect::<Vec<_>>())
            .await
            .unwrap()
    else {
        panic!("things");
    };
    {
        let commits = commits.lock().unwrap();
        assert_eq!(commits.len(), before + 1, "{commits:?}");
        assert!(commits[before].0, "{commits:?}");
    }
    let titles = things
        .items()
        .iter()
        .map(|thing| match &thing.fields()[&field][0].value() {
            CanonicalValue::String(title) => title.as_str().to_owned(),
            other => panic!("{other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(titles, rows);
    let wide = "match $t isa ktag, has ktitle $v; $v like \"^wide-\"; select $t;";
    assert_eq!(row_count(&database, wide).await, 1000);

    // 65 equal rows need 65 plans, each seeing the previous insert: refused
    // when the batch is built, before the proxy runs anything.
    let before = commits.lock().unwrap().len();
    let error = put_many(&["again"; 65])
        .await
        .unwrap_err()
        .into_diagnostic(SdkProviderOperation::Write);
    assert_eq!(error.code().as_str(), "query_remote_plan_limit");
    assert_eq!(commits.lock().unwrap().len(), before);
    assert_eq!(count("again").await, 0);
    drop(proxy);
    drop_database(database).await;
}

/// Fail-then-catch: a plan naming a type the live schema lacks (the schema
/// changed out of band) runs, TypeDB refuses it, and both the direct
/// transaction and the proxy report `stale_schema`, never a pre-flight check.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB"]
async fn provider_unknown_type_is_a_stale_schema_failure_direct_and_staged() {
    use type_bridge_contract::id::{TypeId, TypeKind};
    use type_bridge_contract::query_plan::PlanBuilder;
    let (name, db) = staged_live::seeded_keyless("stale_schema").await;
    // The authority knows `doctor-report`; the live schema never defined it.
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy::default(),
        false,
        race::deletion_subtype_schema(),
        &format!("server-live-{name}"),
    )
    .await;
    let mut builder = PlanBuilder::new();
    builder.exact(TypeId::new(TypeKind::Entity, "doctor-report").unwrap());
    builder.count();
    let plan = builder
        .build(&proxy.declared, proxy.semantics.clone())
        .expect("plan valid under the caller's authority");

    let mut direct = db.transaction(TransactionOptions::default());
    let pending = direct.stage_plan(&plan).unwrap();
    let error = direct.commit().await.unwrap_err();
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().as_str(), "stale_schema");
    // The provider code stays available for diagnosis.
    assert_eq!(
        diagnostic.failure().and_then(|failure| failure.code()),
        Some("INF2")
    );
    assert!(pending.get().is_err());

    let request = request(&proxy, vec![plain_entry(&proxy, &plan)]);
    let reply = verify(&proxy, &request, &post(&proxy, &request).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "stale_schema");
    drop(proxy);
    drop_database(db).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_missing_database_refuses_reads_and_writes_on_both_routes() {
    use type_bridge_orm::session::staged::TransactionKind;

    let name = staged_live::database_name("missing");
    let db = staged_live::connect(&name).await;
    assert!(!db.database_exists().await.unwrap());
    let proxy = proxy(&name, LivePolicy::default(), true).await;
    for (kind, plan) in [
        (TransactionKind::Read, race::stock_reduce_count()),
        (TransactionKind::Write, race::drop_price()),
    ] {
        let options = TransactionOptions::default().with_kind(kind);
        for mut tx in [db.transaction(options.clone()), proxy.transaction(options)] {
            tx.stage_plan(&plan).unwrap();
            let error = tx.commit().await.expect_err("database is absent");
            assert_eq!(
                error.diagnostic().code().as_str(),
                "database_not_found",
                "{error:?}"
            );
        }
    }
    db.close().unwrap();
}

/// The shelf story, on the direct route and over the proxy: the cheapest
/// price per B-bay listing is absent for the gift card, and the shelf
/// statement (a delete after a reduce, a match on its group, a sort by the
/// reduced price and a limit) deletes the iced-tea and Paperback listings,
/// as does the same shelf written as steps (`shop::shelf_steps`, whose
/// reduce is a stage); a write from a grouped sum then restocks Coke.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn shelf_deletes_the_two_cheapest_sold_out_listings_on_both_routes() {
    use type_bridge_orm::session::staged::TransactionKind;
    let declared = shop::declared();
    // The shelf as a plan builds it, then as steps: the same listings go.
    for (proxied, as_steps) in [(false, false), (true, false), (false, true), (true, true)] {
        let name = staged_live::database_name("shelf");
        let db = staged_live::connect(&name).await;
        db.create_database().await.unwrap();
        db.execute_raw(shop::SCHEMA_TYPEQL, TxType::Schema)
            .await
            .unwrap();
        db.execute_raw(shop::SEED, TxType::Write).await.unwrap();
        let proxy = staged_live::proxy_with(
            &name,
            LivePolicy::default(),
            true,
            declared.clone(),
            &format!("server-live-{name}"),
        )
        .await;
        let route = |kind| {
            let options = TransactionOptions::default().with_kind(kind);
            if proxied {
                proxy.transaction(options)
            } else {
                db.transaction(options)
            }
        };

        let cheapest = shop::cheapest_per_listing(&declared, proxy.semantics.clone());
        let mut read = route(TransactionKind::Read);
        let answer = read.stage_plan(&cheapest).unwrap();
        read.commit().await.unwrap();
        let mut prices = answer
            .get()
            .unwrap()
            .optional_scalar_rows(&cheapest)
            .unwrap();
        prices.sort();
        assert_eq!(
            prices,
            [None, Some(12), Some(15), Some(19), Some(25)]
                .map(|price| vec![price.map(CanonicalValue::Long)]),
            "proxied: {proxied}"
        );

        // A select between the sort and the limit keeps the authored order:
        // the two cheapest items, cheapest first.
        let cheapest_two = shop::two_cheapest_items(&declared, proxy.semantics.clone());
        let mut read = route(TransactionKind::Read);
        let answer = read.stage_plan(&cheapest_two).unwrap();
        read.commit().await.unwrap();
        let text = |name: &str| {
            Some(CanonicalValue::String(
                type_bridge_contract::value::CanonicalString::new(name).unwrap(),
            ))
        };
        assert_eq!(
            answer
                .get()
                .unwrap()
                .optional_scalar_rows(&cheapest_two)
                .unwrap(),
            [
                vec![text("Paperback"), Some(CanonicalValue::Long(12))],
                vec![text("Iced tea"), Some(CanonicalValue::Long(15))],
            ],
            "proxied: {proxied}"
        );

        let shelf = if as_steps {
            shop::shelf_steps()
                .record()
                .unwrap()
                .builder
                .build(&declared, proxy.semantics.clone())
                .unwrap()
        } else {
            shop::shelf(&declared, proxy.semantics.clone())
        };
        let mut write = route(TransactionKind::Write);
        write.stage_plan(&shelf).unwrap();
        write.commit().await.unwrap();
        let listed = |store: &str, item: &str| {
            format!(
                r#"match $l isa listing, links (seller: $s, product: $i); $s has name "{store}"; $i has name "{item}"; select $l;"#
            )
        };
        for (store, item, left) in [
            ("B-bay", "Iced tea", 0),
            ("B-bay", "Paperback", 0),
            ("B-bay", "Coke", 1),
            ("B-bay", "Chips", 1),
            ("B-bay", "Gift card", 1),
            ("A-mart", "Paperback", 1),
        ] {
            assert_eq!(
                staged_live::row_count(&db, &listed(store, item)).await,
                left,
                "{store} {item}, proxied: {proxied}, as steps: {as_steps}"
            );
        }

        // B-bay restocks what is still sold out with its price total: Coke
        // gets 19; the gift card has no price, so no total, and stays at 0.
        let mut write = route(TransactionKind::Write);
        write
            .stage_plan(&shop::restock_with_total(
                &declared,
                proxy.semantics.clone(),
            ))
            .unwrap();
        write.commit().await.unwrap();
        for (item, stock) in [("Coke", 19), ("Gift card", 0), ("Chips", 3)] {
            let stocked = format!(
                r#"match $l isa listing, links (seller: $s, product: $i), has stock {stock}; $s has name "B-bay"; $i has name "{item}"; select $l;"#
            );
            assert_eq!(
                staged_live::row_count(&db, &stocked).await,
                1,
                "{item} stock {stock}, proxied: {proxied}"
            );
        }
        drop(proxy);
        drop_database(db).await;
    }
}

/// The optional update, on the direct route and over the proxy: B-bay
/// restocks each sold-out listing from its item's cheapest price in an
/// optional update (`update if { isset .. } then { .. }` on TypeDB 3.16).
/// It writes Coke, iced tea and Paperback
/// and leaves the gift card (no price) at 0; an optional update reading only
/// a literal then writes every sold-out listing, the gift card included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn optional_restock_writes_only_the_listings_with_a_price_on_both_routes() {
    use type_bridge_orm::session::staged::TransactionKind;
    let declared = shop::declared();
    for proxied in [false, true] {
        let name = staged_live::database_name("restock");
        let db = staged_live::connect(&name).await;
        db.create_database().await.unwrap();
        db.execute_raw(shop::SCHEMA_TYPEQL, TxType::Schema)
            .await
            .unwrap();
        db.execute_raw(shop::SEED, TxType::Write).await.unwrap();
        let proxy = staged_live::proxy_with(
            &name,
            LivePolicy::default(),
            true,
            declared.clone(),
            &format!("server-live-{name}"),
        )
        .await;
        let options = TransactionOptions::default().with_kind(TransactionKind::Write);
        let write = |plan: QueryPlan| {
            let mut tx = if proxied {
                proxy.transaction(options.clone())
            } else {
                db.transaction(options.clone())
            };
            tx.stage_plan(&plan).unwrap();
            tx
        };
        let stocks = || async {
            let mut stocks = Vec::new();
            for (item, stock) in [
                ("Coke", 19),
                ("Iced tea", 15),
                ("Paperback", 12),
                ("Gift card", 0),
                ("Gift card", 5),
                ("Chips", 3),
            ] {
                let stocked = format!(
                    r#"match $l isa listing, links (seller: $s, product: $i), has stock {stock}; $s has name "B-bay"; $i has name "{item}"; select $l;"#
                );
                if staged_live::row_count(&db, &stocked).await == 1 {
                    stocks.push((item, stock));
                }
            }
            stocks
        };

        write(shop::restock_with_cheapest(
            &declared,
            proxy.semantics.clone(),
        ))
        .commit()
        .await
        .unwrap();
        assert_eq!(
            stocks().await,
            [
                ("Coke", 19),
                ("Iced tea", 15),
                ("Paperback", 12),
                ("Gift card", 0),
                ("Chips", 3)
            ],
            "proxied: {proxied}"
        );

        write(shop::restock_every_listing(
            &declared,
            proxy.semantics.clone(),
        ))
        .commit()
        .await
        .unwrap();
        assert_eq!(
            stocks().await,
            [
                ("Coke", 19),
                ("Iced tea", 15),
                ("Paperback", 12),
                ("Gift card", 5),
                ("Chips", 3)
            ],
            "proxied: {proxied}"
        );
        drop(proxy);
        drop_database(db).await;
    }
}

/// The managed scope a projection's own plan authority carries.
const STEP_SCOPE: &str = "typebridge-projection-plan-authority";

/// The purchase models' registry (the race schema the seeded databases
/// define, keyed by account-id and item-id), and the schema its plans
/// validate under.
fn step_registry() -> (
    Arc<type_bridge_orm::_registry::DescriptorRegistry>,
    type_bridge_contract::schema::DeclaredSchema,
) {
    let (installed, declared) = step_projection();
    (installed.manager_registry().unwrap(), declared)
}

/// The purchase schema's installed projection, for positional step rows.
fn step_projection() -> (
    type_bridge_orm::InstalledRuntimeProjection,
    type_bridge_contract::schema::DeclaredSchema,
) {
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::schema::DocumentId;
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("purchase.yaml").unwrap(),
        purchase_plan::keyed_source().as_str(),
    )])
    .unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let resolved = resolve(
        &declared,
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let projection = project(
        &resolved,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &[ProjectionHandler::python_v1()],
        &[],
    )
    .unwrap();
    (
        type_bridge_orm::InstalledRuntimeProjection::try_new(projection).unwrap(),
        declared,
    )
}

/// The design's purchase as three steps: take the item, charge the buyer,
/// record the purchase. Its last step answers the purchases it wrote.
fn step_purchase(
    registry: &Arc<type_bridge_orm::_registry::DescriptorRegistry>,
    order: &str,
) -> type_bridge_orm::step_program::StepProgram {
    let (steps, _, _) = purchase_steps(order);
    type_bridge_orm::step_program::StepProgram::new(
        Arc::clone(registry),
        type_bridge_contract::query_steps::plan(&steps)
            .record()
            .unwrap(),
    )
    .unwrap()
}

/// The purchase's three steps, with its item and buyer.
fn purchase_steps(
    order: &str,
) -> (
    Vec<type_bridge_contract::query_steps::Step>,
    type_bridge_contract::query_steps::Thing,
    type_bridge_contract::query_steps::Thing,
) {
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::ArithOp;
    use type_bridge_contract::query_steps::{Thing, Value, insert};
    use type_bridge_contract::schema::OwnsFactId;
    let attribute = |name| AttributeId::new(name).unwrap();
    let entity = |name| TypeId::new(TypeKind::Entity, name).unwrap();
    let purchase = TypeId::new(TypeKind::Relation, "purchase").unwrap();
    let owns = |owner: &TypeId, name| OwnsFactId::new(owner.clone(), attribute(name)).unwrap();
    let string = |value: &str| Value::literal(text(value).unwrap());
    let long = |value| Value::literal(CanonicalValue::Long(value));
    let item = Thing::get(entity("item"), attribute("item-id"), string("I1"));
    let item = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let buyer = Thing::get(entity("account"), attribute("account-id"), string("A1"));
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
        purchase.clone(),
        vec![(owns(&purchase, "order-id"), string(order))],
        vec![
            (RoleId::new("purchase", "buyer").unwrap(), buyer.clone()),
            (RoleId::new("purchase", "item").unwrap(), item.clone()),
        ],
    );
    (vec![take, charge, record], item, buyer)
}

/// The statements an explanation lists, in order.
fn explained_statements(
    explanation: &type_bridge_orm::execution_program::ExecutionProgramExplanation,
) -> Vec<String> {
    let json: serde_json::Value =
        serde_json::from_slice(&explanation.canonical_bytes().unwrap()).unwrap();
    json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|step| step["plan"]["statements"].as_array().unwrap().clone())
        .map(|statement| statement.as_str().unwrap().to_owned())
        .collect()
}

/// The rows a committed purchase answered.
fn purchased(outcome: type_bridge_orm::step_program::StepOutcome) -> usize {
    match outcome {
        type_bridge_orm::step_program::StepOutcome::Models(models) => models.row_count(),
        other => panic!("the purchase answers models, not {other:?}"),
    }
}

/// The purchase written as steps explains without a connection, traces the
/// same program when staged, executes exactly the explained statements,
/// and answers alike directly, in a borrowed transaction and over the
/// proxy: the first purchase buys, the second finds no stock.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_purchase_explains_traces_and_runs_alike_on_every_target() {
    use tracing::instrument::WithSubscriber;
    use type_bridge_orm::QueryExecutionResourceLimits;
    if !staged_live::given_rows_supported(
        "step_purchase_explains_traces_and_runs_alike_on_every_target",
    )
    .await
    {
        return;
    }
    let (registry, declared) = step_registry();
    let first = step_purchase(&registry, "O1");
    let second = step_purchase(&registry, "O2");
    let explanation = first.explain().expect("explained without a connection");
    let statements = explained_statements(&explanation);
    assert_eq!(
        statements.len(),
        1,
        "one write with its model fetch: {statements:?}"
    );

    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    // Every level, so the TRACE program event reaches the listener.
    let listener: type_bridge_orm::debug::DebugListener = Arc::new(move |event| {
        if matches!(
            event.name.as_str(),
            "type_bridge.plan.program" | "type_bridge.io.provider.statement"
        ) {
            let field = if event.name == "type_bridge.plan.program" {
                "program"
            } else {
                "statement"
            };
            captured.lock().unwrap().push((
                event.name.clone(),
                event.fields[field].as_str().unwrap().to_owned(),
            ));
        }
    });
    let dispatch = type_bridge_orm::debug::scoped(tracing_subscriber::layer::SubscriberExt::with(
        tracing_subscriber::registry(),
        type_bridge_orm::debug::DebugLayer(listener),
    ));
    let traced = |name: &str| {
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|(event, _)| event == name)
            .map(|(_, value)| value.clone())
            .collect::<Vec<_>>()
    };
    let program = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();

    // Direct: the database runs the statement in its own transaction.
    let (_, direct) = seeded("step-direct").await;
    let outcome = direct
        .write_step(&first, QueryExecutionResourceLimits::default())
        .with_subscriber(dispatch.clone())
        .await
        .expect("direct purchase");
    assert_eq!(purchased(outcome), 1);
    assert_eq!(
        traced("type_bridge.plan.program"),
        std::slice::from_ref(&program)
    );
    assert_eq!(traced("type_bridge.io.provider.statement"), statements);
    let again = direct
        .write_step(&second, QueryExecutionResourceLimits::default())
        .await
        .expect("second direct purchase");
    assert_eq!(purchased(again), 0);
    events.lock().unwrap().clear();

    // Borrowed: the caller's transaction stages it beside other work.
    let (_, borrowed) = seeded("step-borrowed").await;
    let mut tx = borrowed.transaction(TransactionOptions::default());
    let staged = tracing::dispatcher::with_default(&dispatch, || {
        first.stage(&mut tx, QueryExecutionResourceLimits::default())
    })
    .expect("staged");
    let unsold = second
        .stage(&mut tx, QueryExecutionResourceLimits::default())
        .expect("staged");
    tx.commit()
        .with_subscriber(dispatch.clone())
        .await
        .expect("borrowed commit");
    assert_eq!(purchased(staged.outcome().expect("answer")), 1);
    assert_eq!(purchased(unsold.outcome().expect("answer")), 0);
    assert_eq!(
        traced("type_bridge.plan.program"),
        std::slice::from_ref(&program)
    );
    assert_eq!(
        traced("type_bridge.io.provider.statement")[..1],
        statements[..]
    );
    events.lock().unwrap().clear();

    // Proxy: the same program in one signed exchange.
    let (name, proxied) = seeded("step-proxy").await;
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = staged_live::proxy_with(&name, policy, false, declared.clone(), STEP_SCOPE).await;
    let (mut remote, sent) = sdk_transaction(&proxy, false);
    let staged = tracing::dispatcher::with_default(&dispatch, || {
        first.stage(&mut remote, QueryExecutionResourceLimits::default())
    })
    .expect("staged over the proxy");
    let unsold = second
        .stage(&mut remote, QueryExecutionResourceLimits::default())
        .expect("staged over the proxy");
    remote.commit().await.expect("proxy commit");
    assert_eq!(sent.load(Ordering::SeqCst), 1);
    assert_eq!(purchased(staged.outcome().expect("answer")), 1);
    assert_eq!(purchased(unsold.outcome().expect("answer")), 0);
    assert_eq!(traced("type_bridge.plan.program"), [program]);

    let after = state(&direct).await;
    assert_eq!(after, (1, 1, 1, 1));
    assert_eq!(state(&borrowed).await, after);
    assert_eq!(state(&proxied).await, after);
    drop(proxy);
    drop_database(direct).await;
    drop_database(borrowed).await;
    drop_database(proxied).await;
}

/// Each canonical answer spends the same transaction budget, including across bulk shapes.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn step_signed_reply_bytes_are_checked_before_commit() {
    use futures::FutureExt;
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::query_steps::{Thing, Value};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::session::backend::BoundedAnswerLimits;
    use type_bridge_orm::step_program::StepProgram;

    let (registry, declared) = step_registry();
    let item = TypeId::new(TypeKind::Entity, "item").unwrap();
    let field = OwnsFactId::new(item.clone(), AttributeId::new("stock").unwrap()).unwrap();
    let step = Thing::exact(item)
        .set(vec![(field, Value::literal(CanonicalValue::Long(7)))])
        .count();
    let program = StepProgram::new(registry, step.record().unwrap()).unwrap();
    // A single matched count of one and the SDK's 32-character nonce sign to 678 bytes.
    let bytes = 678;
    for remote in [false, true] {
        let (name, db) = seeded("signed_bytes").await;
        let result = std::panic::AssertUnwindSafe(async {
            let proxy = staged_live::proxy_with(
                &name,
                LivePolicy {
                    vouch: true,
                    ..Default::default()
                },
                false,
                declared.clone(),
                STEP_SCOPE,
            )
            .await;
            for cap in [bytes - 1, bytes] {
                let options =
                    TransactionOptions::default().with_answer_limits(BoundedAnswerLimits {
                        max_bytes: cap,
                        ..Default::default()
                    });
                let mut tx = if remote {
                    proxy.transaction(options)
                } else {
                    db.transaction(options)
                };
                let pending = tx.stage_plan(&program.plans()[0]).unwrap();
                let result = tx.commit().await;
                if cap < bytes {
                    assert_eq!(
                        result.unwrap_err().diagnostic().code().as_str(),
                        "response_byte_limit"
                    );
                    assert_eq!(
                        row_count(&db, "match $i isa item, has stock 7; select $i;").await,
                        0
                    );
                } else {
                    result.unwrap();
                    assert_eq!(
                        pending
                            .get()
                            .unwrap()
                            .to_staged(&program.plans()[0])
                            .unwrap(),
                        StagedAnswer::Matched { value: 1 }
                    );
                    assert_eq!(
                        row_count(&db, "match $i isa item, has stock 7; select $i;").await,
                        1
                    );
                }
            }
        })
        .catch_unwind()
        .await;
        drop_database(db).await;
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_transaction_item_budget_rolls_back_the_whole_stack() {
    use futures::FutureExt;
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::query_plan::Reducer;
    use type_bridge_contract::query_steps::{Thing, Value, insert, insert_many, put_many};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::session::backend::BoundedAnswerLimits;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};

    let (registry, declared) = step_registry();
    let entity = |name| TypeId::new(TypeKind::Entity, name).unwrap();
    let field =
        |owner, name| OwnsFactId::new(entity(owner), AttributeId::new(name).unwrap()).unwrap();
    let number = |n| Value::literal(CanonicalValue::Long(n));
    let item = entity("item");
    let row = |i, price| {
        let mut fields = vec![
            (
                field("item", "item-id"),
                Value::literal(text(&format!("N{i}")).unwrap()),
            ),
            (field("item", "stock"), number(7)),
        ];
        if price {
            fields.push((field("item", "price"), number(10)));
        }
        fields
    };
    let bulk = |start, count, split| {
        (start..start + count)
            .map(|i| row(i, split && i % 2 == 0).into())
            .collect()
    };
    let two_inserts = || {
        [0, 3]
            .map(|start| insert_many(item.clone(), bulk(start, 3, false)))
            .to_vec()
    };
    let sets = || {
        [("item", "stock"), ("account", "balance")].map(|(owner, name)| {
            Thing::exact(entity(owner)).set(vec![(field(owner, name), number(7))])
        })
    };
    let one_shape = vec![insert_many(item.clone(), bulk(0, 6, false))];
    let two_shapes = vec![insert_many(item.clone(), bulk(0, 6, true))];
    let put = vec![put_many(item.clone(), bulk(0, 6, true))];
    let singles = (0..6)
        .map(|i| insert(item.clone(), row(i, false), vec![]).0)
        .collect();
    let counts = || sets().map(|step| step.count()).to_vec();
    let items = Thing::exact(item.clone());
    let sum = || {
        vec![(
            Reducer::Sum,
            Some(items.field(AttributeId::new("stock").unwrap())),
        )]
    };
    let missing = Thing::get(
        item.clone(),
        AttributeId::new("item-id").unwrap(),
        Value::literal(text("missing").unwrap()),
    );
    // None for last_cap exercises stage_plan with only transaction options.
    // Successful entries list their positional model counts and stored (items, accounts).
    for (label, steps, tx_cap, last_cap, success) in [
        ("zero count", vec![items.step().count()], 0, Some(1), None),
        (
            "zero reduce",
            vec![items.step().reduce(vec![], sum())],
            0,
            Some(1),
            None,
        ),
        (
            "zero grouped reduce",
            vec![items.step().reduce(
                vec![items.field(AttributeId::new("item-id").unwrap())],
                sum(),
            )],
            0,
            Some(1),
            None,
        ),
        (
            "zero write count",
            vec![sets()[0].count()],
            0,
            Some(1),
            None,
        ),
        ("zero empty read", vec![missing.step()], 0, Some(1), None),
        ("one shape", one_shape, 3, Some(3), None),
        ("two shape insert", two_shapes.clone(), 3, Some(3), None),
        ("tight transaction", two_shapes.clone(), 3, Some(6), None),
        ("tight bulk group", two_shapes.clone(), 6, Some(3), None),
        (
            "exactly six bulk rows",
            two_shapes,
            6,
            Some(6),
            Some((vec![6], (6, 0))),
        ),
        ("two shape put", put, 3, Some(3), None),
        ("two inserts", two_inserts(), 3, Some(6), None),
        ("tight later group", two_inserts(), 6, Some(3), None),
        (
            "exactly six",
            two_inserts(),
            6,
            Some(6),
            Some((vec![3, 3], (6, 0))),
        ),
        ("six singles", singles, 3, Some(3), None),
        ("two sets", sets().to_vec(), 3, Some(3), None),
        ("value step cap", counts(), 2, Some(1), None),
        ("plain plan cap", counts(), 1, None, None),
    ] {
        for remote in [false, true] {
            let (name, db) = seeded("step-item-budget").await;
            let result = std::panic::AssertUnwindSafe(async {
                seed(&db, "I2", "A2").await;
                seed(&db, "I3", "A3").await;
                let options =
                    TransactionOptions::default().with_answer_limits(BoundedAnswerLimits {
                        max_items: tx_cap,
                        ..Default::default()
                    });
                let mut tx = if remote {
                    staged_live::proxy_with(
                        &name,
                        LivePolicy {
                            vouch: true,
                            ..Default::default()
                        },
                        false,
                        declared.clone(),
                        STEP_SCOPE,
                    )
                    .await
                    .transaction(options)
                } else {
                    db.transaction(options)
                };
                let mut pending = Vec::new();
                for (index, step) in steps.iter().enumerate() {
                    let program =
                        StepProgram::new(registry.clone(), step.record().unwrap()).unwrap();
                    if let Some(cap) = last_cap {
                        let items = if index + 1 == steps.len() { cap } else { 6 };
                        let limits = QueryExecutionResourceLimits {
                            items,
                            ..Default::default()
                        };
                        pending.push(program.stage(&mut tx, limits).unwrap());
                    } else {
                        tx.stage_plan(&program.plans()[0]).unwrap();
                    }
                }
                let result = tx.commit().await;
                let state = (
                    row_count(&db, "match $i isa item, has stock 7; select $i;").await,
                    row_count(&db, "match $a isa account, has balance 7; select $a;").await,
                );
                let stored = success.as_ref().map_or((0, 0), |(_, stored)| *stored);
                assert_eq!(state, stored, "{label}, remote={remote}, {result:?}");
                if let Some((expected, _)) = &success {
                    result.unwrap();
                    let answers: Vec<_> = pending
                        .iter()
                        .map(|handle| match handle.outcome().unwrap() {
                            StepOutcome::Models(models) => models.row_count(),
                            other => panic!("unexpected answer {other:?}"),
                        })
                        .collect();
                    assert_eq!(&answers, expected, "{label}, remote={remote}");
                } else {
                    assert_eq!(
                        result.unwrap_err().diagnostic().code().as_str(),
                        if tx_cap == 0 {
                            "query_remote_limits"
                        } else {
                            "processed_item_limit"
                        },
                        "{label}, remote={remote}"
                    );
                    assert!(pending.iter().all(|handle| handle.outcome().is_err()));
                }
            })
            .catch_unwind()
            .await;
            drop_database(db).await;
            if let Err(error) = result {
                std::panic::resume_unwind(error);
            }
        }
    }
}

/// Models over the answer limit refuse the statement before it commits:
/// directly and in a borrowed transaction the proof runs before the
/// provider commit, and over the proxy inside the atomic reply. Nothing is
/// written on any target.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_models_over_the_answer_limit_are_refused_before_commit() {
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::StepError;
    if !staged_live::given_rows_supported(
        "step_models_over_the_answer_limit_are_refused_before_commit",
    )
    .await
    {
        return;
    }
    let (registry, declared) = step_registry();
    let purchase = step_purchase(&registry, "O1");
    // The purchase's model names two role players; the limit allows one.
    let tight = || QueryExecutionResourceLimits {
        role_players: 1,
        ..QueryExecutionResourceLimits::default()
    };
    let unchanged = (0, 0, 0, 1);

    let (_, direct) = seeded("step-limit-direct").await;
    let code = match direct.write_step(&purchase, tight()).await {
        Err(StepError::Commit(error)) => error.diagnostic().code().as_str().to_owned(),
        other => panic!("expected a refused commit, got {other:?}"),
    };
    assert_eq!(state(&direct).await, unchanged);

    let (_, borrowed) = seeded("step-limit-borrowed").await;
    let mut tx = borrowed.transaction(TransactionOptions::default());
    let staged = purchase.stage(&mut tx, tight()).expect("staged");
    let error = tx.commit().await.expect_err("refused before commit");
    assert_eq!(error.diagnostic().code().as_str(), code);
    assert!(staged.outcome().is_err());
    assert_eq!(state(&borrowed).await, unchanged);

    let (name, proxied) = seeded("step-limit-proxy").await;
    let policy = LivePolicy {
        vouch: true,
        ..LivePolicy::default()
    };
    let proxy = staged_live::proxy_with(&name, policy, false, declared, STEP_SCOPE).await;
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let staged = purchase.stage(&mut remote, tight()).expect("staged");
    let error = remote.commit().await.expect_err("refused in the reply");
    assert_eq!(error.diagnostic().code().as_str(), code, "{error:?}");
    assert!(staged.outcome().is_err());
    assert_eq!(state(&proxied).await, unchanged);
    eprintln!("refused with {code}");
    drop(proxy);
    drop_database(direct).await;
    drop_database(borrowed).await;
    drop_database(proxied).await;
}

/// A write whose result is exactly one model is refused before it commits
/// when it matches two: directly and in a borrowed transaction the model
/// proof runs before the provider commits, so neither item is changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_write_of_one_model_matching_two_is_refused_before_commit() {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::query_steps::{Thing, Value};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepError, StepProgram};
    if !staged_live::given_rows_supported(
        "step_write_of_one_model_matching_two_is_refused_before_commit",
    )
    .await
    {
        return;
    }
    let (registry, _) = step_registry();
    let item = TypeId::new(TypeKind::Entity, "item").unwrap();
    let restock = Thing::exact(item.clone())
        .set(vec![(
            OwnsFactId::new(item, AttributeId::new("stock").unwrap()).unwrap(),
            Value::literal(CanonicalValue::Long(5)),
        )])
        .one();
    let program = StepProgram::new(Arc::clone(&registry), restock.record().unwrap()).unwrap();
    let restocked = "match $i isa item, has stock 5; select $i;";
    for borrowed in [false, true] {
        let (_, db) = seeded(if borrowed {
            "step-one-borrowed"
        } else {
            "step-one-direct"
        })
        .await;
        seed(&db, "I2", "A2").await;
        let error = if borrowed {
            let mut tx = db.transaction(TransactionOptions::default());
            let staged = program
                .stage(&mut tx, QueryExecutionResourceLimits::default())
                .expect("staged");
            let error = tx.commit().await.expect_err("refused before commit");
            assert!(staged.outcome().is_err());
            error.diagnostic().code().as_str().to_owned()
        } else {
            match db
                .write_step(&program, QueryExecutionResourceLimits::default())
                .await
            {
                Err(StepError::Commit(error)) => error.diagnostic().code().as_str().to_owned(),
                other => panic!("expected a refused commit, got {other:?}"),
            }
        };
        assert_eq!(error, "query_model_exactly_one");
        assert_eq!(row_count(&db, restocked).await, 0, "borrowed={borrowed}");
        drop_database(db).await;
    }
}

/// A read with a collected column answers each account once with its
/// purchases, and an account without one with none: its window counts
/// accounts, not purchases, alike directly, in a borrowed transaction and
/// over the proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_collected_purchases_window_their_accounts_on_every_target() {
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::OrderDirection;
    use type_bridge_contract::query_steps::{Column, Thing, Value, select};
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepError, StepOutcome, StepProgram};
    if !staged_live::given_rows_supported(
        "step_collected_purchases_window_their_accounts_on_every_target",
    )
    .await
    {
        return;
    }
    let (installed, declared) = step_projection();
    let registry = installed.manager_registry().unwrap();
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let purchase = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let purchase =
        purchase.and(purchase.links(RoleId::new("purchase", "buyer").unwrap(), &account));
    // The purchases other than order O1, a thing of its own: a literal in
    // the members' match.
    let not_first = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let not_first = not_first
        .and(not_first.links(RoleId::new("purchase", "buyer").unwrap(), &account))
        .and(
            not_first
                .field(AttributeId::new("order-id").unwrap())
                .compare(
                    ValueComparator::NotEqual,
                    &Value::literal(text("O1").unwrap()),
                ),
        );
    let read_of = |purchase: &Thing, limit: u64| {
        let read = select(vec![
            Column::Model(account.clone()),
            Column::Collect(purchase.clone()),
        ])
        .sort(vec![(
            account.field(AttributeId::new("account-id").unwrap()),
            OrderDirection::Ascending,
        )])
        .limit(limit);
        StepProgram::new(Arc::clone(&registry), read.record().unwrap()).unwrap()
    };
    let read = |limit: u64| read_of(&purchase, limit);
    // Two collected columns, each joining the row's account.
    let both = StepProgram::new(
        Arc::clone(&registry),
        select(vec![
            Column::Model(account.clone()),
            Column::Collect(purchase.clone()),
            Column::Collect(not_first.clone()),
        ])
        .sort(vec![(
            account.field(AttributeId::new("account-id").unwrap()),
            OrderDirection::Ascending,
        )])
        .limit(3)
        .record()
        .unwrap(),
    )
    .unwrap();
    let check_columns = |outcome, origin| {
        use type_bridge_orm::step_rows::{RowModels, step_rows};
        let answer = step_rows(
            &both,
            &outcome,
            Some(RowModels {
                installed: &installed,
                registry: &registry,
                origin,
            }),
        )
        .unwrap();
        let rows = answer["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for (row, (account, all, filtered)) in rows.iter().zip([
            ("A1", &["O1", "O2", "O3"][..], &["O2", "O3"][..]),
            ("A2", &["O4", "O5"][..], &["O4", "O5"][..]),
            ("A3", &[][..], &[][..]),
        ]) {
            assert_eq!(row[0][3], account);
            for (column, expected) in [(1, all), (2, filtered)] {
                let members = row[column].as_array().unwrap();
                let iids = members.iter().map(|m| m[1].as_str().unwrap());
                assert!(
                    iids.is_sorted_by(|a, b| a < b),
                    "members in distinct IID order"
                );
                let mut orders: Vec<_> = members.iter().map(|m| m[3].as_str().unwrap()).collect();
                orders.sort_unstable();
                assert_eq!(orders, expected);
            }
        }
    };
    // Each row's members, in row order.
    let members = |outcome: StepOutcome| match outcome {
        StepOutcome::Models(models) => {
            let collected = &models.collections()[0];
            (0..models.row_count())
                .map(|row| collected.members(row).len())
                .collect::<Vec<_>>()
        }
        other => panic!("rows of models, not {other:?}"),
    };
    let purchases = r#"match $a1 isa account, has account-id "A1"; $a2 isa account, has account-id "A2";
        $i isa item, has item-id "I1";
        insert (buyer: $a1, item: $i) isa purchase, has order-id "O1";
        (buyer: $a1, item: $i) isa purchase, has order-id "O2";
        (buyer: $a1, item: $i) isa purchase, has order-id "O3";
        (buyer: $a2, item: $i) isa purchase, has order-id "O4";
        (buyer: $a2, item: $i) isa purchase, has order-id "O5";"#;
    let (_, direct) = seeded("step-collect-direct").await;
    let (_, borrowed) = seeded("step-collect-borrowed").await;
    let (name, proxied) = seeded("step-collect-proxy").await;
    for db in [&direct, &borrowed, &proxied] {
        db.execute_raw(
            r#"insert $a2 isa account, has account-id "A2", has balance 10;
               $a3 isa account, has account-id "A3", has balance 10;"#,
            TxType::Write,
        )
        .await
        .expect("accounts");
        db.execute_raw(purchases, TxType::Write)
            .await
            .expect("purchases");
    }
    let limits = QueryExecutionResourceLimits::default;
    for (program, expected) in [
        (read(2), vec![3, 2]),
        (read(3), vec![3, 2, 0]),
        (read(1), vec![3]),
        (read_of(&not_first, 3), vec![2, 2, 0]),
    ] {
        let limit = expected.len();
        let outcome = direct.read_step(&program, limits()).await.expect("direct");
        assert_eq!(members(outcome), expected, "direct limit {limit}");
        let mut tx = borrowed.transaction(TransactionOptions::default());
        let staged = program.stage(&mut tx, limits()).expect("staged");
        tx.commit().await.expect("borrowed commit");
        assert_eq!(
            members(staged.outcome().expect("answer")),
            expected,
            "borrowed limit {limit}"
        );
    }
    check_columns(
        direct.read_step(&both, limits()).await.expect("direct"),
        type_bridge_orm::ProjectedQueryOrigin::for_database(&direct),
    );
    let mut tx = borrowed.transaction(TransactionOptions::default());
    let staged = both.stage(&mut tx, limits()).expect("staged");
    tx.commit().await.expect("borrowed commit");
    check_columns(
        staged.outcome().expect("answer"),
        type_bridge_orm::ProjectedQueryOrigin::for_database(&borrowed),
    );
    // The answer meter bounds the members: every cell counts.
    let budget = QueryExecutionResourceLimits {
        collection_members: 5,
        ..QueryExecutionResourceLimits::default()
    };
    match direct.read_step(&read(3), budget).await {
        Err(StepError::Commit(error)) => {
            assert_eq!(
                error.diagnostic().code().as_str(),
                "collected_concept_limit"
            )
        }
        other => panic!("expected the collection budget, got {other:?}"),
    }
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    for (program, expected) in [
        (read(2), vec![3, 2]),
        (read(3), vec![3, 2, 0]),
        (read_of(&not_first, 3), vec![2, 2, 0]),
    ] {
        let limit = expected.len();
        let (mut remote, _) = sdk_transaction(&proxy, false);
        let staged = program
            .stage(&mut remote, limits())
            .expect("staged over the proxy");
        remote.commit().await.expect("proxy commit");
        let outcome = staged.outcome().expect("answer");
        assert_eq!(members(outcome), expected, "proxy limit {limit}");
    }
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let staged = both
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    remote.commit().await.expect("proxy commit");
    check_columns(
        staged.outcome().expect("answer"),
        type_bridge_orm::ProjectedQueryOrigin::remote_unbound(),
    );
    drop(proxy);
    drop_database(direct).await;
    drop_database(borrowed).await;
    drop_database(proxied).await;
}

/// Over the proxy a write whose result is exactly one model is refused
/// before the server commits when it matches two, as directly: the staged
/// entry carries its row range. `first` updates every match and answers
/// one model, and `one` over one item commits, on both targets.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_write_row_ranges_hold_over_the_proxy_before_commit() {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::query_steps::{Step, Thing, Value};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepError, StepOutcome, StepProgram};
    if !staged_live::given_rows_supported("step_write_row_ranges_hold_over_the_proxy_before_commit")
        .await
    {
        return;
    }
    let (registry, declared) = step_registry();
    let item = TypeId::new(TypeKind::Entity, "item").unwrap();
    let restock = |stock: i64| {
        Thing::exact(item.clone()).set(vec![(
            OwnsFactId::new(item.clone(), AttributeId::new("stock").unwrap()).unwrap(),
            Value::literal(CanonicalValue::Long(stock)),
        )])
    };
    let program =
        |step: Step| StepProgram::new(Arc::clone(&registry), step.record().unwrap()).unwrap();
    let models = |outcome: StepOutcome| match outcome {
        StepOutcome::Models(models) => models.row_count(),
        other => panic!("models, not {other:?}"),
    };
    let limits = QueryExecutionResourceLimits::default;
    let stocked = |stock: i64| format!("match $i isa item, has stock {stock}; select $i;");
    let (name, proxied) = seeded("step-ranges-proxy").await;
    let (_, direct) = seeded("step-ranges-direct").await;
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    // `one` over two items: refused, and neither item changes.
    seed(&proxied, "I2", "A2").await;
    seed(&direct, "I2", "A2").await;
    let one = program(restock(5).one());
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let staged = one
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    let error = remote.commit().await.expect_err("refused before commit");
    assert_eq!(
        error.diagnostic().code().as_str(),
        "query_model_exactly_one"
    );
    assert!(staged.outcome().is_err());
    assert_eq!(row_count(&proxied, &stocked(5)).await, 0);
    match direct.write_step(&one, limits()).await {
        Err(StepError::Commit(error)) => {
            assert_eq!(
                error.diagnostic().code().as_str(),
                "query_model_exactly_one"
            )
        }
        other => panic!("expected a refused commit, got {other:?}"),
    }
    assert_eq!(row_count(&direct, &stocked(5)).await, 0);
    // `first` over two items: both change, one model answers.
    let first = program(restock(7).first());
    let router = proxy.router.clone();
    let mut remote = type_bridge_orm::session::staged::Transaction::over_proxy(
        proxy.declared.clone(),
        &proxy.advertisement.encode().unwrap(),
        Arc::new(move |body| {
            let wire: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                wire["plans"][0]["answer_rows"],
                serde_json::json!({"min":0,"max":1})
            );
            let router = router.clone();
            Box::pin(async move { Ok(call(&router, "POST", "/v3/staged", body).await) })
        }),
        Default::default(),
    )
    .unwrap();
    let staged = first
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    remote.commit().await.expect("proxy commit");
    assert_eq!(models(staged.outcome().expect("answer")), 1);
    assert_eq!(row_count(&proxied, &stocked(7)).await, 2);
    let outcome = direct.write_step(&first, limits()).await.expect("direct");
    assert_eq!(models(outcome), 1);
    assert_eq!(row_count(&direct, &stocked(7)).await, 2);
    // `one` over one item commits.
    let single = Thing::get(
        item.clone(),
        AttributeId::new("item-id").unwrap(),
        Value::literal(text("I2").unwrap()),
    );
    let single = program(
        single
            .set(vec![(
                OwnsFactId::new(item.clone(), AttributeId::new("stock").unwrap()).unwrap(),
                Value::literal(CanonicalValue::Long(9)),
            )])
            .one(),
    );
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let staged = single
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    remote.commit().await.expect("proxy commit");
    assert_eq!(models(staged.outcome().expect("answer")), 1);
    assert_eq!(row_count(&proxied, &stocked(9)).await, 1);
    let outcome = direct.write_step(&single, limits()).await.expect("direct");
    assert_eq!(models(outcome), 1);
    assert_eq!(row_count(&direct, &stocked(9)).await, 1);
    drop(proxy);
    drop_database(proxied).await;
    drop_database(direct).await;
}

/// A write runs once per row of its match: over the cross of two accounts
/// and one item, the purchase is inserted for each pair.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_writes_run_once_per_row() {
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::query_steps::{Thing, Value, cross, insert, plan};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::step_program::StepProgram;
    if !staged_live::given_rows_supported("step_writes_run_once_per_row").await {
        return;
    }
    let (registry, _) = step_registry();
    let entity = |label| TypeId::new(TypeKind::Entity, label).unwrap();
    let purchase = TypeId::new(TypeKind::Relation, "purchase").unwrap();
    let role = |label| RoleId::new("purchase", label).unwrap();
    let owns =
        |owner: TypeId, name| OwnsFactId::new(owner, AttributeId::new(name).unwrap()).unwrap();
    let account = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let order = |id: &str, players: Vec<(RoleId, Thing)>| {
        insert(
            purchase.clone(),
            vec![(
                owns(purchase.clone(), "order-id"),
                Value::literal(text(id).unwrap()),
            )],
            players,
        )
    };

    // One purchase per row: two accounts and one item.
    let (_, db) = seeded("step-write-tuples").await;
    db.execute_raw(
        r#"insert $a2 isa account, has account-id "A2", has balance 10;"#,
        TxType::Write,
    )
    .await
    .expect("second account");
    let (both, _) = order(
        "P1",
        vec![
            (role("buyer"), account.clone()),
            (role("item"), item.clone()),
        ],
    );
    let program = StepProgram::new(
        Arc::clone(&registry),
        plan(&[cross(&account, &item), both])
            .count()
            .record()
            .unwrap(),
    )
    .unwrap();
    db.write_step(
        &program,
        type_bridge_orm::QueryExecutionResourceLimits::default(),
    )
    .await
    .expect("purchases");
    assert_eq!(
        row_count(
            &db,
            r#"match $p isa purchase, has order-id "P1"; select $p;"#
        )
        .await,
        2
    );
    drop_database(db).await;
}

/// A program runs in a transaction context its caller owns and commits,
/// as a migration callback's: the purchase joins the caller's transaction,
/// a read there sees it before the commit, and the caller's rollback
/// leaves nothing. A read context refuses the write, and rows need a
/// staged transaction.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_programs_execute_in_the_callers_transaction_context() {
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::query_steps::{Column, Thing, Value, insert_many, select};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    use type_bridge_orm::{
        AnswerCancellation, QueryExecutionDeadline, QueryExecutionResourceLimits,
    };
    if !staged_live::given_rows_supported(
        "step_programs_execute_in_the_callers_transaction_context",
    )
    .await
    {
        return;
    }
    let (registry, _) = step_registry();
    let purchase = step_purchase(&registry, "O1");
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let bought = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let bought = bought.and(bought.links(RoleId::new("purchase", "buyer").unwrap(), &account));
    let accounts = StepProgram::new(
        Arc::clone(&registry),
        select(vec![Column::Model(account), Column::Collect(bought)])
            .record()
            .unwrap(),
    )
    .unwrap();
    let rows = StepProgram::new(
        Arc::clone(&registry),
        insert_many(
            TypeId::new(TypeKind::Entity, "item").unwrap(),
            vec![
                vec![(
                    OwnsFactId::new(
                        TypeId::new(TypeKind::Entity, "item").unwrap(),
                        AttributeId::new("item-id").unwrap(),
                    )
                    .unwrap(),
                    Value::literal(text("I9").unwrap()),
                )]
                .into(),
            ],
        )
        .record()
        .unwrap(),
    )
    .unwrap();
    let models = |outcome: StepOutcome| match outcome {
        StepOutcome::Models(models) => models,
        other => panic!("models, not {other:?}"),
    };
    let limits = QueryExecutionResourceLimits::default;
    let cancellation = AnswerCancellation::default();
    let deadline = || QueryExecutionDeadline::for_limits(limits());
    let (_, db) = seeded("step-execute").await;
    for commit in [false, true] {
        let context = db
            .transaction_context(TxType::Write)
            .await
            .expect("context");
        let bought = models(
            purchase
                .execute(&context, limits(), &cancellation, deadline())
                .await
                .expect("purchase"),
        );
        assert_eq!(bought.row_count(), 1);
        // A read in the same transaction sees the purchase.
        let read = models(
            accounts
                .execute(&context, limits(), &cancellation, deadline())
                .await
                .expect("read"),
        );
        assert_eq!(read.collections()[0].members(0).len(), 1);
        let refused = rows
            .execute(&context, limits(), &cancellation, deadline())
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("plan_batch_requires_staging"),
            "{refused}"
        );
        if commit {
            context.commit().await.expect("commit");
        } else {
            context.rollback().await.expect("rollback");
        }
        assert_eq!(
            state(&db).await.2,
            usize::from(commit),
            "the purchase committed only once"
        );
    }
    // A write whose answer breaks its rows leaves the caller's transaction
    // rollback-only: two items restocked where one was promised.
    db.execute_raw(
        r#"insert $i isa item, has item-id "I2", has stock 1, has price 5;"#,
        TxType::Write,
    )
    .await
    .expect("second item");
    let item = TypeId::new(TypeKind::Entity, "item").unwrap();
    let restock = StepProgram::new(
        Arc::clone(&registry),
        Thing::exact(item.clone())
            .set(vec![(
                OwnsFactId::new(item, AttributeId::new("stock").unwrap()).unwrap(),
                Value::literal(CanonicalValue::Long(7)),
            )])
            .one()
            .record()
            .unwrap(),
    )
    .unwrap();
    let context = db
        .transaction_context(TxType::Write)
        .await
        .expect("context");
    // Pause at the provider with the lease held. Poll commit into the
    // FIFO mutex queue before allowing the answer check to finish.
    use std::sync::{Mutex, mpsc};
    use tracing::instrument::WithSubscriber;
    use tracing_subscriber::layer::SubscriberExt;
    let ready = Arc::new(tokio::sync::Notify::new());
    let notified = Arc::clone(&ready);
    let (release, gate) = mpsc::channel();
    let gate = Mutex::new(Some(gate));
    let dispatch = type_bridge_orm::debug::scoped(tracing_subscriber::registry().with(
        type_bridge_orm::debug::DebugLayer(Arc::new(move |event| {
            if event.name == "type_bridge.io.provider.statement"
                && let Some(gate) = gate.lock().unwrap().take()
            {
                notified.notify_one();
                gate.recv_timeout(std::time::Duration::from_secs(30))
                    .expect("released provider");
            }
        })),
    ));
    let worker = context.clone();
    let run = tokio::spawn(
        async move {
            restock
                .execute(
                    &worker,
                    limits(),
                    &AnswerCancellation::default(),
                    QueryExecutionDeadline::for_limits(limits()),
                )
                .await
        }
        .with_subscriber(dispatch),
    );
    tokio::time::timeout(std::time::Duration::from_secs(15), ready.notified())
        .await
        .expect("write lease held");
    let mut commit = Box::pin(context.commit());
    let queued = futures::poll!(&mut commit).is_pending();
    release.send(()).unwrap();
    let (execution, committed) = tokio::join!(run, commit);
    let broken = execution.unwrap().unwrap_err();
    assert!(broken.to_string().contains("exactly one"), "{broken}");
    assert!(
        queued && committed.is_err(),
        "a commit queued during execution observes rollback-only"
    );
    // The refusal is the context's rollback cause, taken in its lease.
    assert_eq!(
        context
            .rollback_only_cause()
            .await
            .map(|cause| cause.code().as_str().to_owned())
            .as_deref(),
        Some("query_model_exactly_one")
    );
    context.rollback().await.expect("rollback");
    context.close().await.expect("close");
    assert_eq!(
        row_count(&db, "match $i isa item, has stock 7; select $i;").await,
        0
    );
    let read_only = db.transaction_context(TxType::Read).await.expect("context");
    let refused = purchase
        .execute(&read_only, limits(), &cancellation, deadline())
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("query_plan_read_only"),
        "{refused}"
    );
    read_only.close().await.expect("close");
    drop_database(db).await;
}

/// `insert_many` answers one model per row, in row order, with one
/// statement per field shape. A put runs every row as TypeDB does: an
/// item two equal rows match is answered once per row, and a new key put
/// twice fails as the raw statement fails (`CNT9`). Empty inputs answer no models and send
/// nothing. Alike directly, borrowed and over the proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_rows_insert_in_order_and_put_every_row_on_every_target() {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::query_steps::{Value, insert_many, put_many};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    if !staged_live::given_rows_supported(
        "step_rows_insert_in_order_and_put_every_row_on_every_target",
    )
    .await
    {
        return;
    }
    let (installed, declared) = step_projection();
    let registry = installed.manager_registry().unwrap();
    let item = TypeId::new(TypeKind::Entity, "item").unwrap();
    let owns = |name| OwnsFactId::new(item.clone(), AttributeId::new(name).unwrap()).unwrap();
    let row = |id: &str, price: Option<i64>| {
        let mut row = vec![
            (owns("item-id"), Value::literal(text(id).unwrap())),
            (owns("stock"), Value::literal(CanonicalValue::Long(1))),
        ];
        if let Some(price) = price {
            row.push((owns("price"), Value::literal(CanonicalValue::Long(price))));
        }
        type_bridge_contract::query_steps::Row::from(row)
    };
    // Two field shapes, a statement each: the last row has no price.
    let rows = vec![row("N1", Some(5)), row("N2", Some(7)), row("N3", None)];
    let program = |step: type_bridge_contract::query_steps::Step| {
        StepProgram::new(Arc::clone(&registry), step.record().unwrap()).unwrap()
    };
    let inserted = program(insert_many(item.clone(), rows.clone()));
    let put = program(put_many(item.clone(), rows));
    let none = program(insert_many(item.clone(), vec![]));
    for program in [&inserted, &put] {
        let explanation: serde_json::Value =
            serde_json::from_slice(&program.explain().unwrap().canonical_bytes().unwrap()).unwrap();
        assert_eq!(
            explanation["steps"].as_array().unwrap().len(),
            2,
            "{explanation:#}"
        );
    }
    let ids = |db: &type_bridge_orm::Database, program: &StepProgram, outcome: &StepOutcome| {
        let rows = type_bridge_orm::step_rows::step_rows(
            program,
            outcome,
            Some(type_bridge_orm::step_rows::RowModels {
                installed: &installed,
                registry: &registry,
                origin: type_bridge_orm::ProjectedQueryOrigin::for_database(db),
            }),
        )
        .unwrap()["rows"]
            .clone();
        let mut result = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let cells = row[0].as_array().unwrap();
                ["N1", "N2", "N3", "D1"]
                    .into_iter()
                    .find(|id| cells.contains(&serde_json::json!(id)))
                    .unwrap_or("?")
            })
            .collect::<Vec<_>>();
        if !std::ptr::eq(program, &inserted) {
            result.sort_unstable();
        }
        result
    };
    let ordered = ["N1", "N2", "N3"];
    let new_items = r#"match $i isa item, has stock 1, has item-id $id; $id like "^N"; select $i;"#;
    let limits = QueryExecutionResourceLimits::default;
    let (_, direct) = seeded("step-rows-direct").await;
    let (_, borrowed) = seeded("step-rows-borrowed").await;
    let (name, proxied) = seeded("step-rows-proxy").await;
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    for program in [&inserted, &put, &none] {
        let expected: &[&str] = if std::ptr::eq(program, &none) {
            &[]
        } else {
            &ordered
        };
        let outcome = direct.write_step(program, limits()).await.expect("direct");
        assert_eq!(ids(&direct, program, &outcome), expected);
        let mut tx = borrowed.transaction(TransactionOptions::default());
        let staged = program.stage(&mut tx, limits()).expect("staged");
        tx.commit().await.expect("borrowed commit");
        assert_eq!(
            ids(&borrowed, program, &staged.outcome().expect("answer")),
            expected
        );
        let (mut remote, _) = sdk_transaction(&proxy, false);
        let staged = program
            .stage(&mut remote, limits())
            .expect("staged over the proxy");
        remote.commit().await.expect("proxy commit");
        assert_eq!(
            ids(&proxied, program, &staged.outcome().expect("answer")),
            expected
        );
        // The insert's three items, not one more after the put.
        for db in [&direct, &borrowed, &proxied] {
            assert_eq!(row_count(db, new_items).await, 3);
        }
    }
    // TypeDB's `put $item isa item, has item-id == $id, ..; select $item;`
    // over the given rows (N1, 5), (N1, 5), (D1, none) with N1 stored
    // answers a row per given row (N1 twice, D1) and stores one D1; over
    // (D2, none), (D2, none) it fails `CNT9`, as each row's put inserts.
    // The models follow the rows: a match after the put would see the
    // two equal N1 rows once.
    let n1_twice = program(put_many(
        item.clone(),
        vec![row("N1", Some(5)), row("N1", Some(5)), row("D1", None)],
    ));
    let d2_twice = program(put_many(
        item.clone(),
        vec![row("D2", None), row("D2", None)],
    ));
    let counted = |id: &str| format!(r#"match $i isa item, has item-id "{id}"; select $i;"#);
    let answered = ["D1", "N1", "N1"];
    let outcome = direct
        .write_step(&n1_twice, limits())
        .await
        .expect("direct");
    assert_eq!(ids(&direct, &n1_twice, &outcome), answered);
    let refused = direct.write_step(&d2_twice, limits()).await.unwrap_err();
    assert!(format!("{refused:?}").contains("CNT9"), "{refused:?}");
    let mut tx = borrowed.transaction(TransactionOptions::default());
    let staged = n1_twice.stage(&mut tx, limits()).expect("staged");
    tx.commit().await.expect("borrowed commit");
    assert_eq!(
        ids(&borrowed, &n1_twice, &staged.outcome().expect("answer")),
        answered
    );
    let mut tx = borrowed.transaction(TransactionOptions::default());
    let _ = d2_twice.stage(&mut tx, limits()).expect("staged");
    let refused = tx.commit().await.unwrap_err();
    assert!(format!("{refused:?}").contains("CNT9"), "{refused:?}");
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let staged = n1_twice
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    remote.commit().await.expect("proxy commit");
    assert_eq!(
        ids(&proxied, &n1_twice, &staged.outcome().expect("answer")),
        answered
    );
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let _ = d2_twice
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    let refused = remote.commit().await.unwrap_err();
    assert!(format!("{refused:?}").contains("CNT9"), "{refused:?}");
    for db in [&direct, &borrowed, &proxied] {
        assert_eq!(row_count(db, &counted("N1")).await, 1);
        assert_eq!(row_count(db, &counted("D1")).await, 1);
        assert_eq!(row_count(db, &counted("D2")).await, 0);
    }
    for db in [direct, borrowed, proxied] {
        drop_database(db).await;
    }
}

/// Rows equal only as instants in two zones, or as 0.0 and -0.0, are two
/// rows: `put_many` puts both and `insert_many` answers each its own model,
/// whichever order TypeDB answers them in on TypeDB 3.16. Two spellings
/// of one zone are two rows too: each row's put inserts its reading.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_rows_equal_only_as_instants_or_zeros_stay_two_rows() {
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::query_steps::{Value, insert_many, put_many};
    use type_bridge_contract::schema::{DocumentId, OwnsFactId};
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::StepProgram;
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
    const SOURCE: &str = "format: typebridge.schema/v2
attributes:
  at: { value: datetime-tz }
  weight: { value: double }
entities:
  reading:
    owns: { at: {}, weight: {} }
";
    const DEFINE: &str = "define attribute at, value datetime-tz; attribute weight, value double;
entity reading, owns at, owns weight;";
    if !staged_live::given_rows_supported("step_rows_equal_only_as_instants_or_zeros_stay_two_rows")
        .await
    {
        return;
    }
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("readings.yaml").unwrap(), SOURCE)]).unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let resolved = resolve(
        &declared,
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let installed = type_bridge_orm::InstalledRuntimeProjection::try_new(
        project(
            &resolved,
            BindingTarget::Python,
            &ProjectionConfig::python(),
            &[ProjectionHandler::python_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap();
    let registry = installed.manager_registry().unwrap();
    let reading = TypeId::new(TypeKind::Entity, "reading").unwrap();
    let field = |name| OwnsFactId::new(reading.clone(), AttributeId::new(name).unwrap()).unwrap();
    let at = |text: &str| {
        Value::literal(CanonicalValue::DateTimeTz(
            text.parse::<type_bridge_contract::temporal::CanonicalDateTimeTz>()
                .unwrap(),
        ))
    };
    let weight = |value: f64| {
        Value::literal(CanonicalValue::Double(
            type_bridge_contract::value::CanonicalDouble::new(value).unwrap(),
        ))
    };
    let name = match std::env::var("TB_STAGED_DATABASE_PREFIX") {
        Ok(prefix) => format!(
            "{prefix}step-instants_{}_{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
        Err(_) => staged_live::live_database::name("server_staged_step-instants"),
    };
    let db = staged_live::connect(&name).await;
    db.create_database().await.expect("database created");
    db.execute_raw(DEFINE, TxType::Schema)
        .await
        .expect("schema");
    let rows = |program: &StepProgram, outcome: &type_bridge_orm::step_program::StepOutcome| {
        type_bridge_orm::step_rows::step_rows(
            program,
            outcome,
            Some(type_bridge_orm::step_rows::RowModels {
                installed: &installed,
                registry: &registry,
                origin: type_bridge_orm::ProjectedQueryOrigin::for_database(&db),
            }),
        )
        .unwrap()["rows"]
            .clone()
    };
    let limits = QueryExecutionResourceLimits::default;
    for (cells, query) in [
        (
            [at("2026-01-01T09:00:00+01:00"), at("2026-01-01T08:00:00Z")],
            "match $r isa reading, has at $a; select $r;",
        ),
        (
            [weight(0.0), weight(-0.0)],
            "match $r isa reading, has weight $w; select $r;",
        ),
    ] {
        let owns = if query.contains("has at") {
            field("at")
        } else {
            field("weight")
        };
        let rows_of = || {
            cells
                .iter()
                .map(|cell| vec![(owns.clone(), cell.clone())].into())
                .collect::<Vec<_>>()
        };
        // Put: two readings, each answering itself.
        let put = StepProgram::new(
            Arc::clone(&registry),
            put_many(reading.clone(), rows_of()).record().unwrap(),
        )
        .unwrap();
        let outcome = db.write_step(&put, limits()).await.expect("put");
        let answered = rows(&put, &outcome);
        assert_ne!(answered[0][0][1], answered[1][0][1], "{answered:#}");
        assert_eq!(row_count(&db, query).await, 2);
        // Insert: each row its own model, in row order.
        let inserted = StepProgram::new(
            Arc::clone(&registry),
            insert_many(reading.clone(), rows_of()).record().unwrap(),
        )
        .unwrap();
        let outcome = db.write_step(&inserted, limits()).await.expect("insert");
        let answered = rows(&inserted, &outcome);
        let values: Vec<String> = answered
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[0].to_string())
            .collect();
        assert_ne!(values[0], values[1], "{answered:#}");
        // The first row's model holds the first row's own value.
        let first = answered[0][0].to_string();
        let second = answered[1][0].to_string();
        if query.contains("has at") {
            assert!(first.contains("+01:00"), "{first}");
            assert!(
                second.contains('Z') && !second.contains("+01:00"),
                "{second}"
            );
        } else {
            assert!(
                !first.contains("-0") && second.contains("-0"),
                "{answered:#}"
            );
        }
        db.execute_raw("match $r isa reading; delete $r;", TxType::Write)
            .await
            .expect("clean");
    }
    let zone_row = |hour, zone, offset| {
        let at = type_bridge_contract::temporal::CanonicalDateTimeTz::new_named_resolved(
            format!("2026-01-01T{hour}:00:00").parse().unwrap(),
            zone,
            offset,
        )
        .unwrap();
        vec![(field("at"), Value::literal(CanonicalValue::DateTimeTz(at)))]
    };
    let valid = zone_row("09", "europe/amsterdam", 3600);
    let invalid = zone_row("10", "Europe/Amsterdam", 7200);
    for pair in [[valid.clone(), invalid.clone()], [invalid, valid.clone()]] {
        let put = StepProgram::new(
            Arc::clone(&registry),
            put_many(reading.clone(), pair.map(Into::into).into())
                .record()
                .unwrap(),
        )
        .unwrap();
        let error = db.write_step(&put, limits()).await.unwrap_err();
        assert!(format!("{error:?}").contains("offset"), "{error:?}");
        assert_eq!(row_count(&db, "match $r isa reading; select $r;").await, 0);
    }
    let put = StepProgram::new(
        Arc::clone(&registry),
        put_many(
            reading.clone(),
            vec![
                valid.into(),
                zone_row("09", "Europe/Amsterdam", 3600).into(),
            ],
        )
        .record()
        .unwrap(),
    )
    .unwrap();
    let outcome = db.write_step(&put, limits()).await.unwrap();
    let answered = rows(&put, &outcome);
    let durable = row_count(&db, "match $r isa reading; select $r;").await;
    drop_database(db).await;
    assert_eq!(durable, 2);
    assert_eq!(answered.as_array().unwrap().len(), 2);
}

/// A schema function taking a thing reads the step's thing as its
/// argument (`let $v = f($account);`), directly and over the proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_function_of_a_thing_reads_its_binding_on_every_target() {
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{FunctionId, TypeId, TypeKind};
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::query_steps::{Column, Thing, Value, select};
    use type_bridge_contract::schema::DocumentId;
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::StepProgram;
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
    const SOURCE: &str = "format: typebridge.schema/v2
attributes:
  account-id: { value: string }
  balance: { value: integer }
entities:
  account:
    owns: { account-id: {}, balance: {} }
functions:
  doubled-balance:
    parameters:
      - { name: account, type: account }
    returns: { scalar: integer }
    body:
      typeql: |-
        match
          $account has balance $balance;
          let $doubled = $balance * 2;
        return first $doubled;
  increment:
    parameters: [{ name: n, type: integer }]
    returns: { scalar: integer }
    body:
      typeql: |-
        match let $next = $n + 1;
        return first $next;
";
    const DEFINE: &str = "define
attribute account-id, value string;
attribute balance, value integer;
entity account, owns account-id, owns balance;
fun doubled-balance($account: account) -> integer:
match
  $account has balance $balance;
  let $doubled = $balance * 2;
return first $doubled;
fun increment($n: integer) -> integer:
match let $next = $n + 1;
return first $next;";
    if !staged_live::given_rows_supported(
        "step_function_of_a_thing_reads_its_binding_on_every_target",
    )
    .await
    {
        return;
    }
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("function.yaml").unwrap(), SOURCE)]).unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let resolved = resolve(
        &declared,
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let installed = type_bridge_orm::InstalledRuntimeProjection::try_new(
        project(
            &resolved,
            BindingTarget::Python,
            &ProjectionConfig::python(),
            &[ProjectionHandler::python_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap();
    // The declared schema, functions included, is the plan authority.
    let verified = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &type_bridge_schema::ManagedDeltaContext::new(
            type_bridge_contract::managed_scope::ManagedScopeId::new(STEP_SCOPE).unwrap(),
            SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            type_bridge_schema::schema_authority_capability_vocabulary(),
        ),
    )
    .unwrap();
    let installed = installed.with_schema_authority(&verified);
    let registry = installed.manager_registry().unwrap();
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let balance = type_bridge_contract::id::AttributeId::new("balance").unwrap();
    let increment = |account: &Thing| {
        Value::function(
            FunctionId::new("increment").unwrap(),
            vec![account.field(balance.clone())],
        )
    };
    let scalar = StepProgram::new(
        Arc::clone(&registry),
        select(vec![Column::Value(increment(&account))])
            .record()
            .unwrap(),
    )
    .unwrap();
    let account = account.and(account.has(balance.clone()));
    let doubled = Value::function(
        FunctionId::new("doubled-balance").unwrap(),
        vec![Value::thing(&account)],
    );
    let program = StepProgram::new(
        Arc::clone(&registry),
        select(vec![
            Column::Value(increment(&account)),
            Column::Value(doubled),
            Column::Model(account),
        ])
        .record()
        .unwrap(),
    )
    .unwrap();
    let explanation: serde_json::Value =
        serde_json::from_slice(&program.explain().unwrap().canonical_bytes().unwrap()).unwrap();
    let selection = explanation["steps"][0]["plan"]["statements"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        selection.contains("doubled-balance($account)"),
        "{selection}"
    );

    let name = match std::env::var("TB_STAGED_DATABASE_PREFIX") {
        Ok(prefix) => format!(
            "{prefix}step-function_{}_{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
        Err(_) => staged_live::live_database::name("server_staged_step-function"),
    };
    let db = staged_live::connect(&name).await;
    db.create_database().await.expect("database created");
    db.execute_raw(DEFINE, TxType::Schema)
        .await
        .expect("schema");
    db.execute_raw(
        r#"insert $a isa account, has account-id "A1", has balance 100; $b isa account, has account-id "A2";"#,
        TxType::Write,
    )
    .await
    .expect("account");
    let doubled_of = |outcome: &type_bridge_orm::step_program::StepOutcome| {
        type_bridge_orm::step_rows::step_rows(
            &program,
            outcome,
            Some(type_bridge_orm::step_rows::RowModels {
                installed: &installed,
                registry: &registry,
                origin: type_bridge_orm::ProjectedQueryOrigin::for_database(&db),
            }),
        )
        .unwrap()["rows"][0]
            .as_array()
            .unwrap()[..2]
            .to_vec()
    };
    let limits = QueryExecutionResourceLimits::default;
    let outcome = db.read_step(&program, limits()).await.expect("direct");
    assert_eq!(
        doubled_of(&outcome),
        vec![serde_json::json!("101"), serde_json::json!("200")]
    );
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let staged = program
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    let scalar_answer = scalar.stage(&mut remote, limits()).unwrap();
    remote.commit().await.expect("proxy commit");
    assert_eq!(
        doubled_of(&staged.outcome().expect("answer")),
        vec![serde_json::json!("101"), serde_json::json!("200")]
    );
    for outcome in [
        db.read_step(&scalar, limits()).await.unwrap(),
        scalar_answer.outcome().unwrap(),
    ] {
        let cells = type_bridge_orm::step_rows::step_rows(&scalar, &outcome, None).unwrap();
        let rows = cells["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.contains(&serde_json::json!(["101"])));
        assert!(rows.contains(&serde_json::json!([null])));
    }
    drop_database(db).await;
}

/// A step's IID equality is the thing's IID pattern: its statement looks
/// the thing up by the literal IID and answers it, directly and over the
/// proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_iid_equality_looks_the_thing_up_on_every_target() {
    use type_bridge_contract::id::{TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_steps::{Column, Thing, Value, select};
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    if !staged_live::given_rows_supported("step_iid_equality_looks_the_thing_up_on_every_target")
        .await
    {
        return;
    }
    let (installed, declared) = step_projection();
    let registry = installed.manager_registry().unwrap();
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let limits = QueryExecutionResourceLimits::default;
    let (name, db) = seeded("step-iid-lookup").await;
    // The seeded account's IID, from a plain read's positional row.
    let all = StepProgram::new(
        Arc::clone(&registry),
        select(vec![Column::Model(account.clone())])
            .record()
            .unwrap(),
    )
    .unwrap();
    let rows = type_bridge_orm::step_rows::step_rows(
        &all,
        &db.read_step(&all, limits()).await.expect("read"),
        Some(type_bridge_orm::step_rows::RowModels {
            installed: &installed,
            registry: &registry,
            origin: type_bridge_orm::ProjectedQueryOrigin::for_database(&db),
        }),
    )
    .unwrap();
    let iid = rows["rows"][0][0][1].as_str().unwrap().to_owned();
    let pinned = account.and(
        account
            .iid()
            .compare(ValueComparator::Equal, &Value::literal(text(&iid).unwrap())),
    );
    let program = StepProgram::new(
        Arc::clone(&registry),
        select(vec![Column::Model(pinned)]).record().unwrap(),
    )
    .unwrap();
    let explanation: serde_json::Value =
        serde_json::from_slice(&program.explain().unwrap().canonical_bytes().unwrap()).unwrap();
    let selection = explanation["steps"][0]["plan"]["statements"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(selection.contains(&format!("iid {iid}")), "{selection}");
    let found = |outcome: StepOutcome| match outcome {
        StepOutcome::Models(models) => models.row_count(),
        other => panic!("the account's model, not {other:?}"),
    };
    assert_eq!(
        found(db.read_step(&program, limits()).await.expect("direct")),
        1
    );
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let staged = program
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    remote.commit().await.expect("proxy commit");
    assert_eq!(found(staged.outcome().expect("answer")), 1);
    drop_database(db).await;
}

/// `unset` removes a field and keeps the thing, beside a `set` in one
/// statement; an item already without the field is kept and answered,
/// alike directly, borrowed and over the proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_unset_removes_a_field_and_keeps_the_thing_on_every_target() {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::query_steps::{Thing, Value, plan};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    if !staged_live::given_rows_supported(
        "step_unset_removes_a_field_and_keeps_the_thing_on_every_target",
    )
    .await
    {
        return;
    }
    let (registry, declared) = step_registry();
    let item_type = TypeId::new(TypeKind::Entity, "item").unwrap();
    let owns = |name| OwnsFactId::new(item_type.clone(), AttributeId::new(name).unwrap()).unwrap();
    let item = Thing::get(
        item_type.clone(),
        AttributeId::new("item-id").unwrap(),
        Value::literal(text("I1").unwrap()),
    );
    let program = StepProgram::new(
        Arc::clone(&registry),
        plan(&[
            item.set(vec![(
                owns("stock"),
                Value::literal(CanonicalValue::Long(5)),
            )]),
            item.unset(vec![owns("price")]),
        ])
        .record()
        .unwrap(),
    )
    .unwrap();
    let written = |outcome: StepOutcome| match outcome {
        StepOutcome::Models(models) => models.row_count(),
        other => panic!("the item's model, not {other:?}"),
    };
    let cleared =
        r#"match $i isa item, has item-id "I1", has stock 5; not { $i has price $p; }; select $i;"#;
    let limits = QueryExecutionResourceLimits::default;
    let (_, direct) = seeded("step-unset-direct").await;
    let (_, borrowed) = seeded("step-unset-borrowed").await;
    let (name, proxied) = seeded("step-unset-proxy").await;
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    // Twice: the second time the price is already absent.
    for _ in 0..2 {
        let outcome = direct.write_step(&program, limits()).await.expect("direct");
        assert_eq!(written(outcome), 1);
        let mut tx = borrowed.transaction(TransactionOptions::default());
        let staged = program.stage(&mut tx, limits()).expect("staged");
        tx.commit().await.expect("borrowed commit");
        assert_eq!(written(staged.outcome().expect("answer")), 1);
        let (mut remote, _) = sdk_transaction(&proxy, false);
        let staged = program
            .stage(&mut remote, limits())
            .expect("staged over the proxy");
        remote.commit().await.expect("proxy commit");
        assert_eq!(written(staged.outcome().expect("answer")), 1);
        for db in [&direct, &borrowed, &proxied] {
            assert_eq!(row_count(db, cleared).await, 1);
        }
    }
    for db in [direct, borrowed, proxied] {
        drop_database(db).await;
    }
}

/// A value reading an optional column's thing is absent with it, rows of
/// optional models alone answer, and a sort over the absent value keeps
/// TypeDB's order (absent first ascending, last descending), alike
/// directly, borrowed and over the proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_optional_values_are_absent_with_their_thing_on_every_target() {
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::query_plan::OrderDirection;
    use type_bridge_contract::query_steps::{Column, Thing, select};
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::StepProgram;
    if !staged_live::given_rows_supported(
        "step_optional_values_are_absent_with_their_thing_on_every_target",
    )
    .await
    {
        return;
    }
    let (installed, declared) = step_projection();
    let registry = installed.manager_registry().unwrap();
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let bought = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let bought = bought.and(bought.links(RoleId::new("purchase", "buyer").unwrap(), &account));
    let order = bought.field(AttributeId::new("order-id").unwrap());
    let program = |direction| {
        let id = account.field(AttributeId::new("account-id").unwrap());
        let read = select(vec![
            Column::Value(id.clone()),
            Column::Optional(bought.clone()),
            Column::Value(order.clone()),
        ])
        .sort(vec![
            (order.clone(), direction),
            (id, OrderDirection::Ascending),
        ]);
        StepProgram::new(Arc::clone(&registry), read.record().unwrap()).unwrap()
    };
    let ascending = program(OrderDirection::Ascending);
    let descending = program(OrderDirection::Descending);
    // Per row: the account, whether its purchase is there, the order.
    let rows = |db: &type_bridge_orm::Database,
                program: &StepProgram,
                outcome: &type_bridge_orm::step_program::StepOutcome| {
        let rows = type_bridge_orm::step_rows::step_rows(
            program,
            outcome,
            Some(type_bridge_orm::step_rows::RowModels {
                installed: &installed,
                registry: &registry,
                origin: type_bridge_orm::ProjectedQueryOrigin::for_database(db),
            }),
        )
        .unwrap()["rows"]
            .clone();
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row[0].as_str().unwrap().to_owned(),
                    !row[1].is_null(),
                    row[2].as_str().map(str::to_owned),
                )
            })
            .collect::<Vec<_>>()
    };
    // A3's purchase has no order: it is there, its order absent.
    let absent = ("A2".to_owned(), false, None);
    let unordered = ("A3".to_owned(), true, None);
    let bought_once = ("A1".to_owned(), true, Some("O1".to_owned()));
    let first = vec![absent.clone(), unordered.clone(), bought_once.clone()];
    let last = vec![bought_once, absent, unordered];
    let (_, direct) = seeded("step-optional-value-direct").await;
    let (_, borrowed) = seeded("step-optional-value-borrowed").await;
    let (name, proxied) = seeded("step-optional-value-proxy").await;
    for db in [&direct, &borrowed, &proxied] {
        db.execute_raw(
            r#"insert $a2 isa account, has account-id "A2", has balance 10;"#,
            TxType::Write,
        )
        .await
        .expect("account");
        db.execute_raw(
            r#"match $a1 isa account, has account-id "A1"; $i isa item, has item-id "I1";
               insert (buyer: $a1, item: $i) isa purchase, has order-id "O1";"#,
            TxType::Write,
        )
        .await
        .expect("purchase");
        db.execute_raw(
            r#"match $i isa item, has item-id "I1";
               insert $a3 isa account, has account-id "A3", has balance 10;
               (buyer: $a3, item: $i) isa purchase;"#,
            TxType::Write,
        )
        .await
        .expect("purchase without an order");
    }
    let limits = QueryExecutionResourceLimits::default;
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    for (program, expected) in [(&ascending, &first), (&descending, &last)] {
        let outcome = direct.read_step(program, limits()).await.expect("direct");
        assert_eq!(&rows(&direct, program, &outcome), expected);
        let mut tx = borrowed.transaction(TransactionOptions::default());
        let staged = program.stage(&mut tx, limits()).expect("staged");
        tx.commit().await.expect("borrowed commit");
        assert_eq!(
            &rows(&borrowed, program, &staged.outcome().expect("answer")),
            expected
        );
        let (mut remote, _) = sdk_transaction(&proxy, false);
        let staged = program
            .stage(&mut remote, limits())
            .expect("staged over the proxy");
        remote.commit().await.expect("proxy commit");
        assert_eq!(
            &rows(&proxied, program, &staged.outcome().expect("answer")),
            expected
        );
    }
    for db in [direct, borrowed, proxied] {
        drop_database(db).await;
    }
}

/// A purchase that selects its item and buyer answers both as written: the
/// write runs once, then each model is read back by literal IID in the
/// same transaction, alike directly, borrowed and over the proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_purchase_selecting_its_item_and_buyer_answers_both_written() {
    use tracing::instrument::WithSubscriber;
    use type_bridge_contract::query_steps::{Column, plan, select};
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    if !staged_live::given_rows_supported(
        "step_purchase_selecting_its_item_and_buyer_answers_both_written",
    )
    .await
    {
        return;
    }
    let (installed, declared) = step_projection();
    let registry = installed.manager_registry().unwrap();
    let (mut steps, item, buyer) = purchase_steps("O8");
    steps.push(select(vec![Column::Model(item), Column::Model(buyer)]));
    let program = StepProgram::new(Arc::clone(&registry), plan(&steps).record().unwrap()).unwrap();
    let explanation: serde_json::Value =
        serde_json::from_slice(&program.explain().unwrap().canonical_bytes().unwrap()).unwrap();
    let kinds: Vec<bool> = explanation["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["template"]["kind"] == "iid_hydration")
        .collect();
    assert_eq!(kinds, [false, true, true], "{explanation:#}");
    let statements = Arc::new(std::sync::Mutex::new(0_usize));
    let counted = Arc::clone(&statements);
    let listener: type_bridge_orm::debug::DebugListener = Arc::new(move |event| {
        if event.name == "type_bridge.io.provider.statement" {
            *counted.lock().unwrap() += 1;
        }
    });
    let dispatch = type_bridge_orm::debug::scoped(tracing_subscriber::layer::SubscriberExt::with(
        tracing_subscriber::registry(),
        type_bridge_orm::debug::DebugLayer(listener),
    ));
    // The item's stock and the buyer's balance after the purchase, as
    // positional cells: the item's fields, then the buyer's.
    let written = |db: &type_bridge_orm::Database, outcome: &StepOutcome| {
        let rows = type_bridge_orm::step_rows::step_rows(
            &program,
            outcome,
            Some(type_bridge_orm::step_rows::RowModels {
                installed: &installed,
                registry: &registry,
                origin: type_bridge_orm::ProjectedQueryOrigin::for_database(db),
            }),
        )
        .unwrap()["rows"]
            .clone();
        let [row] = rows.as_array().unwrap().as_slice() else {
            panic!("one purchase: {rows:#}");
        };
        let cells = |index: usize| row[index].as_array().unwrap().clone();
        assert_eq!(cells(0)[0], "item");
        assert!(cells(0).contains(&serde_json::json!("0")), "{row:#}");
        assert_eq!(cells(1)[0], "account");
        assert!(cells(1).contains(&serde_json::json!("60")), "{row:#}");
    };
    let limits = QueryExecutionResourceLimits::default;
    // The buyer's earlier purchases, beside the one the write adds.
    async fn earlier(db: &type_bridge_orm::Database) {
        for order in ["O1", "O2"] {
            db.execute_raw(
                &format!(
                    r#"match $a isa account, has account-id "A1"; $i isa item, has item-id "I1";
                       insert (buyer: $a, item: $i) isa purchase, has order-id "{order}";"#
                ),
                TxType::Write,
            )
            .await
            .expect("earlier purchase");
        }
    }
    let added = r#"match $p isa purchase, has order-id "O8"; select $p;"#;

    let (_, direct) = seeded("step-select-written-direct").await;
    earlier(&direct).await;
    let outcome = direct
        .write_step(&program, limits())
        .with_subscriber(dispatch)
        .await
        .expect("direct");
    written(&direct, &outcome);
    assert_eq!(
        *statements.lock().unwrap(),
        3,
        "the write and two hydrations"
    );
    assert_eq!(row_count(&direct, added).await, 1);

    let (_, borrowed) = seeded("step-select-written-borrowed").await;
    earlier(&borrowed).await;
    let mut tx = borrowed.transaction(TransactionOptions::default());
    let staged = program.stage(&mut tx, limits()).expect("staged");
    tx.commit().await.expect("borrowed commit");
    written(&borrowed, &staged.outcome().expect("answer"));
    assert_eq!(row_count(&borrowed, added).await, 1);

    let (name, proxied) = seeded("step-select-written-proxy").await;
    earlier(&proxied).await;
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    let (mut remote, sent) = sdk_transaction(&proxy, false);
    let staged = program
        .stage(&mut remote, limits())
        .expect("staged over the proxy");
    remote.commit().await.expect("proxy commit");
    assert_eq!(sent.load(Ordering::SeqCst), 1);
    written(&proxied, &staged.outcome().expect("answer"));
    assert_eq!(row_count(&proxied, added).await, 1);
    for db in [direct, borrowed, proxied] {
        drop_database(db).await;
    }
}

/// A step read matches its selection once and hydrates each model column
/// by literal IID, as a typed read does: the provider runs the explained
/// statements, the selection and the members once each, then one
/// hydration per model column.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_reads_match_once_and_hydrate_their_models_by_iid() {
    use tracing::instrument::WithSubscriber;
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::query_plan::OrderDirection;
    use type_bridge_contract::query_steps::{Column, Thing, select};
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    if !staged_live::given_rows_supported("step_reads_match_once_and_hydrate_their_models_by_iid")
        .await
    {
        return;
    }
    let (registry, _) = step_registry();
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let listed = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
    let listed = listed.and(listed.links(RoleId::new("purchase", "buyer").unwrap(), &account));
    let read = select(vec![
        Column::Model(account.clone()),
        Column::Collect(listed),
    ])
    .sort(vec![(
        account.field(AttributeId::new("account-id").unwrap()),
        OrderDirection::Ascending,
    )]);
    let program = StepProgram::new(Arc::clone(&registry), read.record().unwrap()).unwrap();
    let explanation: serde_json::Value =
        serde_json::from_slice(&program.explain().unwrap().canonical_bytes().unwrap()).unwrap();
    let steps = explanation["steps"].as_array().unwrap();
    // Each step's statement: a bound plan's, or a hydration's template
    // with its IIDs redacted.
    let explained: Vec<(bool, String)> = steps
        .iter()
        .map(|step| {
            let hydration = step["template"]["kind"] == "iid_hydration";
            let statement = if hydration {
                &step["template"]["typeql"]
            } else {
                let [statement] = step["plan"]["statements"].as_array().unwrap().as_slice() else {
                    panic!("one statement a plan: {step:#?}");
                };
                statement
            };
            (hydration, statement.as_str().unwrap().to_owned())
        })
        .collect();
    // The selection, the accounts, the members, the purchases.
    assert_eq!(
        explained
            .iter()
            .map(|(hydration, _)| *hydration)
            .collect::<Vec<_>>(),
        [false, true, false, true],
        "{steps:#?}"
    );

    let statements = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&statements);
    let listener: type_bridge_orm::debug::DebugListener = Arc::new(move |event| {
        if event.name == "type_bridge.io.provider.statement" {
            captured
                .lock()
                .unwrap()
                .push(event.fields["statement"].as_str().unwrap().to_owned());
        }
    });
    let dispatch = type_bridge_orm::debug::scoped(tracing_subscriber::layer::SubscriberExt::with(
        tracing_subscriber::registry(),
        type_bridge_orm::debug::DebugLayer(listener),
    ));
    let (_, direct) = seeded("step-select-once").await;
    direct
        .execute_raw(
            r#"insert $a2 isa account, has account-id "A2", has balance 10;"#,
            TxType::Write,
        )
        .await
        .expect("account");
    direct
        .execute_raw(
            r#"match $a1 isa account, has account-id "A1"; $i isa item, has item-id "I1";
               insert (buyer: $a1, item: $i) isa purchase, has order-id "O1";"#,
            TxType::Write,
        )
        .await
        .expect("purchase");
    let outcome = direct
        .read_step(&program, QueryExecutionResourceLimits::default())
        .with_subscriber(dispatch)
        .await
        .expect("read");
    let StepOutcome::Models(models) = outcome else {
        panic!("rows of models");
    };
    let members: Vec<usize> = (0..models.row_count())
        .map(|row| models.collections()[0].members(row).len())
        .collect();
    assert_eq!(members, [1, 0]);
    let statements = statements.lock().unwrap().clone();
    assert_eq!(
        statements,
        explained
            .into_iter()
            .map(|(_, statement)| statement)
            .collect::<Vec<_>>()
    );
    drop_database(direct).await;
}

/// A step read's optional column is absent in a row whose thing does not
/// match, beside a collected column with no members there, alike
/// directly, in a borrowed transaction and over the proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn step_optional_columns_answer_absent_rows_on_every_target() {
    use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
    use type_bridge_contract::query_plan::OrderDirection;
    use type_bridge_contract::query_steps::{Column, Thing, select};
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    if !staged_live::given_rows_supported(
        "step_optional_columns_answer_absent_rows_on_every_target",
    )
    .await
    {
        return;
    }
    let (installed, declared) = step_projection();
    let registry = installed.manager_registry().unwrap();
    let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let purchase_type = TypeId::new(TypeKind::Relation, "purchase").unwrap();
    let buyer = RoleId::new("purchase", "buyer").unwrap();
    let bought = Thing::exact(purchase_type.clone());
    let bought = bought.and(bought.links(buyer.clone(), &account));
    let listed = Thing::exact(purchase_type);
    let listed = listed.and(listed.links(buyer, &account));
    let program = |columns: Vec<Column>| {
        let read = select(columns).sort(vec![(
            account.field(AttributeId::new("account-id").unwrap()),
            OrderDirection::Ascending,
        )]);
        StepProgram::new(Arc::clone(&registry), read.record().unwrap()).unwrap()
    };
    let optional = program(vec![
        Column::Model(account.clone()),
        Column::Optional(bought.clone()),
    ]);
    let with_iid = program(vec![
        Column::Model(account.clone()),
        Column::Optional(bought.clone()),
        Column::Value(bought.iid()),
    ]);
    let both = program(vec![
        Column::Model(account.clone()),
        Column::Optional(bought),
        Column::Collect(listed),
    ]);
    // Per row: whether the optional purchase is there, and the members.
    let rows = |outcome: StepOutcome| match outcome {
        StepOutcome::Models(models) => (0..models.row_count())
            .map(|row| {
                let present = models.optionals()[0].members(row).len();
                let members = models
                    .collections()
                    .first()
                    .map(|collected| collected.members(row).len());
                (present, members)
            })
            .collect::<Vec<_>>(),
        other => panic!("rows of models, not {other:?}"),
    };
    let (_, direct) = seeded("step-optional-direct").await;
    let (_, borrowed) = seeded("step-optional-borrowed").await;
    let (name, proxied) = seeded("step-optional-proxy").await;
    for db in [&direct, &borrowed, &proxied] {
        db.execute_raw(
            r#"insert $a2 isa account, has account-id "A2", has balance 10;"#,
            TxType::Write,
        )
        .await
        .expect("account");
        db.execute_raw(
            r#"match $a1 isa account, has account-id "A1"; $i isa item, has item-id "I1";
               insert (buyer: $a1, item: $i) isa purchase, has order-id "O1";"#,
            TxType::Write,
        )
        .await
        .expect("purchase");
    }
    let limits = QueryExecutionResourceLimits::default;
    let alone = vec![(1, None), (0, None)];
    let beside = vec![(1, Some(1)), (0, Some(0))];
    // As positional rows, the absent optional cell is null.
    let positional = |program: &StepProgram, outcome: &StepOutcome| {
        type_bridge_orm::step_rows::step_rows(
            program,
            outcome,
            Some(type_bridge_orm::step_rows::RowModels {
                installed: &installed,
                registry: &registry,
                origin: type_bridge_orm::ProjectedQueryOrigin::for_database(&direct),
            }),
        )
        .unwrap()["rows"]
            .clone()
    };
    let outcome = direct.read_step(&optional, limits()).await.expect("direct");
    let cells = positional(&optional, &outcome);
    assert_eq!(cells[0][1][0], "purchase");
    assert_eq!(cells[1][1], serde_json::Value::Null);
    let outcome = direct.read_step(&both, limits()).await.expect("direct");
    let cells = positional(&both, &outcome);
    assert_eq!(cells[1][1], serde_json::Value::Null);
    assert_eq!(cells[1][2], serde_json::json!([]));
    assert_eq!(cells[0][2].as_array().unwrap().len(), 1);
    for (program, expected) in [(&optional, &alone), (&both, &beside)] {
        let outcome = direct.read_step(program, limits()).await.expect("direct");
        assert_eq!(&rows(outcome), expected);
        let mut tx = borrowed.transaction(TransactionOptions::default());
        let staged = program.stage(&mut tx, limits()).expect("staged");
        tx.commit().await.expect("borrowed commit");
        assert_eq!(&rows(staged.outcome().expect("answer")), expected);
    }
    let proxy = staged_live::proxy_with(
        &name,
        LivePolicy {
            vouch: true,
            ..LivePolicy::default()
        },
        false,
        declared.clone(),
        STEP_SCOPE,
    )
    .await;
    for (program, expected) in [(&optional, &alone), (&both, &beside)] {
        let (mut remote, _) = sdk_transaction(&proxy, false);
        let staged = program
            .stage(&mut remote, limits())
            .expect("staged over the proxy");
        remote.commit().await.expect("proxy commit");
        assert_eq!(&rows(staged.outcome().expect("answer")), expected);
    }
    let (mut remote, _) = sdk_transaction(&proxy, false);
    let pending = with_iid.stage(&mut remote, limits()).unwrap();
    remote.commit().await.unwrap();
    for outcome in [
        direct.read_step(&with_iid, limits()).await.unwrap(),
        pending.outcome().unwrap(),
    ] {
        let cells = positional(&with_iid, &outcome);
        let rows = cells.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0][3], "A1");
        assert_eq!(rows[0][1][0], "purchase");
        assert!(rows[0][2].is_string());
        assert_eq!(rows[0][2], rows[0][1][1]);
        assert_eq!(rows[1][0][3], "A2");
        assert!(rows[1][1].is_null() && rows[1][2].is_null());
    }
    drop(proxy);
    drop_database(direct).await;
    drop_database(borrowed).await;
    drop_database(proxied).await;
}

#[path = "support/step_family_live.rs"]
mod step_family_live;

/// Coke's embedding, on the direct route and over the proxy: a plan writes
/// `[0.9, 0.1, 0.0, 0.0]` as a `given` input and reads back the same float32
/// bits; a plan matching the stored value as a literal finds Coke; a
/// length-3 embedding is a different value type and is refused when the
/// plan is built, before anything is sent (TypeDB would answer `DVL15`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB 3.16 (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn coke_embedding_reads_back_with_the_same_bits_on_both_routes() {
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::{PlanBuilder, QueryOperand, Site};
    use type_bridge_contract::schema::{DocumentId, OwnsFactId};
    use type_bridge_contract::value::CanonicalVector;
    use type_bridge_orm::session::staged::TransactionKind;
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents};

    const SOURCE: &str = r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
  embedding: { value: 'vector(4, "float32")' }
entities:
  item:
    owns: { name: { key: true }, embedding: {} }
"#;
    const SCHEMA_TYPEQL: &str = r#"define
attribute name, value string;
attribute embedding, value vector(4, "float32") @index(hnsw:cosine);
entity item, owns name @key, owns embedding @card(0..1);"#;
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("shop.yaml").unwrap(), SOURCE)]).unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let embedding = |elements: &[f32]| {
        CanonicalValue::Vector(CanonicalVector::new(elements.iter().copied()).unwrap())
    };
    let coke_embedding = embedding(&[0.9, 0.1, 0.0, 0.0]);
    // Coke, its name bound as an input: `match $item isa! item, has name
    // $item_name; $item_name == "Coke";`.
    let coke = |plan: &mut PlanBuilder| {
        let item = plan.exact(shop::entity("item"));
        let name = plan.field(item, shop::attribute("name"));
        let coke = plan.bind_value(Site::new(item, "name"), text("Coke").unwrap());
        plan.compare(shop::value(name), ValueComparator::Equal, coke);
        item
    };
    let owns_embedding =
        OwnsFactId::new(shop::entity("item"), shop::attribute("embedding")).unwrap();
    let write = |value: CanonicalValue, semantics| {
        let mut plan = PlanBuilder::new();
        let item = coke(&mut plan);
        let value = plan.bind_value(Site::new(item, "embedding"), value);
        plan.update(item, owns_embedding.clone(), value);
        plan.build(&declared, semantics)
    };

    for proxied in [false, true] {
        let name = staged_live::database_name("embedding");
        let db = staged_live::connect(&name).await;
        db.create_database().await.unwrap();
        db.execute_raw(SCHEMA_TYPEQL, TxType::Schema).await.unwrap();
        db.execute_raw(
            r#"insert $p isa item, has name "Pen"; $c isa item, has name "Coke";"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let proxy = staged_live::proxy_with(
            &name,
            LivePolicy::default(),
            true,
            declared.clone(),
            &format!("server-live-{name}"),
        )
        .await;
        let route = |kind| {
            let options = TransactionOptions::default().with_kind(kind);
            if proxied {
                proxy.transaction(options)
            } else {
                db.transaction(options)
            }
        };

        let mut tx = route(TransactionKind::Write);
        tx.stage_plan(&write(coke_embedding.clone(), proxy.semantics.clone()).unwrap())
            .unwrap();
        tx.commit().await.unwrap();

        let mut plan = PlanBuilder::new();
        let item = coke(&mut plan);
        let stored = plan.field(item, shop::attribute("embedding"));
        plan.returning(vec![stored]);
        let read_back = plan.build(&declared, proxy.semantics.clone()).unwrap();
        let mut tx = route(TransactionKind::Read);
        let answer = tx.stage_plan(&read_back).unwrap();
        tx.commit().await.unwrap();
        let rows = answer
            .get()
            .unwrap()
            .optional_scalar_rows(&read_back)
            .unwrap();
        // CanonicalVector compares float32 bits.
        assert_eq!(
            rows,
            [vec![Some(coke_embedding.clone())]],
            "proxied: {proxied}"
        );

        // The stored value matched as a literal finds Coke and not Pen.
        let mut plan = PlanBuilder::new();
        let item = plan.exact(shop::entity("item"));
        let stored = plan.field(item, shop::attribute("embedding"));
        plan.compare(
            shop::value(stored),
            ValueComparator::Equal,
            QueryOperand::Literal {
                value: coke_embedding.clone(),
            },
        );
        let name = plan.field(item, shop::attribute("name"));
        plan.returning(vec![name]);
        let by_value = plan.build(&declared, proxy.semantics.clone()).unwrap();
        let mut tx = route(TransactionKind::Read);
        let answer = tx.stage_plan(&by_value).unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            answer
                .get()
                .unwrap()
                .optional_scalar_rows(&by_value)
                .unwrap(),
            [vec![text("Coke")]],
            "proxied: {proxied}"
        );

        // A length-3 embedding is another value type: refused at build.
        let error = write(embedding(&[0.9, 0.1, 0.0]), proxy.semantics.clone()).unwrap_err();
        assert_eq!(
            error.code().as_str(),
            "query_plan_write_value_type",
            "{error:?}"
        );
        drop(proxy);
        drop_database(db).await;
    }
}
