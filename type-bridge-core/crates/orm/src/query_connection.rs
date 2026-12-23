//! Where one generated query terminal runs.
//!
//! A terminal runs on a direct database, a borrowed transaction, or a proxy
//! connection. The Rust SDK and every binding execute through
//! [`QueryTarget::execute`], so the connection's answer-limit ceiling and the
//! choice of transport are decided here once.

use std::sync::{Arc, Mutex};
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::diagnostic::Diagnostic;

use type_bridge_contract::limits::{QueryLimits, QueryLimitsError};
use type_bridge_contract::query_remote::RemoteCapabilities;
use type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic;

use crate::_registry::DescriptorRegistry;
use crate::error::OrmError;
use crate::execution_diagnostic::lower_remote_query_diagnostic;
use crate::match_request::{ValidatedMatchRequest, ValidatedMatchResult};
use crate::plan_authority::QueryAuthority;
use crate::plan_model_remote::{
    PendingRemoteModelQuery, RemoteModelQueryError, prepare_remote_model_query_with_policy,
};
use crate::query_execution_limits::{QueryExecutionDeadline, QueryExecutionResourceLimits};
use crate::session::backend::AnswerCancellation;
use crate::session::staged::{Transaction, TransactionOptions};
use crate::session::staged_proxy::{ProxyStaging, Route, StagedTransport};
use crate::session::{
    Database, ProxyEndpoint, ProxyHttpTransport, StagedExchangeFn, TransactionContext,
};
use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;

/// One atomic policy/negotiation snapshot for no-I/O manager inspection.
pub(crate) struct CapturedManagerQueryLimits {
    limits: Option<Arc<QueryLimits>>,
    provisional: bool,
    pub(crate) supports_hydration: bool,
}

impl CapturedManagerQueryLimits {
    pub(crate) fn as_ref(&self) -> Option<&Arc<QueryLimits>> {
        self.limits.as_ref()
    }

    pub(crate) fn annotate(
        &self,
        mut program: crate::execution_program::ExecutionProgramExplanation,
    ) -> crate::execution_program::ExecutionProgramExplanation {
        if self.provisional {
            program.provisional = Some(crate::execution_program::ProvisionalProgram {
                assumed_query_limits: QueryLimits::FIELDS
                    .iter()
                    .map(|name| {
                        (
                            (*name).to_owned(),
                            self.limits
                                .as_deref()
                                .unwrap_or(&QueryLimits::PLAN)
                                .get(name)
                                .expect("listed query limit"),
                        )
                    })
                    .collect(),
            });
        }
        program
    }
}

/// Why a terminal failed on its target.
#[derive(thiserror::Error)]
pub enum QueryTargetError {
    /// The direct executor refused or failed.
    #[error(transparent)]
    Direct(#[from] OrmError),
    /// A staged write failed, retaining its atomic outcome and original cause.
    #[error(transparent)]
    Commit(#[from] Box<crate::session::staged::CommitError>),
    /// Preparing the proxy request failed.
    #[error(transparent)]
    Prepare(RemoteModelQueryError),
    /// Claiming, authenticating, or validating the proxy reply failed.
    #[error(transparent)]
    Reply(RemoteModelQueryError),
    /// The proxy route failed, or the invocation was cancelled or ran out of
    /// time.
    #[error("{0:?}")]
    Interrupted(#[source] SdkExecutionDiagnostic),
    /// An application-owned transport failure retained for its owning binding.
    #[error("caller-owned proxy transport failed")]
    Callback(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl std::fmt::Debug for QueryTargetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Direct(error) => formatter.debug_tuple("Direct").field(error).finish(),
            Self::Commit(error) => formatter.debug_tuple("Commit").field(error).finish(),
            Self::Prepare(error) => formatter.debug_tuple("Prepare").field(error).finish(),
            Self::Reply(error) => formatter.debug_tuple("Reply").field(error).finish(),
            Self::Interrupted(error) => formatter.debug_tuple("Interrupted").field(error).finish(),
            Self::Callback(_) => formatter.write_str("Callback([REDACTED])"),
        }
    }
}

impl QueryTargetError {
    /// Lower a target failure for a boundary that accepts only common diagnostics.
    /// An application-owned cause remains opaque and becomes a provider failure.
    #[doc(hidden)]
    pub fn into_diagnostic(self, operation: SdkProviderOperation) -> SdkExecutionDiagnostic {
        match self {
            Self::Direct(error) => crate::execution_diagnostic::lower_orm_error(&error, operation),
            Self::Commit(error) => error.diagnostic(),
            Self::Prepare(error) | Self::Reply(error) => match error {
                RemoteModelQueryError::Diagnostic(error) => lower_remote_query_diagnostic(error),
                RemoteModelQueryError::Match(error) => {
                    crate::execution_diagnostic::lower_match_error(&error)
                }
                RemoteModelQueryError::Execution(error) => error,
            },
            Self::Interrupted(error) => error,
            Self::Callback(_) => SdkExecutionDiagnostic::provider_failure(operation),
        }
    }
}

impl From<SdkExecutionDiagnostic> for QueryTargetError {
    fn from(error: SdkExecutionDiagnostic) -> Self {
        Self::Interrupted(error)
    }
}

/// A connection to a TypeBridge server: its verified advertisement, the
/// schema authority requests are prepared under, the answer-limit ceiling,
/// and the built-in HTTP route unless the caller owns the exchange.
pub struct ProxyQueryConnection {
    route: Option<Route>,
    advertisement: Arc<[u8]>,
    authority: Arc<QueryAuthority>,
    answer_limits: QueryExecutionResourceLimits,
    admission_window_milliseconds: std::num::NonZeroU64,
    caller_item_limit: Option<u64>,
    /// The staged (`/v3/capabilities`) advertisement, pinned or verified
    /// on first use against `advertisement`, then reused.
    staged_advertisement: Mutex<Option<StagedAdvertisement>>,
    requested_query_limits: Option<Arc<QueryLimits>>,
    execution_identity: crate::session::database::DatabaseExecutionIdentity,
}

struct StagedAdvertisement {
    bytes: Arc<[u8]>,
    advertised_limits: QueryLimits,
    supports_hydration: bool,
    effective_limits: Option<Arc<QueryLimits>>,
}

impl StagedAdvertisement {
    fn new(
        bytes: Arc<[u8]>,
        capabilities: &RemoteCapabilities,
        requested: Option<&Arc<QueryLimits>>,
    ) -> Self {
        let mut value = Self {
            bytes,
            advertised_limits: capabilities.query_limits(),
            supports_hydration: capabilities.capabilities().iter().any(|capability| {
                capability.as_str()
                    == type_bridge_contract::query_remote::CAP_QUERY_STAGE_HYDRATION_V1
            }),
            effective_limits: None,
        };
        value.apply_policy(requested);
        value
    }

    fn apply_policy(&mut self, requested: Option<&Arc<QueryLimits>>) {
        let effective = requested
            .map_or(QueryLimits::PLAN, |limits| **limits)
            .min(self.advertised_limits);
        self.effective_limits = (effective != QueryLimits::PLAN).then(|| {
            requested
                .filter(|limits| ***limits == effective)
                .cloned()
                .unwrap_or_else(|| Arc::new(effective))
        });
    }
}

impl std::fmt::Debug for ProxyQueryConnection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyQueryConnection")
            .field("built_in_route", &self.has_built_in_route())
            .finish_non_exhaustive()
    }
}

impl ProxyQueryConnection {
    /// Open a single-query unchecked context using this connection's route.
    /// Raw calls bypass typed plans, hooks and answer limits. The pinned
    /// advertisement still caps the request delivery window.
    pub fn raw_transaction(
        &self,
        kind: crate::TxType,
    ) -> Result<crate::session::raw::RawTransaction, crate::session::raw::RawQueryError> {
        use crate::session::raw::{RawExchangeFn, RawQueryError, RawTransaction};
        let exchange: RawExchangeFn = match &self.route {
            Some(Route::Http(http)) => http.raw_exchange(kind),
            Some(Route::Transport(transport)) => {
                let transport = Arc::clone(transport);
                Arc::new(move |request| {
                    let transport = Arc::clone(&transport);
                    Box::pin(async move { transport.exchange_raw(&request).await })
                })
            }
            _ => return Err(RawQueryError::unsupported()),
        };
        Ok(RawTransaction::proxy(
            exchange,
            kind,
            std::num::NonZeroU64::new(
                self.admission_window_milliseconds.get().min(
                    RemoteCapabilities::decode(&self.advertisement)
                        .map_err(|error| {
                            RawQueryError::refusal("raw_advertisement_invalid", &error.to_string())
                        })?
                        .admission_window_milliseconds(),
                ),
            )
            .expect("advertised admission windows are nonzero"),
        ))
    }

    /// Open `endpoint` and fetch its advertisement, or use the pinned
    /// `advertisement`, then validate it.
    ///
    /// `connection_limits` bounds the fetch; `answer_limits` is the ceiling
    /// every terminal on this connection is constrained by.
    ///
    /// # Errors
    ///
    /// Returns the endpoint, transport, interruption, or advertisement
    /// diagnostic.
    pub async fn connect(
        endpoint: &ProxyEndpoint,
        advertisement: Option<Vec<u8>>,
        authority: Arc<QueryAuthority>,
        connection_limits: QueryExecutionResourceLimits,
        answer_limits: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let deadline = QueryExecutionDeadline::for_limits(connection_limits.effective());
        let http = ProxyHttpTransport::open(endpoint)?;
        let advertisement = match advertisement {
            Some(pinned) => pinned,
            None => http.staged_capabilities(deadline, cancellation).await?,
        };
        Self::new(Some(http), advertisement, authority, answer_limits)
    }

