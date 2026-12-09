//! Primary database connection handle.
//!
//! # Connection Pooling
//!
//! The TypeDB driver manages connection pooling internally — no custom
//! pooling layer is needed. Each [`Database`] instance wraps a single
//! driver that efficiently reuses connections under the hood.
//!
//! To share a `Database` across async tasks, wrap it in `Arc`:
//!
//! This example is ignored because it requires a live TypeDB service and a
//! generated `Person` binding supplied by the consuming schema.
//!
//! ```ignore
//! let db = Arc::new(Database::connect("localhost:1729", "mydb", "admin", "password").await?);
//! let db2 = Arc::clone(&db);
//! tokio::spawn(async move {
//!     let manager = EntityManager::<Person>::from_registry(&db2, registry)?;
//!     manager.all().await.unwrap();
//! });
//! ```

use std::fmt;
use std::net::Ipv6Addr;
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use type_bridge_contract::limits::{QueryLimits, QueryLimitsError};
use type_bridge_contract::query_plan::lint::LintLevels;

use super::backend::AnswerCancellation;
#[cfg(test)]
use super::backend::BoxFuture;
use super::backend::{DriverBackend, GivenRowsSpec, QueryResult, TxType};
use super::context::TransactionContext;
use super::transaction::OwnedTransaction as Transaction;
use crate::_registry::DescriptorRegistry;
use crate::error::Result;
use crate::match_request::selected_result_executor::SelectedResultExecutor;
use crate::match_request::{MatchExecutionLimits, ValidatedMatchRequest, ValidatedMatchResult};
use crate::query_execution_limits::QueryExecutionDeadline;
use crate::query_execution_limits::QueryExecutionResourceLimits;

/// Primary connection handle wrapping a TypeDB driver.
///
/// Provides methods to create transactions and execute raw queries.
/// Use [`EntityManager`](crate::_manager::EntityManager) for typed CRUD.
///
/// `Database` is `Send + Sync`, so it can be shared across tasks via
/// [`Arc`]. The TypeDB driver handles connection pooling internally.
#[derive(Clone)]
pub struct Database {
    pub(super) backend: Arc<dyn DriverBackend>,
    connection_authority: DatabaseConnectionAuthority,
    database_name: String,
    answer_limits: Option<QueryExecutionResourceLimits>,
    query_limits: Option<Arc<QueryLimits>>,
    lints: Option<Arc<LintLevels>>,
}

/// Normalized outcome of creating the one database bound to a connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DatabaseCreateOutcome {
    /// This operation created the database.
    Created,
    /// The database already existed or a concurrent creator won the race.
    AlreadyExists,
}

/// Normalized outcome of deleting the one database bound to a connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DatabaseDeleteOutcome {
    /// This operation observed the database present and established its absence.
    Deleted,
    /// The database was already absent before destructive dispatch.
    AlreadyAbsent,
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct DatabaseExecutionIdentity {
    connection_authority: DatabaseConnectionAuthority,
    database_name: String,
}

impl DatabaseExecutionIdentity {
    pub(crate) fn for_proxy(
        advertisement: &type_bridge_contract::query_remote::RemoteCapabilities,
        scope: &type_bridge_contract::managed_scope::ManagedScopeId,
    ) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"typebridge.orm.proxy-connection-authority/v1\0");
        for component in [
            advertisement.executor().identity(),
            advertisement.executor().epoch(),
        ] {
            digest.update((component.len() as u64).to_be_bytes());
            digest.update(component.as_bytes());
        }
        digest.update(advertisement.reply_key().as_bytes());
        Self {
            connection_authority: DatabaseConnectionAuthority(
                DatabaseConnectionAuthorityKind::Provider(digest.finalize().into()),
            ),
            database_name: scope.as_str().to_owned(),
        }
    }

    #[cfg(test)]
    pub(crate) fn isolated(database_name: impl Into<String>) -> Self {
        Self {
            connection_authority: DatabaseConnectionAuthority::isolated(),
            database_name: database_name.into(),
        }
    }
}

impl fmt::Debug for DatabaseExecutionIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DatabaseExecutionIdentity([REDACTED])")
    }
}

/// Opaque authority proving that database handles target one provider endpoint.
///
/// Direct connections derive this private token from the TypeDB address only;
/// credentials, database names, TLS material, and connection options never
/// contribute. Direct handles compare equal only when that address has the exact
/// same spelling; DNS and loopback aliases intentionally fail closed. Custom
/// backends receive an isolated token by default and must explicitly clone one
/// token across handles that intentionally share a provider authority. The token
/// is not serializable and its debug projection is permanently redacted.
#[derive(Clone)]
pub struct DatabaseConnectionAuthority(DatabaseConnectionAuthorityKind);

#[derive(Clone)]
enum DatabaseConnectionAuthorityKind {
    Provider([u8; 32]),
    Custom(Arc<()>),
}

impl DatabaseConnectionAuthority {
    /// Create one isolated authority token for explicitly paired custom backends.
    ///
    /// Clone this value only for backend handles that are guaranteed by their
    /// owner to reach the same provider. Independently created tokens compare
    /// unequal and therefore fail closed at migration-store construction.
    #[must_use]
    pub fn isolated() -> Self {
        Self(DatabaseConnectionAuthorityKind::Custom(Arc::new(())))
    }

    #[cfg(feature = "typedb")]
    fn for_typedb_address(address: &str) -> Self {
        if !is_identity_safe_provider_address(address) {
            // Released connection constructors continue to pass unusual
            // addresses to the driver unchanged. They simply cannot acquire a
            // reusable V2 migration authority because credential-free provider
            // identity cannot be proven from that spelling.
            return Self::isolated();
        }
        let mut digest = Sha256::new();
        digest.update(b"typebridge.orm.database-connection-authority/v1\0");
        digest.update(address.as_bytes());
        Self(DatabaseConnectionAuthorityKind::Provider(
            digest.finalize().into(),
        ))
    }
}

/// Return whether an address is a credential-free canonical provider endpoint
/// or comma-delimited endpoint list suitable for stable authority derivation.
#[doc(hidden)]
#[must_use]
pub fn is_identity_safe_provider_address(address: &str) -> bool {
    !address.is_empty() && address.split(',').all(identity_safe_provider_endpoint)
}

