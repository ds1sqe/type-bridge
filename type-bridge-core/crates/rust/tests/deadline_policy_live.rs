//! Public Rust SDK consumer of the shared SDK deadline fixture: a
//! transaction's deadline ends its commit with a typed timeout and phase
//! stamps, and with no deadline a commit waits past the default 60 s.
#[path = "support/purchase_models.rs"]
mod purchase_models;
#[path = "support/step_models.rs"]
mod step_models;

use std::time::{Duration, Instant};
use type_bridge::{
    ConnectionPolicy, DirectConnectionPolicy, ProxyConnectionPolicy, ProxyEndpoint,
    QueryExecutionResourceLimits, QueryTimeout,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires TB_DEADLINE_FIXTURE_DIR and the shared real-TypeDB deadline fixture"]
async fn staged_deadline_none_and_typed_timeout_direct_and_proxy() {
    let dir = std::env::var("TB_DEADLINE_FIXTURE_DIR").expect("fixture directory");
    let http_port: u16 = std::env::var("TYPEDB_HTTP_PORT")
        .expect("TYPEDB_HTTP_PORT")
        .parse()
        .expect("TYPEDB_HTTP_PORT is a port");
    let live: serde_json::Value = serde_json::from_slice(
        &std::fs::read(std::path::Path::new(&dir).join("fixture.json")).unwrap(),
    )
    .unwrap();
    let package = purchase_models::package();
    for transport in ["direct", "proxy"] {
        let entry = &live["entries"][format!("rust-{transport}")];
        let arm = std::path::Path::new(entry["arm"].as_str().unwrap());
        for (timeout, delay) in [(1_000, 2_000), (0, 61_000)] {
            let limits = QueryExecutionResourceLimits {
                timeout_milliseconds: QueryTimeout::from_signed_milliseconds(timeout),
                collect_phase_timestamps: true,
                ..QueryExecutionResourceLimits::default()
            };
            // A handle's `with_limits` only tightens the connection's
            // ceiling, 60 s by default: no deadline is the policy's.
            let policy: ConnectionPolicy = if transport == "direct" {
                DirectConnectionPolicy::new(
                    entry["address"].as_str().unwrap(),
                    entry["database"].as_str().unwrap(),
                    "admin",
                    "password",
                )
                .http_port(http_port)
                .answer_limits(limits)
                .into()
            } else {
                ProxyConnectionPolicy::new(ProxyEndpoint::new(entry["endpoint"].as_str().unwrap()))
                    .answer_limits(limits)
                    .into()
            };
            let connection = package.connect(policy).await.unwrap();
            let mut transaction = connection.write_transaction().await.unwrap();
            let bought = transaction.stage(step_models::purchase("O1")).unwrap();
            std::fs::write(arm, delay.to_string()).unwrap();
            let started = Instant::now();
            let result = transaction.commit().await;
            if timeout != 0 {
                let error = result.unwrap_err();
                assert!(bought.result().is_err());
                // The proxy's signed deadline refusal races the client's
                // own deadline; a dispatched write whose reply did not
                // arrive has an unknown outcome.
                if transport == "proxy" && error.code() == "commit_outcome_unknown" {
                    assert_eq!(
                        error.commit_failure(),
                        Some(type_bridge::CommitFailure::OutcomeUnknown)
                    );
                } else {
                    assert_eq!(error.code(), "transaction_deadline_exceeded");
                    let Some(type_bridge::ErrorDetail::ExecutionTimeline(timeline)) =
                        error.details().get("execution_timeline")
                    else {
                        panic!("deadline refusal carries its timeline: {error:?}")
                    };
                    let host = serde_json::to_value(timeline).unwrap();
                    let stamps = host["stamps"].as_array().unwrap();
                    assert_eq!(stamps[0]["phase"], "fired");
                    assert_eq!(stamps.last().unwrap()["phase"], "failed");
                    assert_eq!(
                        stamps.last().unwrap()["failing_phase"],
                        if transport == "direct" {
                            "fired"
                        } else {
                            "accepted"
                        }
                    );
                    assert!(!stamps.iter().any(|stamp| stamp["phase"] == "db_write"));
                }
                // Let the deliberately held send settle before the next call.
                tokio::time::sleep(Duration::from_millis(2100)).await;
            } else {
                result.unwrap();
                assert!(started.elapsed() > Duration::from_secs(60));
                // The timed-out purchase changed nothing: this one buys.
                assert_eq!(bought.result().unwrap().len(), 1);
            }
            assert!(!arm.exists(), "the relay must actually delay the call");
            transaction.close().unwrap();
        }
    }
}