    /// A connection whose exchange the caller performs: terminals run through
    /// [`Self::prepare`] and [`Self::finish`] instead of
    /// [`QueryTarget::execute`].
    ///
    /// # Errors
    ///
    /// Returns the advertisement diagnostic.
    pub fn with_exchange(
        advertisement: Vec<u8>,
        authority: Arc<QueryAuthority>,
        answer_limits: QueryExecutionResourceLimits,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::new(None, advertisement, authority, answer_limits)
    }

    /// A connection over an already opened route (or a caller-owned exchange
    /// when `http` is `None`) and an already fetched advertisement, which is
    /// validated here.
    ///
    /// # Errors
    ///
    /// Returns the advertisement diagnostic.
    pub fn new(
        http: Option<ProxyHttpTransport>,
        advertisement: Vec<u8>,
        authority: Arc<QueryAuthority>,
        answer_limits: QueryExecutionResourceLimits,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let decoded =
            RemoteCapabilities::decode(&advertisement).map_err(lower_remote_query_diagnostic)?;
        let execution_identity = crate::session::database::DatabaseExecutionIdentity::for_proxy(
            &decoded,
            authority.scope_id(),
        );
        let advertisement: Arc<[u8]> = advertisement.into();
        let staged = decoded
            .capabilities()
            .iter()
            .any(|capability| capability.as_str() == "query.plan.v3")
            .then(|| StagedAdvertisement::new(Arc::clone(&advertisement), &decoded, None));
        Ok(Self {
            route: http.map(Route::Http),
            advertisement,
            authority,
            answer_limits: answer_limits.effective(),
            admission_window_milliseconds: std::num::NonZeroU64::new(
                type_bridge_contract::query_remote::DEFAULT_ADMISSION_WINDOW_MILLISECONDS,
            )
            .unwrap(),
            caller_item_limit: Some(answer_limits.items),
            staged_advertisement: Mutex::new(staged),
            requested_query_limits: None,
            execution_identity,
        })
    }

    /// Fetch the server's schema-authority fingerprint on demand: the
    /// 64-hex `typebridge.fingerprint/v1` digest embedded in the bytes
    /// [`Self::schema_authority`] downloads. It runs under this connection's
    /// answer limits.
    ///
    /// Compare it with a held authority's fingerprint to ask "is my copy
    /// current?". No query path calls this: queries never fetch or compare
    /// the authority, they run and fail when the schema changed.
    ///
    /// # Errors
    ///
    /// Returns the transport, deadline or cancellation diagnostic, the
    /// server's signed refusal (such as `query_remote_authority_unpublished`),
    /// `proxy_authority_route_unsupported` on a caller-owned exchange, or
    /// `proxy_authority_response_invalid` when the body is not a fingerprint.
    pub async fn authority_fingerprint(
        &self,
        cancellation: &AnswerCancellation,
    ) -> Result<String, SdkExecutionDiagnostic> {
        let body = self.authority_route(true, cancellation).await?;
        decode_authority_fingerprint_reply(&body)
    }

    /// Download the server's exact canonical schema-authority bytes on
    /// demand, under this connection's answer limits. Verify them with
    /// [`QueryAuthority::from_schema_authority`] and the fingerprint before
    /// use; this call does not verify them.
    ///
    /// # Errors
    ///
    /// As [`Self::authority_fingerprint`], with the byte ceiling
    /// `MAX_SCHEMA_AUTHORITY_BYTES`.
    pub async fn schema_authority(
        &self,
        cancellation: &AnswerCancellation,
    ) -> Result<Vec<u8>, SdkExecutionDiagnostic> {
        self.authority_route(false, cancellation).await
    }

    async fn authority_route(
        &self,
        fingerprint: bool,
        cancellation: &AnswerCancellation,
    ) -> Result<Vec<u8>, SdkExecutionDiagnostic> {
        let route = self
            .route
            .as_ref()
            .ok_or_else(crate::session::staged_proxy::authority_route_unsupported)?;
        let deadline = QueryExecutionDeadline::for_limits(self.answer_limits);
        let body = route
            .authority(fingerprint, deadline, cancellation)
            .await
            .map_err(|error| error.into_diagnostic(SdkProviderOperation::Read))?;
        let advertisement = self
            .staged_advertisement()
            .unwrap_or_else(|| Arc::clone(&self.advertisement));
        authority_route_reply(body, &advertisement)
    }

    /// Configure the finite request delivery window (default 60000 ms).
    /// The advertised server ceiling may tighten it; execution is independent.
    #[must_use]
    pub const fn with_admission_window_milliseconds(
        mut self,
        milliseconds: std::num::NonZeroU64,
    ) -> Self {
        self.admission_window_milliseconds = milliseconds;
        self
    }

    /// The configured delivery window, before intersecting the server ceiling.
    #[must_use]
    pub const fn admission_window_milliseconds(&self) -> u64 {
        self.admission_window_milliseconds.get()
    }

    /// Retain the caller's authored manager item window separately from the
    /// transport's execution ceiling. `None` preserves the ordinary default
    /// manager window when a binding supplies proxy transport defaults.
    #[doc(hidden)]
    #[must_use]
    pub const fn with_caller_item_limit(mut self, items: Option<u64>) -> Self {
        self.caller_item_limit = items;
        self
    }

    /// Attach a caller-owned staged transport to this connection target.
    /// Advertisements are checked against the existing executor and reply key;
    /// terminals and staged commits share this route and advertisement cache.
    #[must_use]
    pub fn with_staged_transport(mut self, transport: Arc<dyn StagedTransport>) -> Self {
        self.route = Some(Route::Transport(transport));
        self
    }

    pub(crate) fn execution_identity(
        &self,
    ) -> &crate::session::database::DatabaseExecutionIdentity {
        &self.execution_identity
    }

    /// Pin the staged (`GET /v3/capabilities`) advertisement, provisioned
    /// out of band, so staged transactions never fetch it.
    ///
    /// # Errors
    ///
    /// Returns the decode failure, or
    /// `query_remote_advertisement_mismatch` when its executor binding
    /// or reply key differs from this connection's advertisement.
    pub fn with_staged_advertisement(
        self,
        staged_advertisement: Vec<u8>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let capabilities = self.check_staged(&staged_advertisement)?;
        *self.staged_cache() = Some(StagedAdvertisement::new(
            staged_advertisement.into(),
            &capabilities,
            self.requested_query_limits.as_ref(),
        ));
        Ok(self)
    }

    /// The staged advertisement pinned or verified on this connection.
    #[must_use]
    pub fn staged_advertisement(&self) -> Option<Arc<[u8]>> {
        self.staged_cache()
            .as_ref()
            .map(|value| Arc::clone(&value.bytes))
    }

    /// Select each query-limit dimension independently, constrained by the server.
    ///
    /// The staged advertisement supplies the receiver ceiling. The default path
    /// retains no extra allocation; custom policies are shared by manager plans.
    /// # Errors
    /// Returns an unsupported limit before any provider I/O.
    pub fn with_query_limits(mut self, limits: QueryLimits) -> Result<Self, QueryLimitsError> {
        let limits = limits.validate_plan()?;
        self.requested_query_limits = Some(Arc::new(limits));
        if let Some(staged) = self.staged_cache().as_mut() {
            staged.apply_policy(self.requested_query_limits.as_ref());
        }
        Ok(self)
    }

    /// The query limits this connection was given, before the server's own
    /// ceiling; `None` leaves step statements the released defaults.
    #[doc(hidden)]
    #[must_use]
    pub fn given_query_limits(&self) -> Option<QueryLimits> {
        self.requested_query_limits.as_deref().copied()
    }

    /// Query policy intersected with the pinned staged server ceiling.
    /// Before a staged advertisement is fetched, returns the requested policy.
    #[must_use]
    pub fn query_limits(&self) -> QueryLimits {
        self.shared_query_limits()
            .as_deref()
            .copied()
            .unwrap_or(QueryLimits::PLAN)
    }

    pub(crate) fn shared_query_limits(&self) -> Option<Arc<QueryLimits>> {
        match self.staged_cache().as_ref() {
            Some(staged) => staged.effective_limits.clone(),
            None => self.requested_query_limits.clone(),
        }
    }

    fn staged_cache(&self) -> std::sync::MutexGuard<'_, Option<StagedAdvertisement>> {
        self.staged_advertisement
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A staged reply is trusted only under the signer and executor this
    /// connection already trusts: a fetched staged advertisement cannot
    /// substitute its own reply key.
    fn check_staged(&self, staged: &[u8]) -> Result<RemoteCapabilities, SdkExecutionDiagnostic> {
        let pinned = RemoteCapabilities::decode(&self.advertisement)
            .map_err(lower_remote_query_diagnostic)?;
        let staged = RemoteCapabilities::decode(staged).map_err(lower_remote_query_diagnostic)?;
        if staged.executor() != pinned.executor()
            || staged.reply_key() != pinned.reply_key()
            || staged.reply_key_id() != pinned.reply_key_id()
        {
            return Err(lower_remote_query_diagnostic(Diagnostic::new(
                ErrorCode::QUERY_REMOTE_ADVERTISEMENT_MISMATCH,
                "the staged advertisement's executor or reply key differs from the connection's",
            )));
        }
        Ok(staged)
    }

    /// The ceiling every terminal on this connection is constrained by.
    #[must_use]
    pub const fn answer_limits(&self) -> QueryExecutionResourceLimits {
        self.answer_limits
    }