fn identity_safe_provider_endpoint(endpoint: &str) -> bool {
    let (host_is_valid, port) = if let Some(bracketed) = endpoint.strip_prefix('[') {
        let Some((address, port)) = bracketed.split_once("]:") else {
            return false;
        };
        (
            !address.is_empty()
                && !port.contains(['[', ']', ':'])
                && address.parse::<Ipv6Addr>().is_ok(),
            port,
        )
    } else {
        let Some((host, port)) = endpoint.rsplit_once(':') else {
            return false;
        };
        let host = host.strip_suffix('.').unwrap_or(host);
        (
            !host.is_empty()
                && host.len() <= 253
                && !host.contains(['[', ']', ':'])
                && host.split('.').all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && label
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                        && label
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_alphanumeric)
                        && label
                            .as_bytes()
                            .last()
                            .is_some_and(u8::is_ascii_alphanumeric)
                }),
            port,
        )
    };
    host_is_valid
        && !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|port| port != 0)
}

impl PartialEq for DatabaseConnectionAuthority {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (
                DatabaseConnectionAuthorityKind::Provider(left),
                DatabaseConnectionAuthorityKind::Provider(right),
            ) => left == right,
            (
                DatabaseConnectionAuthorityKind::Custom(left),
                DatabaseConnectionAuthorityKind::Custom(right),
            ) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }
}

impl Eq for DatabaseConnectionAuthority {}

impl fmt::Debug for DatabaseConnectionAuthority {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DatabaseConnectionAuthority([REDACTED])")
    }
}

impl Database {
    /// Select the immutable query policy for this connection and inherited transactions.
    ///
    /// Defaults remain the native staged limits. Every dimension is independently configurable.
    /// # Errors
    /// Returns an unsupported query-limit value before any provider I/O.
    pub fn with_query_limits(
        mut self,
        limits: QueryLimits,
    ) -> std::result::Result<Self, QueryLimitsError> {
        let limits = limits.validate_plan()?;
        self.query_limits = (limits != QueryLimits::PLAN).then(|| Arc::new(limits));
        Ok(self)
    }

    /// Effective query policy captured by this connection.
    #[must_use]
    pub fn query_limits(&self) -> QueryLimits {
        self.query_limits
            .as_deref()
            .copied()
            .unwrap_or(QueryLimits::PLAN)
    }

    pub(crate) fn shared_query_limits(&self) -> Option<&Arc<QueryLimits>> {
        self.query_limits.as_ref()
    }

    /// Connect one verified generated package through the canonical bounded
    /// direct-connection policy.
    #[cfg(feature = "typedb")]
    #[doc(hidden)]
    pub async fn connect_direct(
        installed: &crate::InstalledRuntimeProjection,
        policy: &super::direct_connection::DirectConnectionPolicy,
        cancellation: AnswerCancellation,
    ) -> std::result::Result<Self, type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic>
    {
        let prepared =
            super::direct_connection::prepare_direct_connection(installed, policy, &cancellation)?;
        Self::connect_prepared_secure_with_control(
            &prepared.endpoint,
            &prepared.database,
            &prepared.username,
            &prepared.password,
            prepared.transport,
            prepared.connection_limits,
            prepared.answer_limits,
            prepared.deadline,
            cancellation,
        )
        .await
        .map_err(super::direct_connection::lower_secure_connect_error)
        .map(|mut database| {
            database.query_limits = prepared.query_limits;
            database
        })
    }

    /// Create a Database with a custom backend (for testing).
    pub fn with_backend(backend: Box<dyn DriverBackend>, database_name: impl Into<String>) -> Self {
        Self::with_backend_authority(
            backend,
            database_name,
            DatabaseConnectionAuthority::isolated(),
        )
    }

    /// Create a database with an explicitly shared custom-backend authority.
    ///
    /// This additive constructor is intended for V2 migration embedders and
    /// tests that own both backend handles. Passing the same cloned authority
    /// is an assertion that both handles reach the same provider endpoint;
    /// [`Self::with_backend`] deliberately gives every handle a distinct token.
    pub fn with_backend_authority(
        backend: Box<dyn DriverBackend>,
        database_name: impl Into<String>,
        connection_authority: DatabaseConnectionAuthority,
    ) -> Self {
        Self {
            backend: Arc::from(backend),
            connection_authority,
            database_name: database_name.into(),
            answer_limits: None,
            query_limits: None,
            lints: None,
        }
    }

    /// Create a custom-backend database bound to an immutable answer ceiling.
    ///
    /// The custom-backend counterpart of a controlled connection: every
    /// operation on this handle and every transaction it opens runs under
    /// `answer_limits`, exactly as on [`Self::connect_direct`].
    #[doc(hidden)]
    pub fn with_backend_answer_limits(
        backend: Box<dyn DriverBackend>,
        database_name: impl Into<String>,
        answer_limits: QueryExecutionResourceLimits,
    ) -> Self {
        Self {
            answer_limits: Some(answer_limits.effective()),
            ..Self::with_backend(backend, database_name)
        }
    }

    /// Connect to a TypeDB server with default [`ConnectOptions`].
    ///
    /// Permanent convenience wrapper over [`Self::connect_with_options`] for
    /// the common case (HTTP probe on the default port, no TLS).
    ///
    /// [`ConnectOptions`]: super::real_driver::ConnectOptions
    #[cfg(feature = "typedb")]
    pub async fn connect(
        address: &str,
        database: &str,
        username: &str,
        password: &str,
    ) -> Result<Self> {
        Self::connect_with_options(
            address,
            database,
            username,
            password,
            super::real_driver::ConnectOptions::default(),
        )
        .await
    }

    /// Connect to a TypeDB server with explicit [`crate::ConnectOptions`].
    #[cfg(feature = "typedb")]
    pub async fn connect_with_options(
        address: &str,
        database: &str,
        username: &str,
        password: &str,
        options: super::real_driver::ConnectOptions,
    ) -> Result<Self> {
        let backend =
            super::real_driver::RealBackend::connect(address, username, password, options).await?;
        Ok(Self {
            backend: Arc::new(backend),
            connection_authority: DatabaseConnectionAuthority::for_typedb_address(address),
            database_name: database.to_string(),
            answer_limits: None,
            query_limits: None,
            lints: None,
        })
    }

    /// Connect to a TypeDB server with an explicit typed TLS policy.
    ///
    /// Unlike the released [`Self::connect_with_options`] adapter, this entry
    /// point can select a custom root CA and preserves typed pre-I/O TLS
    /// configuration failures for language bindings.
    #[cfg(feature = "typedb")]
    pub async fn connect_secure_with_options(
        address: &str,
        database: &str,
        username: &str,
        password: &str,
        options: super::real_driver::SecureConnectOptions,
    ) -> super::real_driver::SecureResult<Self> {
        let backend =
            super::real_driver::RealBackend::connect_secure(address, username, password, options)
                .await?;
        Ok(Self {
            backend: Arc::new(backend),
            connection_authority: DatabaseConnectionAuthority::for_typedb_address(address),
            database_name: database.to_string(),
            answer_limits: None,
            query_limits: None,
            lints: None,
        })
    }

