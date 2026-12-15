#![deny(missing_docs)]
//! The staged transaction step statements are queued on: nothing reaches
//! TypeDB until [`Transaction::commit`], which opens one provider
//! transaction, runs every staged statement in order and commits.

use std::marker::PhantomData;

pub(crate) use type_bridge_orm::session::staged::PendingError;
pub use type_bridge_orm::session::staged::{TransactionKind, TransactionOptions};

use crate::schema::Schema;

/// A reusable staged transaction over statements of schema `S`.
///
/// - [`Self::commit`] runs the queue as one atomic provider transaction. A
///   `Read` transaction is closed instead of committed.
/// - [`Self::rollback`] discards the queue and keeps the transaction
///   usable; [`Self::close`] ends it.
///
/// Dropping the transaction discards its queue without committing.
pub struct Transaction<S: Schema> {
    inner: type_bridge_orm::session::staged::Transaction,
    origin: type_bridge_orm::ProjectedQueryOrigin,
    marker: PhantomData<fn() -> S>,
}

impl<S: Schema> std::fmt::Debug for Transaction<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl<S: Schema> Transaction<S> {
    pub(crate) fn new(inner: type_bridge_orm::session::staged::Transaction) -> Self {
        Self {
            inner,
            origin: type_bridge_orm::ProjectedQueryOrigin::remote_unbound(),
            marker: PhantomData,
        }
    }

    pub(crate) fn with_origin(mut self, origin: type_bridge_orm::ProjectedQueryOrigin) -> Self {
        self.origin = origin;
        self
    }

    /// The projection origin models of this transaction are read through.
    pub(crate) fn origin(&self) -> &type_bridge_orm::ProjectedQueryOrigin {
        &self.origin
    }

    /// The ORM transaction the native step layer stages on.
    pub(crate) fn inner_mut(&mut self) -> &mut type_bridge_orm::session::staged::Transaction {
        &mut self.inner
    }

    /// Run every staged plan in order as one provider transaction and
    /// resolve their answers. An empty queue commits nothing.
    ///
    /// # Errors
    ///
    /// Returns the failing plan's index and its typed failure; nothing was
    /// stored unless the failure says the outcome is unknown, as with a
    /// lost proxy reply; then the caller reads the database to find out.
    /// [`Error::commit_failure`](crate::Error::commit_failure) says how a
    /// failed commit ended.
    pub async fn commit(&mut self) -> crate::Result<()> {
        self.inner.commit().await.map_err(crate::Error::from_commit)
    }

    /// Discard the staged plans and keep the transaction usable. Their
    /// pending answers read `transaction_rolled_back`.
    ///
    /// # Errors
    ///
    /// Returns `transaction_closed` after [`Self::close`].
    pub fn rollback(&mut self) -> crate::Result<()> {
        self.inner.rollback().map_err(crate::Error::from_pending)
    }

    /// Discard the staged plans and end the transaction.
    ///
    /// # Errors
    ///
    /// Returns `transaction_closed` when already closed.
    pub fn close(&mut self) -> crate::Result<()> {
        self.inner.close().map_err(crate::Error::from_pending)
    }
}

#[cfg(test)]
mod pending_diagnostic_redaction_tests {
    use super::*;
    #[test]
    fn pending_failure_uses_the_canonical_diagnostic_without_server_text() {
        let error = PendingError::Failed {
            diagnostic: Box::new(
                type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic::commit_failure(
                    type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome::Unknown,
                ),
            ),
            op_index: None,
            message: "signed-server-secret".into(),
            failure: Some(Box::new(
                type_bridge_contract::failure::Failure::Indeterminate { code: None },
            )),
            context: Default::default(),
        };
        assert!(!error.to_string().contains("signed-server-secret"));
        let surfaced = crate::Error::from(error);
        assert!(!surfaced.to_string().contains("signed-server-secret"));
        assert!(!format!("{surfaced:?}").contains("signed-server-secret"));
    }
}
