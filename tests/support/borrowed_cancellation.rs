//! Shared models evidence for an interrupted caller-owned write.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
use type_bridge_orm::session::TransactionContextState;
use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, QueryResult, TransactionOps};
use type_bridge_orm::{
    AnswerCancellation, Database, OrmError, QueryExecutionDeadline, QueryExecutionResourceLimits,
    TxType, lower_execution_error,
};

#[path = "../../type-bridge-core/crates/orm/tests/support/plan_race.rs"]
mod plan_race;

#[derive(Clone, Default)]
struct PendingWrite {
    signal: AnswerCancellation,
    queries: Arc<AtomicUsize>,
    rollbacks: Arc<AtomicUsize>,
}

impl DriverBackend for PendingWrite {
    fn open_transaction(
        &self,
        _: &str,
        kind: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        assert_eq!(kind, TxType::Write);
        Box::pin(async { Ok(Box::new(self.clone()) as Box<dyn TransactionOps>) })
    }

    fn is_open(&self) -> bool {
        true
    }
}

impl TransactionOps for PendingWrite {
    fn query(&mut self, _: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        Box::pin(async {
            assert_eq!(self.queries.fetch_add(1, Ordering::SeqCst), 0);
            self.signal.cancel();
            std::future::pending().await
        })
    }

    fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        panic!("a cancelled write reached provider commit")
    }

    fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.rollbacks.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { Ok(()) })
    }
}

pub(crate) async fn observe() -> serde_json::Value {
    let provider = PendingWrite::default();
    let db = Database::with_backend(Box::new(provider.clone()), "cancel");
    let tx = db.transaction_context(TxType::Write).await.unwrap();
    let policy = QueryExecutionResourceLimits::default();
    let error = tx
        .execute_plans(
            &[plan_race::touch()],
            &policy,
            &provider.signal,
            QueryExecutionDeadline::for_limits(policy),
        )
        .await
        .unwrap_err();
    let cause = lower_execution_error(error, SdkProviderOperation::Write);
    assert_eq!(cause.code().as_str(), "provider_cancelled");
    assert_eq!(
        tx.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    let retained = tx.rollback_only_cause().await;
    let refused = tx.commit_sdk().await.unwrap_err();
    assert_eq!(refused, cause);
    tx.rollback().await.unwrap();
    assert!(tx.rollback_only_cause().await.is_none());
    tx.close().await.unwrap();
    serde_json::json!({
        "category": cause.category().as_str(),
        "code": cause.code().as_str(),
        "provider_await_woken": provider.queries.load(Ordering::SeqCst) == 1,
        "state": "rollback_only",
        "first_cause_retained": retained.as_ref() == Some(&cause),
        "commit_rejected": refused.code().as_str(),
        "rollback_available": provider.rollbacks.load(Ordering::SeqCst) == 1,
    })
}