    /// Connect with trust material prepared before credential resolution.
    #[cfg(feature = "typedb")]
    #[doc(hidden)]
    pub async fn connect_prepared_secure_with_options(
        address: &str,
        database: &str,
        username: &str,
        password: &str,
        options: super::real_driver::PreparedSecureConnectOptions,
    ) -> super::real_driver::SecureResult<Self> {
        let backend = super::real_driver::RealBackend::connect_prepared_secure(
            address, username, password, options,
        )
        .await?;
        Ok(Self {
            backend: Arc::new(backend),
            connection_authority: DatabaseConnectionAuthority::for_typedb_address(address),
            database_name: database.to_string(),
            answer_limits: None,
            query_limits: None,
            lints: None,
        })
    }

    /// Connect through prepared trust using one common bounded invocation.
    ///
    /// The caller must capture `deadline` before any credential resolution or
    /// provider work. Only connection-applicable dimensions of `limits` are
    /// forwarded: items, bytes, and statements. Graph, attribute, collection,
    /// and role ceilings remain uncharged because opening a connection
    /// performs none of that work. `answer_limits` becomes the immutable
    /// answer ceiling of the returned handle and every transaction it opens.
    #[cfg(feature = "typedb")]
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub async fn connect_prepared_secure_with_control(
        address: &str,
        database: &str,
        username: &str,
        password: &str,
        options: super::real_driver::PreparedSecureConnectOptions,
        limits: QueryExecutionResourceLimits,
        answer_limits: QueryExecutionResourceLimits,
        deadline: QueryExecutionDeadline,
        cancellation: AnswerCancellation,
    ) -> super::real_driver::SecureResult<Self> {
        let limits = limits.effective();
        let control = type_bridge_typedb_runtime::RuntimeConnectionControl::new(
            limits.items,
            limits.bytes,
            limits.statement_limit(),
            deadline.instant(),
            type_bridge_typedb_runtime::RuntimeAnswerCancellation::from_shared(
                cancellation.shared(),
            ),
        );
        Self::connect_prepared_secure_with_options(
            address,
            database,
            username,
            password,
            options.with_connection_control(control),
        )
        .await
        .map(|database| Self {
            answer_limits: Some(answer_limits.effective()),
            ..database
        })
    }

    /// A handle over the same connection whose operations run under
    /// `limits` within this handle's own ceiling: a limit looser than the
    /// ceiling (or than the direct defaults, without one) is clamped to it.
    #[must_use]
    pub fn with_answer_limits(&self, limits: QueryExecutionResourceLimits) -> Self {
        let ceiling = self.answer_limits.unwrap_or_default();
        Self {
            answer_limits: Some(limits.constrained_by(ceiling)),
            ..self.clone()
        }
    }

    /// A handle over the same connection whose statements are staged under
    /// `lints`: each lint found in a statement is allowed, warned or denied
    /// at the level these give its code.
    #[must_use]
    pub fn with_lints(&self, lints: LintLevels) -> Self {
        Self {
            lints: Some(Arc::new(lints)),
            ..self.clone()
        }
    }

    /// The lint levels this handle stages statements under.
    #[must_use]
    pub fn lints(&self) -> &LintLevels {
        self.lints
            .as_deref()
            .unwrap_or(&type_bridge_contract::query_plan::lint::DEFAULT_LINT_LEVELS)
    }

    /// Create a deferred transaction. No provider transaction opens until commit.
    /// It stages statements under this handle's lint levels unless
    /// `options` set its own.
    pub fn transaction(
        &self,
        mut options: super::staged::TransactionOptions,
    ) -> super::staged::Transaction {
        if options.lints.is_none() {
            options.lints.clone_from(&self.lints);
        }
        if let Some(ceiling) = self.answer_limits {
            let bounds = &mut options.answer_limits;
            bounds.answer.max_items = bounds.answer.max_items.min(ceiling.items);
            bounds.answer.max_bytes = bounds.answer.max_bytes.min(ceiling.bytes);
            bounds.max_graph_nodes = bounds.max_graph_nodes.min(ceiling.graph_nodes);
            bounds.max_attribute_values = bounds.max_attribute_values.min(ceiling.attribute_values);
            bounds.max_collection_members = bounds
                .max_collection_members
                .min(ceiling.collection_members);
            bounds.max_role_players = bounds.max_role_players.min(ceiling.role_players);
            options.collect_phase_timestamps |= ceiling.collect_phase_timestamps;
            options.timeout = Some(
                options
                    .timeout
                    .unwrap_or(ceiling.timeout_milliseconds)
                    .constrained_by(ceiling.timeout_milliseconds),
            );
        }
        super::staged::Transaction::new(self.clone(), options)
    }

    pub(crate) async fn open_eager(
        &self,
        kind: super::staged::TransactionKind,
        options: super::staged::TransactionOptions,
    ) -> Result<super::eager::EagerTransaction> {
        super::eager::EagerTransaction::open(self, kind, options).await
    }

    /// Open a read transaction.
    pub async fn read_transaction(&self) -> Result<Transaction> {
        let eager = self
            .open_eager(
                super::staged::TransactionKind::Read,
                super::staged::TransactionOptions::default(),
            )
            .await?;
        Ok(Transaction::from_eager(eager))
    }

    /// Open a write transaction.
    pub async fn write_transaction(&self) -> Result<Transaction> {
        let eager = self
            .open_eager(
                super::staged::TransactionKind::Write,
                super::staged::TransactionOptions::default(),
            )
            .await?;
        Ok(Transaction::from_eager(eager))
    }

    /// Open a bounded read-capable transaction whose schema cannot change
    /// until the transaction closes.
    ///
    /// This V2-only admission seam is intentionally distinct from
    /// [`Self::read_transaction`]. Backends that cannot prove schema exclusion
    /// reject it instead of approximating the guarantee with observations.
    #[doc(hidden)]
    pub async fn schema_fenced_read_transaction(
        &self,
        timeout: Duration,
    ) -> Result<(Transaction, String)> {
        let (eager, schema) = super::eager::EagerTransaction::open_fenced(
            self.backend.as_ref(),
            &self.database_name,
            timeout,
            self.server_version(),
        )
        .await?;
        Ok((Transaction::from_eager(eager), schema))
    }