    /// Open a staged transaction whose commit is one signed
    /// `query-remote/v3` exchange through this connection's route. The staged
    /// advertisement is fetched from `/v3/capabilities` now; nothing else
    /// is sent until commit.
    ///
    /// # Errors
    ///
    /// Returns the provider failure when the connection has no transport,
    /// or the advertisement cannot be fetched or decoded.
    pub async fn staged_transaction(
        &self,
        options: TransactionOptions,
        cancellation: &AnswerCancellation,
    ) -> Result<Transaction, SdkExecutionDiagnostic> {
        self.staged_transaction_on_target(options, cancellation)
            .await
            .map_err(|error| error.into_diagnostic(SdkProviderOperation::Connect))
    }

    /// Open a staged transaction while retaining application-owned transport failures.
    #[doc(hidden)]
    pub async fn staged_transaction_on_target(
        &self,
        options: TransactionOptions,
        cancellation: &AnswerCancellation,
    ) -> Result<Transaction, QueryTargetError> {
        self.staged_transaction_with_deadline(
            options,
            cancellation,
            QueryExecutionDeadline::for_limits(self.answer_limits),
        )
        .await
    }

    /// Share a call's deadline with capability discovery and the later commit.
    #[doc(hidden)]
    pub async fn staged_transaction_with_deadline(
        &self,
        options: TransactionOptions,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<Transaction, QueryTargetError> {
        let route = self.route.clone().ok_or_else(|| {
            SdkExecutionDiagnostic::provider_failure(SdkProviderOperation::Connect)
        })?;
        let advertisement = self
            .ensure_staged_advertisement(deadline, cancellation)
            .await?;
        self.staged(route, &advertisement, options)
            .map_err(Into::into)
    }

    async fn ensure_staged_advertisement(
        &self,
        deadline: QueryExecutionDeadline,
        cancellation: &AnswerCancellation,
    ) -> Result<Arc<[u8]>, QueryTargetError> {
        if let Some(advertisement) = self.staged_advertisement() {
            return Ok(advertisement);
        }
        let route = self.route.as_ref().ok_or_else(caller_owned_exchange)?;
        let fetched = route.capabilities(deadline, cancellation).await?;
        let capabilities = self.check_staged(&fetched)?;
        let fetched: Arc<[u8]> = fetched.into();
        *self.staged_cache() = Some(StagedAdvertisement::new(
            Arc::clone(&fetched),
            &capabilities,
            self.requested_query_limits.as_ref(),
        ));
        Ok(fetched)
    }

    /// Open a staged transaction over a caller-owned exchange: `exchange`
    /// sends the exact request bytes to `/v3/staged` and returns the exact
    /// reply bytes. `staged_advertisement` is the `/v3/capabilities` body;
    /// it must name this connection's executor and reply key.
    ///
    /// # Errors
    ///
    /// Returns the decode failure of the advertisement, or
    /// `query_remote_advertisement_mismatch`.
    pub fn staged_transaction_with_exchange(
        &self,
        staged_advertisement: &[u8],
        exchange: StagedExchangeFn,
        options: TransactionOptions,
    ) -> Result<Transaction, SdkExecutionDiagnostic> {
        let capabilities = self.check_staged(staged_advertisement)?;
        {
            let mut cache = self.staged_cache();
            if cache
                .as_ref()
                .is_none_or(|cached| cached.bytes.as_ref() != staged_advertisement)
            {
                *cache = Some(StagedAdvertisement::new(
                    staged_advertisement.into(),
                    &capabilities,
                    self.requested_query_limits.as_ref(),
                ));
            }
        }
        self.staged(Route::Exchange(exchange), staged_advertisement, options)
    }

    fn staging(
        &self,
        route: Route,
        advertisement: &[u8],
    ) -> Result<ProxyStaging, SdkExecutionDiagnostic> {
        let proxy = ProxyStaging::with_route(
            route,
            advertisement,
            self.authority.adapter_authority().shared_declared(),
            self.answer_limits,
        )
        .map_err(lower_remote_query_diagnostic)?
        .with_admission_window_milliseconds(self.admission_window_milliseconds);
        Ok(match self.requested_query_limits.as_deref() {
            Some(limits) => proxy.with_query_limits(*limits),
            None => proxy,
        })
    }

    fn staged(
        &self,
        route: Route,
        advertisement: &[u8],
        mut options: TransactionOptions,
    ) -> Result<Transaction, SdkExecutionDiagnostic> {
        options.collect_phase_timestamps |= self.answer_limits.collect_phase_timestamps;
        options.timeout = Some(
            options
                .timeout
                .unwrap_or(self.answer_limits.timeout_milliseconds)
                .constrained_by(self.answer_limits.timeout_milliseconds),
        );
        Ok(Transaction::new_proxy(
            self.staging(route, advertisement)?,
            options,
        ))
    }

    /// Execute a canonical manager stack as one atomic proxy exchange.
    /// Result references remain in the stack until the adapter binds them.
    #[doc(hidden)]
    pub async fn execute_write_stack(
        &self,
        entries: Vec<type_bridge_contract::query_remote::StagedPlan>,
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<Vec<crate::query_plan_exec::PlanAnswer>, crate::session::staged::CommitError> {
        self.execute_write_stack_mapped(entries, resources, cancellation, deadline, Ok)
            .await
    }

    /// Materialize a verified write answer under the captured invocation policy.
    /// Projection failure after remote commit leaves the outcome indeterminate.
    #[doc(hidden)]
    pub async fn execute_write_stack_mapped<T, F>(
        &self,
        entries: Vec<type_bridge_contract::query_remote::StagedPlan>,
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
        mapper: F,
    ) -> Result<T, crate::session::staged::CommitError>
    where
        F: FnOnce(Vec<crate::query_plan_exec::PlanAnswer>) -> Result<T, SdkExecutionDiagnostic>,
    {
        use crate::session::staged::CommitError;
        let (resources, deadline) = QueryTarget::Proxy(self).budget(resources, deadline);
        deadline
            .check(cancellation)
            .map_err(|error| CommitError::target_before_dispatch(error.into()))?;
        if entries.is_empty() {
            return mapper(vec![])
                .map_err(|error| CommitError::target_before_dispatch(error.into()));
        }
        let route = self
            .route
            .as_ref()
            .ok_or_else(caller_owned_exchange)
            .map_err(|error| CommitError::target_before_dispatch(error.into()))?;
        let advertisement = self
            .ensure_staged_advertisement(deadline, cancellation)
            .await
            .map_err(CommitError::target_before_dispatch)?;
        let options = TransactionOptions::default().with_answer_limits(
            crate::session::backend::AnswerLimits {
                answer: crate::session::backend::BoundedAnswerLimits {
                    max_items: resources.items,
                    max_bytes: resources.bytes,
                    deadline: deadline.instant(),
                    cancellation: cancellation.clone(),
                },
                max_graph_nodes: resources.graph_nodes,
                max_attribute_values: resources.attribute_values,
                max_collection_members: resources.collection_members,
                max_role_players: resources.role_players,
            },
        );
        let mut transaction = self
            .staged(route.clone(), &advertisement, options)
            .map_err(|error| CommitError::target_before_dispatch(error.into()))?;
        let pending = transaction
            .stage_plan_stack(
                entries,
                self.authority.adapter_authority().shared_declared(),
            )
            .map_err(CommitError::staging)?;
        let limits = crate::match_request::MatchExecutionLimits::from_policy(
            resources,
            cancellation.clone(),
        )
        .with_absolute_deadline(deadline);
        deadline
            .check(cancellation)
            .map_err(|error| CommitError::target_before_dispatch(error.into()))?;
        transaction.commit_with_policy(deadline, &limits).await?;
        let answers = pending
            .into_iter()
            .map(|pending| {
                let answer = pending.get().map_err(|error| {
                    CommitError::proxy_projection_failure(
                        error
                            .diagnostic()
                            .cloned()
                            .unwrap_or_else(SdkExecutionDiagnostic::internal_failure),
                    )
                });
                drop(pending);
                answer.map(Arc::unwrap_or_clone)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mapped = mapper(answers).map_err(CommitError::proxy_projection_failure)?;
        deadline
            .check(cancellation)
            .map_err(CommitError::proxy_projection_failure)?;
        Ok(mapped)
    }

    pub(crate) async fn manager_write_query_limits(
        &self,
        deadline: QueryExecutionDeadline,
        cancellation: &AnswerCancellation,
    ) -> Result<Option<Arc<QueryLimits>>, QueryTargetError> {
        self.ensure_staged_advertisement(deadline, cancellation)
            .await?;
        Ok(self.shared_query_limits())
    }

    pub(crate) async fn execute_read_plans(
        &self,
        plans: &[type_bridge_contract::query_plan::QueryPlan],
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<Vec<crate::query_plan_exec::PlanAnswer>, QueryTargetError> {
        self.execute_read_program(
            crate::execution_program::ExecutionProgram::Bound(plans),
            resources,
            cancellation,
            deadline,
        )
        .await
    }

    pub(crate) async fn execute_read_program(
        &self,
        program: crate::execution_program::ExecutionProgram<'_>,
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<Vec<crate::query_plan_exec::PlanAnswer>, QueryTargetError> {
        use type_bridge_contract::query_remote::StagedPlan;
        let (resources, deadline) = QueryTarget::Proxy(self).budget(resources, deadline);
        deadline.check(cancellation)?;
        if program
            .plans()
            .any(type_bridge_contract::query_plan::QueryPlan::writes)
        {
            return Err(QueryTargetError::Direct(
                crate::match_request::MatchError::new(
                    ErrorCode::QUERY_PLAN_READ_ONLY,
                    "manager reads require read-only plans",
                )
                .into(),
            ));
        }
        if program.plans().len() == 0 {
            return Ok(vec![]);
        }
        let route = self.route.as_ref().ok_or_else(caller_owned_exchange)?;
        let advertisement = self
            .ensure_staged_advertisement(deadline, cancellation)
            .await?;
        let staging = self.staging(route.clone(), &advertisement)?;
        let deferred = match program {
            crate::execution_program::ExecutionProgram::Bound(_) => 0,
            crate::execution_program::ExecutionProgram::Staged { entries, .. } => entries
                .iter()
                .filter(|entry| entry.hydration().is_some())
                .count(),
        };
        let resources = resources
            .for_read_program(program.plans().len(), deferred)
            .constrained_by(
                staging
                    .match_limits()
                    .map_err(lower_remote_query_diagnostic)?,
            );
        let entries = match program {
            crate::execution_program::ExecutionProgram::Staged { entries, .. } => entries.to_vec(),
            crate::execution_program::ExecutionProgram::Bound(plans) => plans
                .iter()
                .map(|plan| {
                    StagedPlan::new(
                        plan,
                        plan.given_rows().unwrap_or_default().to_vec(),
                        staging.declared(),
                    )
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(lower_remote_query_diagnostic)?,
        };
        let timeout = deadline.remaining_milliseconds();
        let request = staging
            .request_with_policy(
                entries,
                crate::session::staged::TransactionKind::Read,
                timeout,
                resources,
                Some(resources),
            )
            .map_err(lower_remote_query_diagnostic)?;
        let bytes = request.encode().map_err(lower_remote_query_diagnostic)?;
        deadline.check(cancellation)?;
        let response = route
            .exchange(std::borrow::Cow::Borrowed(&bytes), deadline, cancellation)
            .await?;
        let verified = staging
            .verify(&response, &request)
            .map_err(|error| QueryTargetError::Reply(error.into()))?;
        deadline.check(cancellation)?;
        if let Some(diagnostic) = verified.diagnostic() {
            return Err(QueryTargetError::Reply(
                crate::RemoteModelQueryError::Execution(
                    diagnostic
                        .to_query_diagnostic()
                        .map_err(|error| QueryTargetError::Reply(error.into()))?,
                ),
            ));
        }
        verified
            .answers()
            .iter()
            .zip(program.plans())
            .map(|(answer, plan)| {
                crate::query_plan_exec::PlanAnswer::from_staged(answer, plan)
                    .map_err(|error| QueryTargetError::Reply(error.into()))
            })
            .collect()
    }

    /// Whether terminals reach the server through the built-in HTTP route.
    #[must_use]
    pub const fn has_built_in_route(&self) -> bool {
        matches!(&self.route, Some(Route::Http(_)))
    }

    /// Prepare one request for a caller-owned exchange, with `resources`
    /// constrained by this connection's ceiling. Send
    /// [`PendingRemoteModelQuery::request_bytes`] and pass the reply to
    /// [`Self::finish`].
    ///
    /// # Errors
    ///
    /// Returns the interruption or preparation failure.
    pub fn prepare(
        &self,
        registry: &DescriptorRegistry,
        validated: ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<PendingRemoteModelQuery, QueryTargetError> {
        deadline.check(cancellation)?;
        let resources = resources.constrained_by(self.answer_limits);
        let advertisement = self.staged_advertisement().ok_or_else(|| {
            lower_remote_query_diagnostic(Diagnostic::new(
                ErrorCode::UNSUPPORTED_REQUIRED_CAPABILITY,
                "model queries require the pinned staged advertisement",
            ))
        })?;
        let pending = prepare_remote_model_query_with_policy(
            &self.authority,
            registry,
            validated,
            &advertisement,
            resources,
            deadline,
            cancellation,
            self.admission_window_milliseconds.get(),
        )
        .map_err(QueryTargetError::Prepare)?;
        deadline.check(cancellation)?;
        Ok(pending)
    }

    /// Authenticate and validate the reply to a [`Self::prepare`]d request.
    ///
    /// # Errors
    ///
    /// Returns the interruption, or the claim or reply failure.
    pub fn finish(
        pending: &PendingRemoteModelQuery,
        response: &[u8],
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<(ValidatedMatchRequest, ValidatedMatchResult), QueryTargetError> {
        deadline.check(cancellation)?;
        let claimed = pending
            .claim_reply_with_cancellation(cancellation)
            .map_err(QueryTargetError::Reply)?;
        let (request, result, _registry) = claimed
            .decode_with_cancellation(response, cancellation)
            .map_err(QueryTargetError::Reply)?;
        deadline.check(cancellation)?;
        Ok((request, result))
    }
}

/// Retained connection target for generated native manager handles.
/// Cloning shares the connection or transaction owner without copying schema state.
#[doc(hidden)]
// One short-lived handle per call; boxing the context buys nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum OwnedQueryTarget {
    /// An owned direct connection handle.
    Database(Arc<Database>),
    /// A retained caller-owned context; manager calls do not consume it.
    Transaction(TransactionContext),
    /// An owned proxy connection handle.
    Proxy(Arc<ProxyQueryConnection>),
}

impl OwnedQueryTarget {
    /// Borrow the target for execution through the common terminal executor.
    #[inline]
    #[must_use]
    pub fn as_target(&self) -> QueryTarget<'_> {
        match self {
            Self::Database(database) => QueryTarget::Database(database),
            Self::Transaction(transaction) => QueryTarget::Transaction(transaction),
            Self::Proxy(proxy) => QueryTarget::Proxy(proxy),
        }
    }

    /// Borrow the direct owner for existing direct-only operations.
    #[inline]
    #[must_use]
    pub fn database(&self) -> Option<&Arc<Database>> {
        match self {
            Self::Database(database) => Some(database),
            _ => None,
        }
    }

    /// Borrow the context owner for existing borrowed operations.
    #[inline]
    #[must_use]
    pub fn transaction(&self) -> Option<&TransactionContext> {
        match self {
            Self::Transaction(transaction) => Some(transaction),
            _ => None,
        }
    }
}

/// Where one terminal runs.
#[derive(Clone, Copy)]
pub enum QueryTarget<'a> {
    /// A direct database; the terminal opens its own read transaction.
    Database(&'a Database),
    /// A transaction the caller opened.
    Transaction(&'a TransactionContext),
    /// A TypeBridge server.
    Proxy(&'a ProxyQueryConnection),
}

enum CompatibilityReadRoute<'a> {
    Owned(&'a Database),
    BorrowedRead(&'a TransactionContext),
    BorrowedWrite(&'a TransactionContext),
    Proxy(&'a ProxyQueryConnection),
}

impl QueryTarget<'_> {
    /// The answer-limit ceiling of the target's connection, if it has one.
    #[must_use]
    pub const fn answer_limits(&self) -> Option<QueryExecutionResourceLimits> {
        match self {
            Self::Database(database) => database.answer_limits(),
            Self::Transaction(transaction) => transaction.answer_limits(),
            Self::Proxy(proxy) => Some(proxy.answer_limits),
        }
    }

    /// The caller-authored manager item ceiling, excluding implicit transport defaults.
    #[doc(hidden)]
    #[must_use]
    pub fn manager_item_limit(&self) -> Option<u64> {
        match self {
            Self::Database(database) => database.answer_limits().map(|limits| limits.items),
            Self::Transaction(transaction) => {
                transaction.answer_limits().map(|limits| limits.items)
            }
            Self::Proxy(proxy) => proxy.caller_item_limit,
        }
    }

    /// `requested` constrained by the connection's ceiling: the policy a
    /// session on this target runs under. Sessions apply it when they are
    /// created, so their deadline already honours the ceiling.
    #[must_use]
    pub const fn constrain(
        &self,
        requested: QueryExecutionResourceLimits,
    ) -> QueryExecutionResourceLimits {
        match self.answer_limits() {
            Some(ceiling) => requested.constrained_by(ceiling),
            None => requested.effective(),
        }
    }

    /// The resources and deadline a terminal on this target runs under:
    /// `resources` constrained by the connection's ceiling, and the earlier
    /// of `deadline` and the ceiling's timeout. A binding that materializes
    /// the result itself uses the same budget.
    #[must_use]
    pub fn budget(
        &self,
        resources: QueryExecutionResourceLimits,
        deadline: QueryExecutionDeadline,
    ) -> (QueryExecutionResourceLimits, QueryExecutionDeadline) {
        match self.answer_limits() {
            Some(ceiling) => (
                resources.constrained_by(ceiling),
                deadline.earliest(QueryExecutionDeadline::for_limits(ceiling)),
            ),
            None => (resources.effective(), deadline),
        }
    }

    pub(crate) fn captured_plan_inspector(&self) -> crate::execution_program::PlanInspector {
        use crate::execution_program::PlanInspector;
        match self {
            Self::Database(database) => PlanInspector::Native {
                supports_given: database.supports_given_stage(),
                version: database.server_version(),
            },
            Self::Transaction(transaction) => PlanInspector::Native {
                supports_given: transaction.captured_given_stage(),
                version: transaction.server_version(),
            },
            Self::Proxy(_) => PlanInspector::GIVEN,
        }
    }

    pub(crate) fn captured_compatibility_read_plan_inspector(
        &self,
    ) -> Result<crate::execution_program::PlanInspector, QueryTargetError> {
        use crate::execution_program::PlanInspector;
        Ok(match self.compatibility_read_route()? {
            CompatibilityReadRoute::Owned(database) => PlanInspector::Native {
                supports_given: database.supports_given_stage(),
                version: database.server_version(),
            },
            CompatibilityReadRoute::BorrowedRead(transaction)
            | CompatibilityReadRoute::BorrowedWrite(transaction) => PlanInspector::Native {
                supports_given: transaction.captured_given_transport(),
                version: transaction.server_version(),
            },
            CompatibilityReadRoute::Proxy(_) => PlanInspector::GIVEN,
        })
    }

    pub(crate) fn captured_read_plan_inspector(&self) -> crate::execution_program::PlanInspector {
        match self {
            Self::Database(database) => crate::execution_program::PlanInspector::Native {
                supports_given: database.captured_given_transport(),
                version: database.server_version(),
            },
            // Read stacks retain their existing transport-only decision.
            Self::Transaction(transaction) => crate::execution_program::PlanInspector::Native {
                supports_given: transaction.captured_given_transport(),
                version: transaction.server_version(),
            },
            _ => self.captured_plan_inspector(),
        }
    }

    pub(crate) fn captured_manager_query_limits(&self) -> CapturedManagerQueryLimits {
        let limits = match self {
            Self::Proxy(proxy) => {
                let cached = proxy.staged_cache();
                return CapturedManagerQueryLimits {
                    limits: cached.as_ref().map_or_else(
                        || proxy.requested_query_limits.clone(),
                        |staged| staged.effective_limits.clone(),
                    ),
                    provisional: cached.is_none(),
                    supports_hydration: cached
                        .as_ref()
                        .is_some_and(|staged| staged.supports_hydration),
                };
            }
            Self::Database(database) => database.shared_query_limits().cloned(),
            Self::Transaction(transaction) => transaction.shared_query_limits().cloned(),
        };
        CapturedManagerQueryLimits {
            limits,
            provisional: false,
            supports_hydration: true,
        }
    }

    pub(crate) async fn manager_query_limits(
        &self,
        deadline: QueryExecutionDeadline,
        cancellation: &AnswerCancellation,
    ) -> Result<Option<Arc<QueryLimits>>, QueryTargetError> {
        match self {
            Self::Database(database) => Ok(database.shared_query_limits().cloned()),
            Self::Transaction(transaction) => Ok(transaction.shared_query_limits().cloned()),
            Self::Proxy(proxy) => {
                proxy
                    .manager_write_query_limits(deadline, cancellation)
                    .await
            }
        }
    }

    pub(crate) async fn execute_manager_read(
        &self,
        program: &crate::plan_builders::manager::ManagerRead,
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<Vec<crate::query_plan_exec::PlanAnswer>, QueryTargetError> {
        let resources = match program {
            crate::plan_builders::manager::ManagerRead::Fetch(stack) => {
                stack.execution_limits(resources)
            }
            _ => resources,
        };
        let (resources, deadline) = self.budget(resources, deadline);
        match self.compatibility_read_route()? {
            CompatibilityReadRoute::Owned(database) => database
                .execute_read_program(
                    program.execution_program(),
                    &resources,
                    cancellation,
                    deadline,
                )
                .await
                .map_err(Into::into),
            CompatibilityReadRoute::BorrowedRead(transaction) => transaction
                .execute_plan_stack(
                    program.execution_program(),
                    &resources,
                    cancellation,
                    deadline,
                )
                .await
                .map_err(Into::into),
            CompatibilityReadRoute::BorrowedWrite(transaction) => {
                let mut lease = transaction.acquire_mutation_lease().await?;
                match lease
                    .execute_read_program(
                        program.execution_program(),
                        &resources,
                        cancellation,
                        deadline,
                        None,
                    )
                    .await
                {
                    Ok((answers, _)) => {
                        lease.complete_success();
                        Ok(answers)
                    }
                    Err(error) => {
                        lease.record_failure(&crate::execution_diagnostic::lower_orm_error(
                            &error,
                            SdkProviderOperation::Read,
                        ));
                        Err(error.into())
                    }
                }
            }
            CompatibilityReadRoute::Proxy(proxy) => {
                proxy
                    .execute_read_program(
                        program.execution_program(),
                        resources,
                        cancellation,
                        deadline,
                    )
                    .await
            }
        }
    }

    /// Apply [`Self::execute_manager_read`]'s statement ceiling to its
    /// explained program: a direct target refuses fixed statements above it
    /// before sending any, as execution does; a ceiling only deferred
    /// statements could exceed is reported. A proxy enforces it server-side.
    pub(crate) fn explain_manager_read_statements(
        &self,
        program: &crate::plan_builders::manager::ManagerRead,
        resources: QueryExecutionResourceLimits,
        explanation: crate::execution_program::ExecutionProgramExplanation,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, QueryTargetError> {
        if !matches!(self, Self::Proxy(_)) {
            let resolved = match program {
                crate::plan_builders::manager::ManagerRead::Fetch(stack) => {
                    stack.execution_limits(resources)
                }
                _ => resources,
            };
            crate::query_plan_exec::check_fixed_statements(
                program.execution_program(),
                self.constrain(resolved),
            )?;
        }
        Ok(explanation.with_statement_limit(self.constrain(resources).statements))
    }

    fn compatibility_read_route(&self) -> Result<CompatibilityReadRoute<'_>, QueryTargetError> {
        Ok(match self {
            Self::Database(database) => CompatibilityReadRoute::Owned(database),
            Self::Transaction(transaction) if transaction.tx_type() == crate::TxType::Read => {
                CompatibilityReadRoute::BorrowedRead(transaction)
            }
            Self::Transaction(transaction) => {
                crate::session::context::ensure_transaction_can_execute(
                    transaction.tx_type(),
                    crate::TxType::Write,
                )?;
                CompatibilityReadRoute::BorrowedWrite(transaction)
            }
            Self::Proxy(proxy) => CompatibilityReadRoute::Proxy(proxy),
        })
    }

    /// Check borrowed state before a terminal can finish locally or invoke a hook.
    pub(crate) fn require_reusable_now(&self) -> Result<(), QueryTargetError> {
        if let Self::Transaction(transaction) = self {
            transaction.require_reusable_now()?;
        }
        Ok(())
    }

    pub(crate) fn require_manager_read_target(&self) -> Result<(), QueryTargetError> {
        if matches!(self, Self::Transaction(transaction) if transaction.tx_type() == crate::TxType::Schema)
        {
            return Err(OrmError::from(
                crate::match_request::MatchError::new(
                    ErrorCode::BORROWED_TARGET_NOT_READ_ONLY,
                    "manager reads require a borrowed read or write transaction",
                )
                .at(crate::match_request::MatchErrorPathSegment::Operation),
            )
            .into());
        }
        Ok(())
    }

    pub(crate) async fn execute_manager_match(
        &self,
        registry: &DescriptorRegistry,
        validated: ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<(ValidatedMatchRequest, ValidatedMatchResult), QueryTargetError> {
        if let Self::Transaction(transaction) = self {
            let (resources, deadline) = self.budget(resources, deadline);
            let result = transaction
                .execute_manager_match_with_limits(
                    registry,
                    &validated,
                    resources.direct_with_deadline(cancellation.clone(), deadline),
                )
                .await?;
            Ok((validated, result))
        } else {
            self.execute(registry, validated, resources, cancellation, deadline)
                .await
        }
    }

    /// Inspect the program [`Self::execute`] would run for `validated`,
    /// using only policy this target has already captured.
    ///
    /// No transaction is opened and no proxy advertisement is fetched; an
    /// uncached proxy policy marks the explanation `provisional`.
    ///
    /// # Errors
    ///
    /// Returns the request, target, statement-ceiling, adapter or lowering
    /// refusal a typed-query terminal would return under `resources`, which
    /// this call constrains by the connection's ceiling as execution does.
    /// Provider capability checks need the open transaction and are not run.
    pub fn explain_match(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, QueryTargetError> {
        self.explain_selected(registry, validated, resources, false)
    }

    /// [`Self::explain_match`] for a manager read, which may also read the
    /// caller's borrowed write transaction.
    pub(crate) fn explain_manager_match(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, QueryTargetError> {
        self.explain_selected(registry, validated, resources, true)
    }

    fn explain_selected(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
        allow_write: bool,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, QueryTargetError> {
        use crate::match_request::selected_result_executor as executor;
        let policy = self.constrain(resources);
        let borrowed = match self {
            Self::Transaction(transaction) => Some((*transaction, allow_write)),
            _ => None,
        };
        executor::preflight_inspection(registry, validated, policy, borrowed)?;
        let limits = self.captured_manager_query_limits();
        let program = crate::execution_program::explain_match_for(
            registry,
            validated,
            self.captured_read_plan_inspector(),
            limits.supports_hydration,
        )
        .map_err(|error| QueryTargetError::Direct(executor::adapter_match_error(error).into()))?;
        let program = executor::explain_statement_budget(limits.annotate(program), policy)?;
        if let Some((transaction, _)) = borrowed {
            executor::require_reusable_borrow(transaction)?;
        }
        Ok(program)
    }

    /// Run one validated request under `resources` and `deadline`, both of
    /// which this call constrains by the connection's ceiling again, so a
    /// caller cannot exceed it.
    ///
    /// # Errors
    ///
    /// Returns the direct, proxy, or interruption failure. A proxy connection
    /// without the built-in route refuses with
    /// `proxy_exchange_caller_owned`; use [`ProxyQueryConnection::prepare`].
    pub async fn execute(
        &self,
        registry: &DescriptorRegistry,
        validated: ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<(ValidatedMatchRequest, ValidatedMatchResult), QueryTargetError> {
        // A session constrained when it was created already runs under this
        // budget; one that was not still cannot exceed the ceiling.
        let (resources, deadline) = self.budget(resources, deadline);
        match self {
            Self::Database(database) => {
                let result = database
                    .execute_match_with_limits(
                        registry,
                        &validated,
                        resources.direct_with_deadline(cancellation.clone(), deadline),
                    )
                    .await?;
                Ok((validated, result))
            }
            Self::Transaction(transaction) => {
                let result = transaction
                    .execute_match_with_limits(
                        registry,
                        &validated,
                        resources.direct_with_deadline(cancellation.clone(), deadline),
                    )
                    .await?;
                Ok((validated, result))
            }
            Self::Proxy(proxy) => {
                let Some(route) = &proxy.route else {
                    return Err(caller_owned_exchange().into());
                };
                proxy
                    .ensure_staged_advertisement(deadline, cancellation)
                    .await?;
                let pending =
                    proxy.prepare(registry, validated, resources, cancellation, deadline)?;
                let response = route
                    .exchange(
                        std::borrow::Cow::Borrowed(pending.request_bytes()),
                        deadline,
                        cancellation,
                    )
                    .await?;
                ProxyQueryConnection::finish(&pending, &response, cancellation, deadline)
            }
        }
    }
}

fn caller_owned_exchange() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        type_bridge_contract::error_code::ErrorCode::PROXY_EXCHANGE_CALLER_OWNED,
        type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage::new(
            "This proxy connection's exchange is performed by the caller",
        )
        .expect("static proxy diagnostic message is valid"),
    )
}

/// Read an authority route's reply: the server's signed refusal (an
/// executor that does not publish its authority answers one) becomes its
/// diagnostic; any other body is returned as is. Every SDK's authority
/// accessor reads replies through this.
///
/// # Errors
///
/// Returns the refusal's lowered diagnostic.
pub fn authority_route_reply(
    body: Vec<u8>,
    staged_advertisement: &[u8],
) -> Result<Vec<u8>, SdkExecutionDiagnostic> {
    let Ok(advertisement) = RemoteCapabilities::decode(staged_advertisement) else {
        return Ok(body);
    };
    let Ok(fingerprint) = advertisement.fingerprint() else {
        return Ok(body);
    };
    match type_bridge_contract::query_remote::decode_signed_staged_failure(
        &body,
        &fingerprint,
        advertisement.reply_key(),
        u64::try_from(type_bridge_contract::limits::MAX_REMOTE_ENVELOPE_BYTES).unwrap_or(u64::MAX),
        &crate::remote_signing::Ed25519RemoteReplyVerifier,
    ) {
        Ok(failure) => Err(failure
            .diagnostic()
            .map_or_else(lower_remote_query_diagnostic, lower_remote_query_diagnostic)),
        Err(_) => Ok(body),
    }
}

/// Read a `GET /v3/authority/fingerprint` body, exactly
/// `{"fingerprint":"<64 lowercase hex>"}`.
///
/// # Errors
///
/// Returns `proxy_authority_response_invalid` for any other body.
pub fn decode_authority_fingerprint_reply(body: &[u8]) -> Result<String, SdkExecutionDiagnostic> {
    crate::plan_authority::decode_authority_fingerprint(body).ok_or_else(|| {
        SdkExecutionDiagnostic::new(
            type_bridge_contract::error_code::ErrorCode::PROXY_AUTHORITY_RESPONSE_INVALID,
            type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage::new(
                "The proxy did not answer with its schema authority",
            )
            .expect("static message"),
        )
        .stored_value()
    })
}

#[cfg(test)]
pub(crate) mod policy_tests {
    use super::*;
    use type_bridge_contract::query_remote::{RemoteExecutorBinding, RemoteSigningPublicKey};

    fn advertisement(limits: QueryLimits) -> RemoteCapabilities {
        let mut caps = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
        caps.insert(
            type_bridge_contract::capability::CapabilityId::new(
                type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED,
            )
            .unwrap(),
        );
        RemoteCapabilities::new(
            caps,
            RemoteExecutorBinding::new("proxy-query-policy", "epoch-00000000001").unwrap(),
            RemoteSigningPublicKey::from_bytes([7; 32]),
        )
        .with_query_limits(limits)
        .unwrap()
    }

    #[tokio::test]
    async fn native_read_stacks_refuse_writes_before_transport() {
        let connection = connection(advertisement(QueryLimits::PLAN));
        let limits = QueryExecutionResourceLimits::default();
        let cancellation = AnswerCancellation::default();
        let deadline = QueryExecutionDeadline::for_limits(limits);
        let error = connection
            .execute_read_plans(
                &[crate::query_plan_exec::race::purchase("O1", "I1", "A1")],
                limits,
                &cancellation,
                deadline,
            )
            .await
            .unwrap_err();
        assert_eq!(
            error
                .into_diagnostic(SdkProviderOperation::Read)
                .code()
                .as_str(),
            "query_plan_read_only"
        );
        assert!(
            connection
                .execute_read_plans(&[], limits, &cancellation, deadline)
                .await
                .unwrap()
                .is_empty()
        );
    }

    struct WriteStackTransport {
        advertisement: RemoteCapabilities,
        signer: crate::remote_signing::RemoteReplySigningKey,
        mode: u8,
        seen: Arc<Mutex<Vec<Vec<u8>>>>,
        entered: Arc<tokio::sync::Notify>,
        reply_cancellation: AnswerCancellation,
    }
    impl StagedTransport for WriteStackTransport {
        fn staged_capabilities(
            &self,
        ) -> crate::session::backend::BoxFuture<'_, Result<Vec<u8>, QueryTargetError>> {
            panic!("the connection pins its advertisement")
        }
        fn exchange_staged<'a>(
            &'a self,
            bytes: &'a [u8],
        ) -> crate::session::backend::BoxFuture<'a, Result<Vec<u8>, QueryTargetError>> {
            use type_bridge_contract::query_remote::{
                StagedAnswer, StagedOutcome, StagedReply, StagedRequest,
            };
            self.seen.lock().unwrap().push(bytes.to_vec());
            self.entered.notify_one();
            Box::pin(async move {
                if self.mode == 2 {
                    return Err(QueryTargetError::Callback(Box::new(std::io::Error::other(
                        "caller cause",
                    ))));
                }
                if self.mode == 3 {
                    std::future::pending::<()>().await;
                }
                let request = StagedRequest::decode(
                    bytes,
                    &crate::query_plan_exec::race::schema(),
                    &self.advertisement,
                )
                .unwrap();
                let (outcome, answers) = if self.mode == 1 {
                    (
                        StagedOutcome::Failed {
                            diagnostic: SdkExecutionDiagnostic::from_code(
                                type_bridge_contract::error_code::ErrorCode::WRITE_POLICY_REFUSED,
                            ),
                        },
                        vec![],
                    )
                } else {
                    (
                        StagedOutcome::Committed,
                        request
                            .plans()
                            .iter()
                            .map(|_| StagedAnswer::Matched {
                                value: if self.mode == 4 { 0 } else { 1 },
                            })
                            .collect(),
                    )
                };
                if self.mode == 5 {
                    self.reply_cancellation.cancel();
                }
                Ok(StagedReply::new(&request, outcome, answers)
                    .unwrap()
                    .encode_signed(&request, &self.advertisement, &self.signer)
                    .unwrap())
            })
        }
    }
    fn write_stack_fixture(mode: u8) -> (ProxyQueryConnection, Arc<WriteStackTransport>) {
        let signer = crate::remote_signing::RemoteReplySigningKey::from_secret_bytes([0x47; 32]);
        let mut caps = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
        for name in [
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_WRITE,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_ANSWER_DIMENSIONS,
        ] {
            caps.insert(type_bridge_contract::capability::CapabilityId::new(name).unwrap());
        }
        let advertisement = RemoteCapabilities::new(
            caps,
            RemoteExecutorBinding::new("proxy-write-tests", "epoch-write-tests").unwrap(),
            signer.public_key(),
        );
        let transport = Arc::new(WriteStackTransport {
            advertisement: advertisement.clone(),
            signer,
            mode,
            seen: Arc::new(Mutex::new(vec![])),
            entered: Arc::new(tokio::sync::Notify::new()),
            reply_cancellation: AnswerCancellation::default(),
        });
        (
            connection(advertisement).with_staged_transport(transport.clone()),
            transport,
        )
    }
    fn purchase_entry(
        connection: &ProxyQueryConnection,
    ) -> type_bridge_contract::query_remote::StagedPlan {
        let plan = crate::query_plan_exec::race::purchase("O1", "I1", "A1");
        type_bridge_contract::query_remote::StagedPlan::new(
            &plan,
            plan.given_rows().unwrap().to_vec(),
            connection.authority.adapter_authority().declared(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn proxy_write_stack_preserves_plan_bytes_policy_and_signed_outcomes() {
        for mode in [0, 1, 2, 4] {
            let (connection, transport) = write_stack_fixture(mode);
            let entry = purchase_entry(&connection);
            let bytes = entry.plan().canonical_bytes().unwrap();
            let resources = QueryExecutionResourceLimits {
                items: 9,
                bytes: 100_000,
                graph_nodes: 11,
                attribute_values: 12,
                collection_members: 13,
                role_players: 14,
                statements: Some(1),
                ..Default::default()
            };
            let result = connection
                .execute_write_stack(
                    vec![entry],
                    resources,
                    &AnswerCancellation::default(),
                    QueryExecutionDeadline::for_limits(resources),
                )
                .await;
            let seen = transport.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            let request = type_bridge_contract::query_remote::StagedRequest::decode(
                &seen[0],
                &crate::query_plan_exec::race::schema(),
                &transport.advertisement,
            )
            .unwrap();
            assert_eq!(
                request.kind(),
                type_bridge_contract::query_remote::StagedKind::Write
            );
            assert_eq!(request.plans()[0].plan().canonical_bytes().unwrap(), bytes);
            let policy = request.limits();
            assert_eq!((policy.max_items, policy.max_bytes), (9, 100_000));
            assert_eq!(
                (
                    policy.max_graph_nodes,
                    policy.max_attribute_values,
                    policy.max_collection_members,
                    policy.max_role_players
                ),
                (Some(11), Some(12), Some(13), Some(14))
            );
            match mode {
                0 => assert_eq!(
                    result.unwrap(),
                    vec![crate::query_plan_exec::PlanAnswer::Matched(1)]
                ),
                4 => assert_eq!(
                    result.unwrap(),
                    vec![crate::query_plan_exec::PlanAnswer::Matched(0)]
                ),
                _ => {
                    let error = result.unwrap_err();
                    assert_eq!(
                        error.diagnostic().code().as_str(),
                        if mode == 1 {
                            "write_policy_refused"
                        } else {
                            "commit_outcome_unknown"
                        }
                    );
                    if mode == 2 {
                        let target = std::error::Error::source(&error)
                            .unwrap()
                            .downcast_ref::<QueryTargetError>()
                            .unwrap();
                        assert_eq!(
                            std::error::Error::source(target).unwrap().to_string(),
                            "caller cause"
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn proxy_write_stack_mapper_failure_or_cancellation_preserves_unknown_outcome() {
        for cancel in [false, true] {
            let (connection, transport) = write_stack_fixture(0);
            let resources = QueryExecutionResourceLimits::default();
            let cancellation = AnswerCancellation::default();
            let error = connection
                .execute_write_stack_mapped(
                    vec![purchase_entry(&connection)],
                    resources,
                    &cancellation,
                    QueryExecutionDeadline::for_limits(resources),
                    |answers| {
                        assert_eq!(
                            answers,
                            vec![crate::query_plan_exec::PlanAnswer::Matched(1)]
                        );
                        if cancel {
                            cancellation.cancel();
                            Ok(())
                        } else {
                            Err(SdkExecutionDiagnostic::new(
                                type_bridge_contract::error_code::ErrorCode::MAPPER_REJECTED,
                                type_bridge_contract::sdk_diagnostic::SdkDiagnosticMessage::new(
                                    "private mapper input",
                                )
                                .unwrap(),
                            ))
                        }
                    },
                )
                .await
                .unwrap_err();
            assert_eq!(error.diagnostic().code().as_str(), "commit_outcome_unknown");
            assert!(matches!(
                error.failure.as_deref(),
                Some(type_bridge_contract::failure::Failure::Indeterminate { .. })
            ));
            let target = std::error::Error::source(&error)
                .unwrap()
                .downcast_ref::<QueryTargetError>()
                .unwrap();
            let source = std::error::Error::source(target)
                .unwrap()
                .downcast_ref::<SdkExecutionDiagnostic>()
                .unwrap();
            assert_eq!(
                source.code().as_str(),
                if cancel {
                    "provider_cancelled"
                } else {
                    "mapper_rejected"
                }
            );
            assert!(!format!("{error} {error:?}").contains("private mapper input"));
            assert_eq!(transport.seen.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn proxy_write_stack_refuses_statement_limits_before_dispatch() {
        let (connection, transport) = write_stack_fixture(0);
        let resources = QueryExecutionResourceLimits {
            statements: Some(1),
            ..Default::default()
        };
        let error = connection
            .execute_write_stack(
                vec![purchase_entry(&connection), purchase_entry(&connection)],
                resources,
                &AnswerCancellation::default(),
                QueryExecutionDeadline::for_limits(resources),
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.diagnostic().code().as_str(),
            type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str()
        );
        assert!(transport.seen.lock().unwrap().is_empty());
        let cancellation = AnswerCancellation::default();
        cancellation.cancel();
        let error = connection
            .execute_write_stack(
                vec![purchase_entry(&connection)],
                resources,
                &cancellation,
                QueryExecutionDeadline::for_limits(resources),
            )
            .await
            .unwrap_err();
        assert_eq!(error.diagnostic().code().as_str(), "provider_cancelled");
        assert!(transport.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn proxy_write_stack_cancelled_during_reply_processing_remains_unknown() {
        let (connection, transport) = write_stack_fixture(5);
        let resources = QueryExecutionResourceLimits::default();
        let error = connection
            .execute_write_stack(
                vec![purchase_entry(&connection)],
                resources,
                &transport.reply_cancellation,
                QueryExecutionDeadline::for_limits(resources),
            )
            .await
            .unwrap_err();
        assert_eq!(error.diagnostic().code().as_str(), "commit_outcome_unknown");
        assert_eq!(transport.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn proxy_write_stack_captures_cancellation_and_deadline() {
        for cancel in [false, true] {
            let (connection, transport) = write_stack_fixture(3);
            let entry = purchase_entry(&connection);
            let cancellation = AnswerCancellation::default();
            let resources = QueryExecutionResourceLimits::default();
            let deadline = QueryExecutionDeadline::from_timeout_milliseconds(5000);
            let captured = cancellation.clone();
            let execution = tokio::spawn(async move {
                connection
                    .execute_write_stack(vec![entry], resources, &captured, deadline)
                    .await
            });
            transport.entered.notified().await;
            if cancel {
                cancellation.cancel();
            } else {
                tokio::time::advance(std::time::Duration::from_secs(5)).await;
            }
            tokio::task::yield_now().await;
            assert!(execution.is_finished());
            assert_eq!(
                execution
                    .await
                    .unwrap()
                    .unwrap_err()
                    .diagnostic()
                    .code()
                    .as_str(),
                "commit_outcome_unknown"
            );
            assert_eq!(transport.seen.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn staged_connections_share_the_cached_declared_schema() {
        let connection = connection(advertisement(QueryLimits::PLAN));
        let authority = connection.authority.adapter_authority();
        let advertisement = connection.staged_advertisement().unwrap();
        for _ in 0..2 {
            let staging = connection
                .staging(
                    Route::Exchange(Arc::new(|_| Box::pin(async { Ok(vec![]) }))),
                    &advertisement,
                )
                .unwrap();
            assert!(std::ptr::eq(staging.declared(), authority.declared()));
        }
    }

    pub(crate) fn inspection_connection() -> ProxyQueryConnection {
        connection(advertisement(QueryLimits::PLAN))
    }

    fn connection(advertisement: RemoteCapabilities) -> ProxyQueryConnection {
        connection_in_scope(advertisement, "proxy-policy-tests")
    }

    fn connection_in_scope(advertisement: RemoteCapabilities, scope: &str) -> ProxyQueryConnection {
        let schema = crate::query_plan_exec::race::schema();
        let authority = QueryAuthority::from_declared_bytes(
            &type_bridge_contract::schema::encode_declared_schema(&schema).unwrap(),
            scope,
            "typedb-3.13.6/v1",
        )
        .unwrap();
        ProxyQueryConnection::with_exchange(
            advertisement.encode().unwrap(),
            Arc::new(authority),
            Default::default(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn staged_fetch_keeps_application_errors_and_sdk_boundary_redacts_them() {
        struct Fails;
        impl StagedTransport for Fails {
            fn staged_capabilities(
                &self,
            ) -> crate::session::backend::BoxFuture<'_, Result<Vec<u8>, QueryTargetError>>
            {
                Box::pin(async {
                    Err(QueryTargetError::Callback(Box::new(std::io::Error::other(
                        "application cause",
                    ))))
                })
            }
            fn exchange_staged<'a>(
                &'a self,
                _: &'a [u8],
            ) -> crate::session::backend::BoxFuture<'a, Result<Vec<u8>, QueryTargetError>>
            {
                panic!("advertisement failure prevents dispatch")
            }
        }
        let legacy = RemoteCapabilities::new(
            type_bridge_contract::capability::CapabilitySet::new(),
            RemoteExecutorBinding::new("proxy-transport-test", "epoch-transport-test").unwrap(),
            RemoteSigningPublicKey::from_bytes([7; 32]),
        );
        let connection = connection(legacy).with_staged_transport(Arc::new(Fails));
        assert!(connection.staged_advertisement().is_none());
        let error = connection
            .staged_transaction_on_target(
                TransactionOptions::default(),
                &AnswerCancellation::default(),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(format!("{error:?}"), "Callback([REDACTED])");
        let QueryTargetError::Callback(source) = error else {
            panic!("application-owned error")
        };
        assert_eq!(source.to_string(), "application cause");
        let error = connection
            .staged_transaction(
                TransactionOptions::default(),
                &AnswerCancellation::default(),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.code().as_str(), "provider_operation_failed");
        assert!(!format!("{error:?}").contains("application cause"));
    }

    #[test]
    fn proxy_origins_share_only_the_same_executor_key_epoch_and_scope() {
        let base = advertisement(QueryLimits::PLAN);
        let original = connection(base.clone());
        let reopened = connection(base.clone());
        assert_eq!(original.execution_identity(), reopened.execution_identity());
        let mut limits = QueryLimits::PLAN;
        limits.structural.bindings = 1024;
        let policy_changed = connection(advertisement(limits));
        assert_eq!(
            original.execution_identity(),
            policy_changed.execution_identity()
        );
        let scope_changed = connection_in_scope(base.clone(), "another-proxy-scope");
        assert_ne!(
            original.execution_identity(),
            scope_changed.execution_identity()
        );
        for (identity, epoch, key) in [
            ("another-executor", "epoch-00000000001", [7; 32]),
            ("proxy-query-policy", "epoch-00000000002", [7; 32]),
            ("proxy-query-policy", "epoch-00000000001", [8; 32]),
        ] {
            let changed = connection(RemoteCapabilities::new(
                base.capabilities().clone(),
                RemoteExecutorBinding::new(identity, epoch).unwrap(),
                RemoteSigningPublicKey::from_bytes(key),
            ));
            assert_ne!(original.execution_identity(), changed.execution_identity());
        }
        assert_eq!(
            format!("{:?}", original.execution_identity()),
            "DatabaseExecutionIdentity([REDACTED])"
        );
    }

    #[tokio::test]
    async fn empty_manager_inspections_keep_uncached_proxy_assumptions_without_io() {
        use type_bridge_contract::{
            fingerprint::SemanticProfileId,
            id::{AttributeId, TypeId, TypeKind},
            projection::{BindingTarget, ProjectionConfig, ProjectionHandler},
            schema::{DocumentId, OwnsFactId},
            value::{CanonicalString, CanonicalValue},
        };
        use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
        let documents = SchemaDocumentSet::parse([(DocumentId::new("empty-manager.yaml").unwrap(),
            "format: typebridge.schema/v2\nattributes:\n  identifier: { value: string }\nentities:\n  person:\n    owns:\n      identifier: { key: true }\n")]).unwrap();
        let resolved = resolve(
            &normalize_documents(&documents).unwrap(),
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = crate::InstalledRuntimeProjection::try_new(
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
        let model = TypeId::new(TypeKind::Entity, "person").unwrap();
        let value = crate::ProjectedAttributeValue::try_new(
            &installed,
            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
            CanonicalValue::String(CanonicalString::new("empty").unwrap()),
        )
        .unwrap();
        let replacement = crate::ProjectedCreate::try_new(
            &installed,
            model.clone(),
            vec![(
                OwnsFactId::new(model.clone(), AttributeId::new("identifier").unwrap()).unwrap(),
                vec![value],
            )],
            vec![],
        )
        .unwrap();
        let filter = crate::ProjectedManagerFilter::try_new(&installed, model)
            .unwrap()
            .try_and_iids(&installed, &[])
            .unwrap();
        let mut requested = QueryLimits::PLAN;
        requested.structural.input_rows /= 2;
        let connection = connection(advertisement(QueryLimits::PLAN))
            .with_query_limits(requested)
            .unwrap();
        *connection.staged_cache() = None;
        let target = QueryTarget::Proxy(&connection);
        let control = || {
            crate::ProjectedManagerFilterInvocationControl::capture(
                Default::default(),
                Default::default(),
            )
        };
        let executor = crate::ProjectedManagerFilterExecutor::new(&installed);
        let mut explanations = Vec::new();
        for terminal in [
            crate::ProjectedManagerReadTerminal::All,
            crate::ProjectedManagerReadTerminal::First,
            crate::ProjectedManagerReadTerminal::Count,
            crate::ProjectedManagerReadTerminal::Exists,
        ] {
            explanations.push(
                executor
                    .explain_on_target(target, &filter, terminal, control())
                    .unwrap(),
            );
        }
        explanations.push(
            executor
                .explain_update_on_target(target, &filter, replacement.clone(), control())
                .unwrap(),
        );
        explanations.push(
            executor
                .explain_delete_on_target(target, &filter, control())
                .unwrap(),
        );
        for program in explanations {
            assert!(program.steps.is_empty());
            assert_eq!(
                program.provisional.unwrap().assumed_query_limits["input_rows"],
                requested.structural.input_rows
            );
        }
        assert!(
            executor
                .all_on_target(target, &filter, control())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            executor
                .update_on_target(target, &filter, replacement, control())
                .await
                .unwrap()
                .items()
                .is_empty()
        );
        executor
            .delete_on_target(target, &filter, control())
            .await
            .unwrap();
        assert!(connection.staged_cache().is_none());
    }

    #[test]
    fn uncached_proxy_inspection_keeps_its_assumed_limits_snapshot() {
        let mut requested = QueryLimits::PLAN;
        requested.structural.input_rows /= 2;
        let mut server = requested;
        server.structural.input_rows /= 2;
        let connection = connection(advertisement(server))
            .with_query_limits(requested)
            .unwrap();
        *connection.staged_cache() = None;
        // Sequential pinning proves snapshot ownership; this is not a race test.
        let captured = QueryTarget::Proxy(&connection).captured_manager_query_limits();
        assert!(!captured.supports_hydration);
        assert_eq!(captured.as_ref().map(|limits| **limits), Some(requested));
        let connection = connection
            .with_staged_advertisement(advertisement(server).encode().unwrap())
            .unwrap();
        let empty =
            crate::execution_program::ExecutionProgramExplanation::from_steps(vec![]).unwrap();
        let provisional = captured.annotate(empty.clone());
        assert_eq!(
            provisional.provisional.unwrap().assumed_query_limits["input_rows"],
            requested.structural.input_rows
        );
        let pinned = QueryTarget::Proxy(&connection).captured_manager_query_limits();
        assert_eq!(pinned.as_ref().map(|limits| **limits), Some(server));
        assert!(pinned.annotate(empty).provisional.is_none());
    }

    #[test]
    fn proxy_query_policy_intersects_every_dimension_and_shares_custom_values() {
        let default = connection(advertisement(QueryLimits::PLAN));
        assert_eq!(default.query_limits(), QueryLimits::PLAN);
        assert!(default.shared_query_limits().is_none());
        let mut server = QueryLimits::PLAN;
        server.structural.bindings = 768;
        server.structural.boolean_terms = 300;
        server.structural.predicate_depth = 16;
        server.codec.max_bytes /= 2;
        let mut client = QueryLimits::PLAN;
        client.structural.bindings = 1024;
        client.structural.boolean_terms = 512;
        client.structural.predicate_depth = 32;
        client.structural.input_rows /= 2;
        let connection = connection(advertisement(server))
            .with_query_limits(client)
            .unwrap();
        let effective = client.min(server);
        assert_eq!(connection.query_limits(), effective);
        for name in QueryLimits::FIELDS {
            assert_eq!(
                effective.get(name),
                Some(client.get(name).unwrap().min(server.get(name).unwrap()))
            );
        }
        let first = connection.shared_query_limits().unwrap();
        let second = connection.shared_query_limits().unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let connection = connection.with_query_limits(server).unwrap();
        assert!(Arc::ptr_eq(
            connection.requested_query_limits.as_ref().unwrap(),
            &connection.shared_query_limits().unwrap()
        ));
    }

    #[test]
    fn staged_advertisement_recomputes_policy_and_invalid_values_are_refused() {
        let mut requested = QueryLimits::PLAN;
        requested.structural.bindings = 1024;
        requested.structural.boolean_terms = 512;
        let mut server = requested;
        server.structural.bindings = 512;
        server.structural.boolean_terms = 300;
        let connection = connection(advertisement(QueryLimits::PLAN))
            .with_query_limits(requested)
            .unwrap();
        assert_eq!(connection.query_limits(), QueryLimits::PLAN);
        let connection = connection
            .with_staged_advertisement(advertisement(server).encode().unwrap())
            .unwrap();
        assert_eq!(connection.query_limits(), requested.min(server));
        let mut invalid = requested;
        invalid.structural.bindings = 0;
        assert!(connection.with_query_limits(invalid).is_err());
    }
    #[tokio::test]
    async fn raw_context_uses_only_the_raw_transport_seam() {
        use crate::session::backend::BoxFuture;
        use crate::session::raw::RawQueryError;
        struct RawOnly;
        impl StagedTransport for RawOnly {
            fn staged_capabilities(&self) -> BoxFuture<'_, Result<Vec<u8>, QueryTargetError>> {
                panic!("raw fetched a typed advertisement")
            }
            fn exchange_staged<'a>(
                &'a self,
                _: &'a [u8],
            ) -> BoxFuture<'a, Result<Vec<u8>, QueryTargetError>> {
                panic!("raw used the staged endpoint")
            }
            fn exchange_raw<'a>(
                &'a self,
                request: &'a [u8],
            ) -> BoxFuture<'a, Result<Vec<u8>, RawQueryError>> {
                Box::pin(async move {
                    let request: serde_json::Value = serde_json::from_slice(request).unwrap();
                    assert_eq!(request["query"], "unchecked text");
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;
                    let expiry = request["expires_at_unix_ms"].as_u64().unwrap();
                    assert!(expiry > now && expiry <= now + 5_000);
                    Ok(b"raw answer".to_vec())
                })
            }
        }
        let advertised = advertisement(QueryLimits::PLAN)
            .with_admission_window_milliseconds(5_000)
            .unwrap();
        let connection = connection(advertised);
        assert_eq!(
            connection
                .raw_transaction(crate::TxType::Write)
                .err()
                .unwrap()
                .code,
            "raw_unsupported"
        );
        let connection = connection.with_staged_transport(Arc::new(RawOnly));
        let mut transaction = connection.raw_transaction(crate::TxType::Write).unwrap();
        assert_eq!(
            transaction.execute_query("unchecked text").await.unwrap(),
            b"raw answer"
        );
        transaction.commit().await.unwrap();
    }
}