    /// Open an owned schema transaction.
    ///
    /// Migration coordinators use this form to execute bounded assertions and
    /// an ordered schema statement group before one explicit commit.
    pub async fn schema_transaction(&self) -> Result<Transaction> {
        let eager = self
            .open_eager(
                super::staged::TransactionKind::Schema,
                super::staged::TransactionOptions::default(),
            )
            .await?;
        Ok(Transaction::from_eager(eager))
    }

    /// Create a shared [`TransactionContext`] for grouping operations.
    ///
    /// The transaction inherits this handle's answer ceiling.
    pub async fn transaction_context(&self, tx_type: TxType) -> Result<TransactionContext> {
        self.open_transaction_context(tx_type, self.answer_limits)
            .await
    }

    /// Create a [`TransactionContext`] whose answer ceiling is `limits`
    /// tightened by this handle's ceiling.
    ///
    /// A transaction can narrow, never widen, its connection's ceiling.
    #[doc(hidden)]
    pub async fn transaction_context_with_answer_limits(
        &self,
        tx_type: TxType,
        limits: QueryExecutionResourceLimits,
    ) -> Result<TransactionContext> {
        let answer_limits = match self.answer_limits {
            Some(ceiling) => limits.constrained_by(ceiling),
            None => limits.effective(),
        };
        self.open_transaction_context(tx_type, Some(answer_limits))
            .await
    }

    async fn open_transaction_context(
        &self,
        tx_type: TxType,
        answer_limits: Option<QueryExecutionResourceLimits>,
    ) -> Result<TransactionContext> {
        let capabilities = self.backend.match_capabilities();
        let tx = self
            .open_eager(tx_type.into(), super::staged::TransactionOptions::default())
            .await?;
        Ok(self.context_from_eager(tx, tx_type, capabilities, answer_limits))
    }

    pub(crate) fn context_from_owned(
        &self,
        tx: super::eager::EagerTransaction,
    ) -> TransactionContext {
        let tx_type = tx.tx_type();
        self.context_from_eager(
            tx,
            tx_type,
            self.backend.match_capabilities(),
            self.answer_limits,
        )
    }

    fn context_from_eager(
        &self,
        tx: super::eager::EagerTransaction,
        tx_type: TxType,
        capabilities: crate::match_request::CapabilitySet,
        answer_limits: Option<QueryExecutionResourceLimits>,
    ) -> TransactionContext {
        TransactionContext::new(
            tx,
            tx_type,
            capabilities,
            self.server_version(),
            self.execution_identity(),
            answer_limits,
        )
        .with_query_limits(self.query_limits.clone())
        .with_lints(self.lints.clone())
    }

    /// Execute read-only plans in one read transaction, then close without
    /// committing. One answer policy and absolute deadline cover the stack;
    /// normalized answers have the same representation as staged replies.
    pub fn execute_plans(
        &self,
        plans: &[type_bridge_contract::query_plan::QueryPlan],
        limits: &QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> impl std::future::Future<Output = Result<Vec<super::staged::PlanAnswer>>> {
        self.execute_read_program(
            crate::execution_program::ExecutionProgram::Bound(plans),
            limits,
            cancellation,
            deadline,
        )
    }

    pub(crate) fn execute_read_program(
        &self,
        program: crate::execution_program::ExecutionProgram<'_>,
        limits: &QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> impl std::future::Future<Output = Result<Vec<super::staged::PlanAnswer>>> {
        use tracing::Instrument;
        let collect = limits.collect_phase_timestamps
            || self
                .answer_limits
                .is_some_and(|policy| policy.collect_phase_timestamps);
        let span = tracing::debug_span!(target: "type_bridge.plan", "type_bridge.plan.execute", transport = "direct");
        crate::execution_phases::observe_orm(
            deadline.started(),
            collect,
            self.execute_plans_inner(program, limits, cancellation, deadline),
        )
        .instrument(span)
    }

    #[allow(
        clippy::manual_async_fn,
        reason = "avoid duplicate async argument captures in manager futures"
    )]
    fn execute_plans_inner(
        &self,
        program: crate::execution_program::ExecutionProgram<'_>,
        limits: &QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> impl std::future::Future<Output = Result<Vec<super::staged::PlanAnswer>>> {
        async move {
            use crate::match_request::selected_result_executor::{
                ExecutionBudget, catch_execution_unwind, close_after_execution_panic,
                finish_failed_execution_close,
            };
            for plan in program.plans() {
                crate::query_plan_exec::check_provider(plan, self.server_version())
                    .map_err(crate::query_plan_exec::plan_diagnostic_error)?;
            }
            limits
                .validate()
                .map_err(|_| crate::query_plan_exec::invalid_answer_limits())?;
            let policy = self
                .answer_limits
                .map_or(*limits, |ceiling| limits.constrained_by(ceiling));
            let deadline = deadline.earliest(crate::QueryExecutionDeadline::for_limits(policy));
            let limits =
                crate::query_plan_exec::plan_answer_limits(policy, cancellation, deadline)?;
            super::backend::BoundedAnswerReader::new(limits.answer.clone()).check_before_read()?;
            let lifecycle = ExecutionBudget {
                deadline: limits.answer.deadline,
                cancellation: cancellation.clone(),
            };
            let mut transaction = lifecycle.await_provider(self.read_transaction()).await?;
            crate::execution_phases::record(
                type_bridge_contract::execution_timeline::ExecutionPhase::Accepted,
            );
            crate::execution_phases::record(
                type_bridge_contract::execution_timeline::ExecutionPhase::ExecutionStarted,
            );
            let result = catch_execution_unwind(
                crate::query_plan_exec::execute_plan_stack_counted::<false>(
                    transaction.provider_mut()?,
                    self.lower_options(),
                    program,
                    policy,
                    cancellation,
                    deadline,
                    None,
                    None,
                ),
            )
            .await;
            match result {
                Err(payload) => {
                    close_after_execution_panic(transaction).await;
                    std::panic::resume_unwind(payload)
                }
                Ok(Err(error)) => {
                    if let Some(Err(close_error)) = finish_failed_execution_close(transaction).await
                    {
                        tracing::warn!(%close_error, "plan execution transaction cleanup failed");
                    }
                    Err(error)
                }
                Ok(Ok((answers, _))) => {
                    crate::execution_phases::record(
                        type_bridge_contract::execution_timeline::ExecutionPhase::BeforeCommit,
                    );
                    lifecycle.await_cleanup(transaction.close()).await?;
                    Ok(answers)
                }
            }
        }
    }

    /// Execute one validated selected-row request in an owned read transaction.
    pub async fn execute_match(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
    ) -> Result<ValidatedMatchResult> {
        self.execute_match_with_limits(registry, validated, MatchExecutionLimits::default())
            .await
    }

    /// Execute one validated selected-row request with caller-tightened limits.
    pub async fn execute_match_with_limits(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
        limits: MatchExecutionLimits,
    ) -> Result<ValidatedMatchResult> {
        SelectedResultExecutor::new(registry, self.backend.match_capabilities(), limits)
            .execute_compatible_owned(self, validated)
            .await
    }

    /// Get the database name.
    pub fn database_name(&self) -> &str {
        &self.database_name
    }

    /// Bind the reserved migration journal name through this exact backend.
    ///
    /// The returned handle shares provider authority, transport lifecycle, and
    /// immutable answer limits with this handle. It cannot select an arbitrary
    /// application database name and performs no provider I/O.
    #[doc(hidden)]
    #[must_use]
    pub fn derived_journal_database(&self) -> Self {
        self.derived_control_database(
            type_bridge_contract::reserved::TYPEBRIDGE_JOURNAL_DATABASE_SUFFIX,
        )
    }

    /// Bind the frozen pre-3.0 journal through this backend for read-only import.
    #[doc(hidden)]
    #[must_use]
    pub fn derived_legacy_journal_database(&self) -> Self {
        self.derived_control_database(type_bridge_contract::reserved::IMPORT_LEGACY_JOURNAL_SUFFIX)
    }

    fn derived_control_database(&self, suffix: &str) -> Self {
        Self {
            backend: Arc::clone(&self.backend),
            connection_authority: self.connection_authority.clone(),
            database_name: format!("{}{suffix}", self.database_name),
            answer_limits: self.answer_limits,
            query_limits: self.query_limits.clone(),
            lints: self.lints.clone(),
        }
    }

    /// Return the immutable generated direct-connection answer ceiling.
    #[doc(hidden)]
    #[must_use]
    pub const fn answer_limits(&self) -> Option<QueryExecutionResourceLimits> {
        self.answer_limits
    }

    pub(crate) fn execution_identity(&self) -> DatabaseExecutionIdentity {
        DatabaseExecutionIdentity {
            connection_authority: self.connection_authority.clone(),
            database_name: self.database_name.clone(),
        }
    }

    /// Return whether another handle carries the same opaque provider authority.
    #[must_use]
    pub fn shares_connection_authority_with(&self, other: &Self) -> bool {
        self.connection_authority == other.connection_authority
    }

    /// Check if the underlying connection is alive.
    pub fn is_connected(&self) -> bool {
        self.backend.is_open()
    }

    /// Explicitly close this database's provider connection.
    ///
    /// This is idempotent, makes provider admission terminal, and dispatches
    /// the backend's shutdown request. A backend may retain worker resources
    /// until its final shared lease is released.
    pub fn close(&self) -> Result<()> {
        self.backend.close_connection()
    }

    /// The server version detected at connect time, when known.
    ///
    /// `None` for backends without a version gate and whenever the negotiated
    /// connection path produced no authoritative server identity.
    pub fn server_version(&self) -> Option<type_bridge_core_lib::version::Version> {
        self.backend.server_version()
    }

    /// Version-gate schema DDL that uses `@doc`/`@meta` annotations.
    ///
    /// When the TypeQL uses schema annotations (TypeDB 3.12+) and the detected
    /// server version predates 3.12, fail with an actionable versioned error
    /// instead of letting the server produce a syntax error. When a custom
    /// backend cannot report a server version, the DDL is sent as-is and the
    /// backend decides.
    pub fn check_schema_annotation_support(&self, typeql: &str) -> Result<()> {
        crate::_schema::annotations::check_schema_annotation_support(typeql, self.server_version())
    }

    /// Whether both the connected server and the active negotiated provider
    /// support `given`-stage parameterized queries.
    ///
    /// `false` when the server predates 3.12 or its version is unknown. Callers
    /// with a per-row fallback should use it in both cases.
    pub fn supports_given_stage(&self) -> bool {
        backend_supports_given_stage(self.backend.as_ref())
    }

    pub(crate) fn captured_given_transport(&self) -> bool {
        self.backend.supports_given_rows()
    }

    /// How a plan lowers for this connection's server and provider.
    pub(crate) fn lower_options(&self) -> crate::execution_program::LowerOptions {
        crate::execution_program::LowerOptions::for_server(
            self.supports_given_stage(),
            self.server_version().as_ref(),
        )
    }

    /// Version-gate a `given`-stage query.
    ///
    /// When the detected server version predates 3.12, fail with an
    /// actionable versioned error instead of a server-side parse error.
    /// The server feature and negotiated provider transport are checked
    /// separately. A custom backend without given-row transport fails before
    /// opening a transaction instead of receiving an unsupported payload.
    pub fn check_given_stage_support(&self) -> Result<()> {
        use type_bridge_core_lib::version::{Feature, check_feature_supported};

        let Some(server) = self.server_version() else {
            return Err(crate::error::OrmError::QueryExecution(
                "given-stage support cannot be proven because the server version is unknown".into(),
            ));
        };
        check_feature_supported(Feature::GivenStage, &server)
            .map_err(crate::error::OrmError::UnsupportedVersion)?;
        if !self.backend.supports_given_rows() {
            return Err(crate::error::OrmError::QueryExecution(
                "given-stage input rows require a provider that transports rows; the connected server supports the syntax but the negotiated provider cannot transport rows"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Return whether this database exists on the connected TypeDB server.
    pub async fn database_exists(&self) -> Result<bool> {
        self.backend.database_exists(&self.database_name).await
    }

    /// Create this database if it does not already exist.
    pub async fn create_database(&self) -> Result<()> {
        self.create_database_outcome().await?;
        Ok(())
    }

    /// Create the bound database and return a race-normalized outcome.
    pub async fn create_database_outcome(&self) -> Result<DatabaseCreateOutcome> {
        if self.database_exists().await? {
            return Ok(DatabaseCreateOutcome::AlreadyExists);
        }
        match self.backend.create_database(&self.database_name).await {
            Ok(()) => Ok(DatabaseCreateOutcome::Created),
            Err(error) => match self.database_exists().await {
                Ok(true) => Ok(DatabaseCreateOutcome::AlreadyExists),
                Ok(false) | Err(_) => Err(error),
            },
        }
    }

    /// Delete this database if it exists.
    pub async fn delete_database(&self) -> Result<()> {
        self.delete_database_outcome().await?;
        Ok(())
    }

    /// Delete a standalone database and return a race-normalized outcome.
    ///
    /// Refuse when its reserved companion exists: only the owner-verified pair
    /// administration path may remove a managed database and its journal.
    ///
    /// The database administration API cannot atomically check another database
    /// and delete this one. Serialize standalone deletion with a first migration
    /// apply, which could create its journal after this absence check.
    pub async fn delete_database_outcome(&self) -> Result<DatabaseDeleteOutcome> {
        let journal = self.derived_journal_database();
        if journal.database_exists().await? {
            return Err(crate::error::OrmError::QueryExecution(format!(
                "refusing to delete {} while companion journal {} exists; use generated-package connect() and plan_database_delete() to verify and delete the owned pair",
                self.database_name,
                journal.database_name()
            )));
        }
        if !self.database_exists().await? {
            return Ok(DatabaseDeleteOutcome::AlreadyAbsent);
        }
        match self.backend.delete_database(&self.database_name).await {
            Ok(()) => Ok(DatabaseDeleteOutcome::Deleted),
            Err(error) => match self.database_exists().await {
                Ok(false) => Ok(DatabaseDeleteOutcome::Deleted),
                Ok(true) | Err(_) => Err(error),
            },
        }
    }

    /// Export the database schema as TypeQL text.
    pub async fn schema_text(&self) -> Result<String> {
        self.backend.schema_text(&self.database_name).await
    }

    /// Wrap this database in an `Arc` for sharing across async tasks.
    pub fn into_shared(self) -> Arc<Self> {
        Arc::new(self)
    }

    /// Execute a raw TypeQL query, auto-managing the transaction lifecycle.
    ///
    /// Opens a new transaction, executes the query, and commits if the
    /// transaction type is `Write` or `Schema`.
    #[tracing::instrument(skip(self, typeql), fields(db = %self.database_name))]
    pub async fn execute_raw(&self, typeql: &str, tx_type: TxType) -> Result<QueryResult> {
        if tx_type == TxType::Schema {
            self.check_schema_annotation_support(typeql)?;
        }
        self.execute_staged(
            super::staged::StagedQuery::new(typeql, tx_type != TxType::Read),
            tx_type,
        )
        .await
    }

    async fn execute_staged(
        &self,
        query: super::staged::StagedQuery,
        kind: TxType,
    ) -> Result<QueryResult> {
        let limits = super::backend::BoundedAnswerLimits {
            max_items: u64::MAX,
            max_bytes: u64::MAX,
            ..Default::default()
        };
        let options = super::staged::TransactionOptions::default()
            .with_kind(kind.into())
            .with_never_commit(kind == TxType::Read)
            .with_answer_limits(limits);
        let mut transaction = self.transaction(options);
        let answer = transaction
            .stage(query)
            .map_err(|error| crate::error::OrmError::Transaction(error.to_string()))?;
        transaction
            .commit()
            .await
            .map_err(|error| (*error.error).into_orm_error())?;
        answer
            .get()
            .map(|answer| (*answer).clone())
            .map_err(|error| crate::error::OrmError::Transaction(error.to_string()))
    }

    /// Execute a `given`-stage TypeQL query over input rows, auto-managing
    /// the transaction lifecycle.
    ///
    /// One compiled pipeline runs over every input row; rows travel through
    /// the driver API, never the query string. Version-gated via
    /// [`Self::check_given_stage_support`] before any transaction is opened.
    #[tracing::instrument(skip(self, typeql, rows), fields(db = %self.database_name))]
    pub async fn execute_with_rows(
        &self,
        typeql: &str,
        tx_type: TxType,
        rows: GivenRowsSpec,
    ) -> Result<QueryResult> {
        if tx_type == TxType::Schema {
            self.check_schema_annotation_support(typeql)?;
        }
        self.check_given_stage_support()?;
        self.execute_staged(
            super::staged::StagedQuery::new(typeql, tx_type != TxType::Read).with_rows(rows),
            tx_type,
        )
        .await
    }
}

/// Whether the backend's transport and server both carry the `given` stage.
pub(crate) fn backend_supports_given_stage(backend: &dyn DriverBackend) -> bool {
    given_stage_supported(backend.server_version(), backend.supports_given_rows())
}

pub(super) fn given_stage_supported(
    version: Option<type_bridge_core_lib::version::Version>,
    transport: bool,
) -> bool {
    use type_bridge_core_lib::version::{Feature, check_feature_supported};
    transport
        && version
            .is_some_and(|server| check_feature_supported(Feature::GivenStage, &server).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use type_bridge_contract::error_code::ErrorCode;

    use crate::error::OrmError;

    struct LifecycleBackend {
        exists: AtomicBool,
        journal_exists: bool,
        fail_create_after_effect: bool,
        fail_delete_after_effect: bool,
    }

    impl DriverBackend for LifecycleBackend {
        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn super::super::backend::TransactionOps>>> {
            Box::pin(async { Err(OrmError::Connection("unused fixture transaction".into())) })
        }

        fn is_open(&self) -> bool {
            true
        }

        fn database_exists(&self, database: &str) -> BoxFuture<'_, Result<bool>> {
            let exists = if database == "bound-database" {
                self.exists.load(Ordering::SeqCst)
            } else {
                database == "bound-database__tb_journal" && self.journal_exists
            };
            Box::pin(async move { Ok(exists) })
        }

        fn create_database(&self, _database: &str) -> BoxFuture<'_, Result<()>> {
            Box::pin(async {
                self.exists.store(true, Ordering::SeqCst);
                if self.fail_create_after_effect {
                    Err(OrmError::Connection("simulated concurrent create".into()))
                } else {
                    Ok(())
                }
            })
        }

        fn delete_database(&self, _database: &str) -> BoxFuture<'_, Result<()>> {
            Box::pin(async {
                self.exists.store(false, Ordering::SeqCst);
                if self.fail_delete_after_effect {
                    Err(OrmError::Connection("simulated concurrent delete".into()))
                } else {
                    Ok(())
                }
            })
        }
    }

    fn lifecycle_database(
        exists: bool,
        fail_create_after_effect: bool,
        fail_delete_after_effect: bool,
    ) -> Database {
        Database::with_backend(
            Box::new(LifecycleBackend {
                exists: AtomicBool::new(exists),
                journal_exists: false,
                fail_create_after_effect,
                fail_delete_after_effect,
            }),
            "bound-database",
        )
    }

    #[test]
    fn derived_journal_binding_retains_exact_provider_authority() {
        let database = lifecycle_database(false, false, false);
        let journal = database.derived_journal_database();

        assert_eq!(journal.database_name(), "bound-database__tb_journal");
        assert!(database.shares_connection_authority_with(&journal));
        let legacy = database.derived_legacy_journal_database();
        assert_eq!(
            legacy.database_name(),
            format!(
                "bound-database{}",
                type_bridge_contract::reserved::IMPORT_LEGACY_JOURNAL_SUFFIX
            )
        );
        assert!(database.shares_connection_authority_with(&legacy));
    }

    #[tokio::test]
    async fn bound_administration_outcomes_are_idempotent_and_race_normalized() {
        let database = lifecycle_database(false, false, false);
        assert_eq!(
            database.create_database_outcome().await.unwrap(),
            DatabaseCreateOutcome::Created
        );
        assert_eq!(
            database.create_database_outcome().await.unwrap(),
            DatabaseCreateOutcome::AlreadyExists
        );
        assert_eq!(
            database.delete_database_outcome().await.unwrap(),
            DatabaseDeleteOutcome::Deleted
        );
        assert_eq!(
            database.delete_database_outcome().await.unwrap(),
            DatabaseDeleteOutcome::AlreadyAbsent
        );

        let concurrent_create = lifecycle_database(false, true, false);
        assert_eq!(
            concurrent_create.create_database_outcome().await.unwrap(),
            DatabaseCreateOutcome::AlreadyExists
        );
        let concurrent_delete = lifecycle_database(true, false, true);
        assert_eq!(
            concurrent_delete.delete_database_outcome().await.unwrap(),
            DatabaseDeleteOutcome::Deleted
        );
    }

    #[tokio::test]
    async fn bare_delete_refuses_a_companion_before_deleting_either_member() {
        for exists in [true, false] {
            let database = Database::with_backend(
                Box::new(LifecycleBackend {
                    exists: AtomicBool::new(exists),
                    journal_exists: true,
                    fail_create_after_effect: false,
                    fail_delete_after_effect: false,
                }),
                "bound-database",
            );
            let error = database
                .delete_database_outcome()
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains("bound-database__tb_journal"));
            assert!(
                error.contains("generated-package connect()")
                    && error.contains("plan_database_delete")
            );
            assert_eq!(database.database_exists().await.unwrap(), exists);
            assert!(
                database
                    .derived_journal_database()
                    .database_exists()
                    .await
                    .unwrap()
            );
        }
    }

    #[cfg(feature = "typedb")]
    #[test]
    fn connection_authority_is_opaque_redacted_and_exact() {
        const SENTINEL: &str = "TB_AUTHORITY_SECRET_31d7";
        let first = DatabaseConnectionAuthority::for_typedb_address("provider.example:1729");
        let same = DatabaseConnectionAuthority::for_typedb_address("provider.example:1729");
        let different = DatabaseConnectionAuthority::for_typedb_address("provider.example:1730");

        assert_eq!(first, same);
        assert_ne!(first, different);
        let rendered = format!("{first:?}");
        assert_eq!(rendered, "DatabaseConnectionAuthority([REDACTED])");
        assert!(!rendered.contains(SENTINEL));
        assert!(!rendered.contains("provider.example"));

        let unsafe_address = format!("admin:{SENTINEL}@provider.example:1729");
        let unsafe_first = DatabaseConnectionAuthority::for_typedb_address(&unsafe_address);
        let unsafe_second = DatabaseConnectionAuthority::for_typedb_address(&unsafe_address);
        assert_ne!(unsafe_first, unsafe_second);
        assert!(!format!("{unsafe_first:?}").contains(SENTINEL));

        let isolated = DatabaseConnectionAuthority::isolated();
        assert_eq!(isolated, isolated.clone());
        assert_ne!(isolated, DatabaseConnectionAuthority::isolated());
    }

    #[test]
    fn public_identity_safe_address_validator_reuses_authority_grammar() {
        for valid in [
            "provider.example:1729",
            "provider.example:1729,backup.example:1730",
            "[2001:db8::1]:1729",
        ] {
            assert!(is_identity_safe_provider_address(valid), "{valid}");
        }
        for invalid in [
            "",
            "typedb://provider.example:1729",
            "admin@provider.example:1729",
            " provider.example:1729",
            "provider.example:0",
        ] {
            assert!(!is_identity_safe_provider_address(invalid), "{invalid}");
        }
    }

    #[cfg(feature = "typedb")]
    #[tokio::test]
    async fn controlled_prepared_connect_forwards_common_pre_dispatch_cancellation() {
        const SENTINEL: &str = "TB_ORM_CONTROLLED_CONNECT_SECRET";
        let options = {
            let mut options = super::super::real_driver::SecureConnectOptions::default();
            options.http_port = 8123;
            options.tls_mode = super::super::real_driver::TlsMode::Disabled;
            options.server_version = Some(type_bridge_core_lib::version::Version::new(3, 16, 0));
            options
        }
        .prepare_transport()
        .expect("prepare credential-free transport before controlled connect");
        let limits = QueryExecutionResourceLimits::default();
        let deadline = QueryExecutionDeadline::for_limits(limits);
        let cancellation = AnswerCancellation::default();
        cancellation.cancel();

        let error = Database::connect_prepared_secure_with_control(
            SENTINEL,
            "database",
            SENTINEL,
            SENTINEL,
            options,
            limits,
            limits,
            deadline,
            cancellation,
        )
        .await
        .err()
        .expect("pre-cancelled controlled connection must reject without provider I/O");

        assert!(matches!(
            error,
            super::super::real_driver::SecureConnectError::Runtime(
                type_bridge_typedb_runtime::RuntimeError::ResourceLimit {
                    code: ErrorCode::PROVIDER_CANCELLED,
                    ..
                }
            )
        ));
        assert!(!error.to_string().contains(SENTINEL));
    }

    #[cfg(feature = "typedb")]
    #[tokio::test]
    async fn controlled_prepared_connect_forwards_zero_statement_ceiling_before_credentials() {
        const SENTINEL: &str = "TB_ORM_CONNECTION_CREDENTIAL_SECRET";
        let options = {
            let mut options = super::super::real_driver::SecureConnectOptions::default();
            options.http_port = 8123;
            options.tls_mode = super::super::real_driver::TlsMode::Disabled;
            options.server_version = Some(type_bridge_core_lib::version::Version::new(3, 16, 0));
            options
        }
        .prepare_transport()
        .expect("prepare transport before supplying credentials");
        let limits = QueryExecutionResourceLimits {
            statements: Some(0),
            ..QueryExecutionResourceLimits::default()
        };
        let deadline = QueryExecutionDeadline::for_limits(limits);

        let error = Database::connect_prepared_secure_with_control(
            "127.0.0.1:1",
            "database",
            SENTINEL,
            SENTINEL,
            options,
            limits,
            QueryExecutionResourceLimits::default(),
            deadline,
            AnswerCancellation::default(),
        )
        .await
        .err()
        .expect("zero statements must reject before driver credential construction");

        assert!(matches!(
            error,
            super::super::real_driver::SecureConnectError::Runtime(
                type_bridge_typedb_runtime::RuntimeError::AnswerLimit {
                    code: type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
                    ..
                }
            )
        ));
        assert!(!error.to_string().contains(SENTINEL));
    }

    struct NoopTransaction;

    impl super::super::backend::TransactionOps for NoopTransaction {
        fn query(&mut self, _typeql: &str) -> BoxFuture<'_, Result<QueryResult>> {
            Box::pin(async { Err(OrmError::QueryExecution("unused fixture query".into())) })
        }

        fn commit(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn rollback(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn close(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct TransactionBackend;

    impl DriverBackend for TransactionBackend {
        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn super::super::backend::TransactionOps>>> {
            Box::pin(async {
                Ok(Box::new(NoopTransaction) as Box<dyn super::super::backend::TransactionOps>)
            })
        }

        fn is_open(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn transactions_inherit_and_can_only_narrow_the_connection_answer_ceiling() {
        let ceiling = QueryExecutionResourceLimits::tightened(9_000, 11, 101, 13, 17, 19, 23, 2);
        let database =
            Database::with_backend_answer_limits(Box::new(TransactionBackend), "ceiling", ceiling);
        assert_eq!(database.answer_limits(), Some(ceiling));

        let inherited = database.transaction_context(TxType::Read).await.unwrap();
        assert_eq!(inherited.answer_limits(), Some(ceiling));
        inherited.close().await.unwrap();

        // A request wider in some dimensions and narrower in others keeps the
        // tighter value of each.
        let requested = QueryExecutionResourceLimits::tightened(8_000, 7, 1_000, 11, 13, 17, 19, 1);
        let narrowed = database
            .transaction_context_with_answer_limits(TxType::Write, requested)
            .await
            .unwrap();
        assert_eq!(
            narrowed.answer_limits(),
            Some(requested.constrained_by(ceiling))
        );
        assert_eq!(narrowed.answer_limits().unwrap().bytes, ceiling.bytes);
        narrowed.close().await.unwrap();

        let unbounded = Database::with_backend(Box::new(TransactionBackend), "unbounded");
        assert_eq!(unbounded.answer_limits(), None);
        let plain = unbounded.transaction_context(TxType::Read).await.unwrap();
        assert_eq!(plain.answer_limits(), None);
        plain.close().await.unwrap();
        let bounded = unbounded
            .transaction_context_with_answer_limits(TxType::Read, requested)
            .await
            .unwrap();
        assert_eq!(bounded.answer_limits(), Some(requested.effective()));
        bounded.close().await.unwrap();
    }

    #[tokio::test]
    async fn derived_handles_only_tighten_the_answer_ceiling() {
        let ceiling = QueryExecutionResourceLimits::tightened(9_000, 11, 101, 13, 17, 19, 23, 2);
        let database =
            Database::with_backend_answer_limits(Box::new(TransactionBackend), "ceiling", ceiling);
        let requested = QueryExecutionResourceLimits::tightened(8_000, 7, 1_000, 11, 13, 17, 19, 1);
        let derived = database.with_answer_limits(requested);
        assert_eq!(
            derived.answer_limits(),
            Some(requested.constrained_by(ceiling))
        );
        // Its transactions inherit the derived ceiling.
        let context = derived.transaction_context(TxType::Read).await.unwrap();
        assert_eq!(context.answer_limits(), derived.answer_limits());
        context.close().await.unwrap();
        // Looser than the derived ceiling: clamped, never loosened.
        let looser = derived.with_answer_limits(QueryExecutionResourceLimits::default());
        assert_eq!(looser.answer_limits(), derived.answer_limits());
        assert_eq!(database.answer_limits(), Some(ceiling));

        // Without a ceiling, the defaults operations run under bound it.
        let unbounded = Database::with_backend(Box::new(TransactionBackend), "unbounded");
        let wide = QueryExecutionResourceLimits {
            items: u64::MAX,
            ..QueryExecutionResourceLimits::default()
        };
        assert_eq!(
            unbounded.with_answer_limits(wide).answer_limits(),
            Some(QueryExecutionResourceLimits::default())
        );
    }
    struct SlowRawBackend(Arc<std::sync::atomic::AtomicUsize>);
    impl DriverBackend for SlowRawBackend {
        fn open_transaction(
            &self,
            _: &str,
            _: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn super::super::backend::TransactionOps>>> {
            Box::pin(async {
                Ok(Box::new(SlowRawBackend(Arc::clone(&self.0)))
                    as Box<dyn super::super::backend::TransactionOps>)
            })
        }
        fn is_open(&self) -> bool {
            true
        }
        fn schema_text(&self, _: &str) -> BoxFuture<'_, Result<String>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(61)).await;
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok("define entity person;".into())
            })
        }
    }
    impl super::super::backend::TransactionOps for SlowRawBackend {
        fn query(&mut self, _: &str) -> BoxFuture<'_, Result<QueryResult>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(61)).await;
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(QueryResult::Documents(Vec::new()))
            })
        }
        fn commit(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
        fn rollback(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
        fn close(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn raw_and_schema_reads_keep_their_unbounded_default() {
        let completed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let db =
            Database::with_backend(Box::new(SlowRawBackend(Arc::clone(&completed))), "slow-raw");
        db.execute_raw("match $x isa person; fetch { 'x': $x };", TxType::Read)
            .await
            .unwrap();
        assert_eq!(completed.load(Ordering::SeqCst), 1);
        crate::_schema::SchemaManager::new(&db)
            .introspect()
            .await
            .unwrap();
        assert_eq!(completed.load(Ordering::SeqCst), 2);

        let mut tx = db.transaction(
            super::super::staged::TransactionOptions::default()
                .with_timeout(crate::QueryTimeout::from_milliseconds(60_000)),
        );
        tx.stage(super::super::staged::StagedQuery::new("slow raw", false))
            .unwrap();
        assert_eq!(
            tx.commit().await.unwrap_err().diagnostic().code().as_str(),
            "transaction_deadline_exceeded"
        );
        // The legacy mock completes its read; the configured deadline still refuses publication.
        assert_eq!(completed.load(Ordering::SeqCst), 3);
    }
}
