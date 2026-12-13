#![deny(missing_docs)]
//! Proxy connections: generated queries executed by a TypeBridge server, one
//! authenticated exchange per terminal.

use crate::ErrorCode;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use type_bridge_contract::limits::{QueryLimits, QueryLimitsError};
use type_bridge_contract::query_remote::RemoteCapabilities;
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::plan_authority::QueryAuthority;
use type_bridge_orm::session::StagedTransport;
use type_bridge_orm::session::staged::TransactionOptions;
use type_bridge_orm::{
    AnswerCancellation, AnswerTransport, InstalledRuntimeProjection, ProxyEndpoint,
    ProxyHttpTransport, ProxyQueryConnection, QueryExecutionDeadline, QueryExecutionResourceLimits,
    QueryTarget, QueryTargetError, RemoteModelQueryError, ValidatedMatchRequest,
    ValidatedMatchResult, lower_remote_query_diagnostic,
};

use crate::Result;
use crate::error::Error;
use crate::query::QuerySession;
use crate::schema::{Schema, SchemaPackage, Unbound};
use crate::staged::Transaction;

/// A caller-owned exchange with a TypeBridge server, for hosts that route or
/// authenticate requests themselves. [`ProxyConnectionPolicy::new`] uses the
/// built-in HTTP transport instead.
///
/// Implementations return the exact `/v3/capabilities` bytes and perform
/// exactly one `/v3/staged` exchange per terminal.
pub trait ProxyExchange: Send + Sync + 'static {
    /// Exchange one `/v3/raw` request, preserving raw provider errors.
    /// The default refuses: raw requests never fall back to typed routes.
    fn exchange_raw<'a>(
        &'a self,
        _request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
        Box::pin(async {
            Err(Error::coded(
                ErrorCode::RAW_UNSUPPORTED,
                Vec::new(),
                "this proxy exchange does not support raw queries",
                None,
            ))
        })
    }

    /// Fetch the executor's exact signed `GET /v3/capabilities`
    /// advertisement.
    fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>>;

    /// Exchange one exact `POST /v3/staged` request for its exact signed
    /// reply.
    fn exchange<'a>(
        &'a self,
        request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>>;

    /// Fetch the exact `GET /v3/authority/fingerprint` body. The default
    /// refuses; exchanges opt in. No query path calls it.
    fn authority_fingerprint(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Err(authority_route_unsupported()) })
    }

    /// Download the exact `GET /v3/authority` bytes. The default refuses;
    /// exchanges opt in. No query path calls it.
    fn schema_authority(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Err(authority_route_unsupported()) })
    }
}

fn authority_route_unsupported() -> Error {
    Error::coded(
        ErrorCode::PROXY_AUTHORITY_ROUTE_UNSUPPORTED,
        Vec::new(),
        "The proxy route does not reach the schema authority endpoints",
        None,
    )
}

enum ProxyRoute {
    Endpoint(ProxyEndpoint),
    Http(ProxyHttpTransport),
    Exchange(Arc<dyn ProxyExchange>),
}

/// Configuration of a proxy connection: where requests go, the answer-limit
/// ceiling every session inherits, and optionally a pinned advertisement.
///
/// Both limits start at the proxy defaults
/// ([`QueryExecutionResourceLimits::default_for`] on
/// [`AnswerTransport::Proxy`]), the wire ceilings a default server enforces.
pub struct ProxyConnectionPolicy {
    scope: Option<String>,
    semantic_profile: Option<String>,
    connection_limits: QueryExecutionResourceLimits,
    answer_limits: QueryExecutionResourceLimits,
    caller_item_limit: Option<u64>,
    route: ProxyRoute,
    advertisement: Option<Vec<u8>>,
    staged_advertisement: Option<Vec<u8>>,
    admission_window_milliseconds: std::num::NonZeroU64,
    query_limits: Option<Arc<QueryLimits>>,
}

impl std::fmt::Debug for ProxyConnectionPolicy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ProxyConnectionPolicy([REDACTED])")
    }
}

impl ProxyConnectionPolicy {
    /// Reach the server at `endpoint` with the built-in HTTP transport.
    #[must_use]
    pub fn new(endpoint: ProxyEndpoint) -> Self {
        Self::with_route(ProxyRoute::Endpoint(endpoint))
    }

    /// Reach the server through a caller-owned exchange.
    #[must_use]
    pub fn with_exchange(exchange: impl ProxyExchange) -> Self {
        Self::with_route(ProxyRoute::Exchange(Arc::new(exchange)))
    }

    fn with_route(route: ProxyRoute) -> Self {
        Self {
            scope: None,
            semantic_profile: None,
            connection_limits: QueryExecutionResourceLimits::default_for(AnswerTransport::Proxy),
            answer_limits: QueryExecutionResourceLimits::default_for(AnswerTransport::Proxy),
            caller_item_limit: None,
            route,
            advertisement: None,
            staged_advertisement: None,
            admission_window_milliseconds: std::num::NonZeroU64::new(
                type_bridge_contract::query_remote::DEFAULT_ADMISSION_WINDOW_MILLISECONDS,
            )
            .unwrap(),
            query_limits: None,
        }
    }

    /// Configure the finite request delivery window (default 60000 ms).
    /// The server may tighten this window; it does not limit execution.
    #[must_use]
    pub const fn admission_window_milliseconds(
        mut self,
        milliseconds: std::num::NonZeroU64,
    ) -> Self {
        self.admission_window_milliseconds = milliseconds;
        self
    }

    /// Select independent query limits, tightened by the server advertisement.
    /// # Errors
    /// Returns unsupported limits before any connection I/O.
    pub fn query_limits(mut self, limits: QueryLimits) -> Result<Self> {
        let limits = limits.validate_plan().map_err(query_limits_error)?;
        self.query_limits = (limits != QueryLimits::PLAN).then(|| Arc::new(limits));
        Ok(self)
    }

    /// Pin the staged (`GET /v3/capabilities`) advertisement, provisioned
    /// out of band. It must name the same executor and reply key as the
    /// connection's advertisement; staged transactions then never fetch it.
    #[must_use]
    pub fn staged_advertisement(mut self, staged_advertisement: Vec<u8>) -> Self {
        self.staged_advertisement = Some(staged_advertisement);
        self
    }

    /// Set the deadline for connecting, which fetches the advertisement.
    #[must_use]
    pub const fn connection_limits(mut self, limits: QueryExecutionResourceLimits) -> Self {
        self.connection_limits = limits.effective();
        self
    }

    /// Set the ceiling every session of this connection is constrained by.
    #[must_use]
    pub const fn answer_limits(mut self, limits: QueryExecutionResourceLimits) -> Self {
        self.answer_limits = limits.effective();
        self.caller_item_limit = Some(limits.items);
        self
    }

    /// Use these exact advertisement bytes, provisioned out of band, instead
    /// of fetching them when connecting.
    #[must_use]
    pub fn advertisement(mut self, advertisement: Vec<u8>) -> Self {
        self.advertisement = Some(advertisement);
        self
    }

    /// Name the managed scope and semantic profile for a schema package that
    /// does not embed its authority. A package that embeds them must agree.
    #[must_use]
    pub fn authority(
        mut self,
        scope: impl Into<String>,
        semantic_profile: impl Into<String>,
    ) -> Self {
        self.scope = Some(scope.into());
        self.semantic_profile = Some(semantic_profile.into());
        self
    }
}

fn query_limits_error(error: QueryLimitsError) -> Error {
    Error::model_validation(
        crate::error::ModelValidationPhase::Input,
        ErrorCode::QUERY_LIMITS_INVALID,
        vec![],
        error.to_string(),
        None,
    )
}

struct RemoteRuntime {
    connection: ProxyQueryConnection,
    /// The caller-owned exchange, kept so its own errors reach the caller.
    exchange: Option<Arc<dyn ProxyExchange>>,
    /// The executor's staged advertisement, which signs its refusals.
    advertisement: Option<Arc<[u8]>>,
    answer_limits: QueryExecutionResourceLimits,
}

/// A caller exchange's raw failure in the form the raw runtime carries: the
/// received code, TypeDB's text and code, the HTTP status and the commit
/// outcome survive the round trip back to the caller.
fn raw_query_error(error: Error) -> type_bridge_orm::session::raw::RawQueryError {
    let text = |name: &str| match error.details().get(name) {
        Some(crate::ErrorDetail::Text(value) | crate::ErrorDetail::QueryIdentity(value)) => {
            Some(value.clone())
        }
        _ => None,
    };
    let status = match error.details().get("status") {
        Some(crate::ErrorDetail::Long(status)) => u16::try_from(*status).unwrap_or(400),
        _ => 400,
    };
    type_bridge_orm::session::raw::RawQueryError {
        code: text("remote_code").unwrap_or_else(|| error.code().as_str().to_owned()),
        message: error.message().to_owned(),
        status,
        details: None,
        provider_code: text("provider_code"),
        commit_outcome: error.commit_failure().map(|outcome| match outcome {
            crate::CommitFailure::OutcomeUnknown => {
                type_bridge_orm::CommitFailureCertainty::Unknown
            }
            _ => type_bridge_orm::CommitFailureCertainty::DefinitelyAborted,
        }),
        outcome_unknown: false,
    }
}

struct ExchangeTransport(Arc<dyn ProxyExchange>);
impl StagedTransport for ExchangeTransport {
    fn exchange_raw<'a>(
        &'a self,
        request: &'a [u8],
    ) -> type_bridge_orm::session::backend::BoxFuture<
        'a,
        std::result::Result<Vec<u8>, type_bridge_orm::session::raw::RawQueryError>,
    > {
        Box::pin(async move { self.0.exchange_raw(request).await.map_err(raw_query_error) })
    }

    fn staged_capabilities(
        &self,
    ) -> type_bridge_orm::session::backend::BoxFuture<
        '_,
        std::result::Result<Vec<u8>, QueryTargetError>,
    > {
        Box::pin(async move {
            self.0
                .capabilities()
                .await
                .map_err(|error| QueryTargetError::Callback(Box::new(error)))
        })
    }

    fn exchange_staged<'a>(
        &'a self,
        bytes: &'a [u8],
    ) -> type_bridge_orm::session::backend::BoxFuture<
        'a,
        std::result::Result<Vec<u8>, QueryTargetError>,
    > {
        Box::pin(async move {
            self.0
                .exchange(bytes)
                .await
                .map_err(|error| QueryTargetError::Callback(Box::new(error)))
        })
    }

    fn authority_fingerprint(
        &self,
    ) -> type_bridge_orm::session::backend::BoxFuture<
        '_,
        std::result::Result<Vec<u8>, QueryTargetError>,
    > {
        Box::pin(async move {
            self.0
                .authority_fingerprint()
                .await
                .map_err(|error| QueryTargetError::Callback(Box::new(error)))
        })
    }

    fn schema_authority(
        &self,
    ) -> type_bridge_orm::session::backend::BoxFuture<
        '_,
        std::result::Result<Vec<u8>, QueryTargetError>,
    > {
        Box::pin(async move {
            self.0
                .schema_authority()
                .await
                .map_err(|error| QueryTargetError::Callback(Box::new(error)))
        })
    }
}

/// A proxy connection branded by schema `S`. Each generated query terminal
/// is one exchange with the server; a staged [`ProxyDatabase::transaction`]
/// sends its whole stack as one signed `query-remote/v3` exchange at commit.
pub struct ProxyDatabase<S: Schema = Unbound> {
    options: Option<ProxyConnectionPolicy>,
    runtime: Option<Arc<RemoteRuntime>>,
    installed: Option<Arc<InstalledRuntimeProjection>>,
    registry: Option<Arc<DescriptorRegistry>>,
    /// Limits tighter than the connection's, set by [`Self::with_limits`].
    limits: Option<Box<QueryExecutionResourceLimits>>,
    /// Set by [`Self::with_cancellation`].
    cancellation: Option<AnswerCancellation>,
    marker: PhantomData<fn() -> S>,
}

impl<S: Schema> std::fmt::Debug for ProxyDatabase<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyDatabase")
            .field("schema_bound", &self.installed.is_some())
            .finish_non_exhaustive()
    }
}

impl ProxyDatabase<Unbound> {
    /// Open the route and fetch the executor's advertisement, unless one is
    /// pinned, then validate it.
    pub async fn connect(options: ProxyConnectionPolicy) -> Result<Self> {
        Self::connect_with_cancellation(options, AnswerCancellation::default()).await
    }

    /// [`Self::connect`] with a cancellation owner for the advertisement
    /// fetch.
    pub async fn connect_with_cancellation(
        mut options: ProxyConnectionPolicy,
        cancellation: AnswerCancellation,
    ) -> Result<Self> {
        let deadline = QueryExecutionDeadline::for_limits(options.connection_limits);
        if let ProxyRoute::Endpoint(endpoint) = &options.route {
            options.route =
                ProxyRoute::Http(ProxyHttpTransport::open(endpoint).map_err(connect_error)?);
        }
        let advertisement = match (options.advertisement.take(), &options.route) {
            (Some(pinned), _) => pinned,
            (None, ProxyRoute::Http(http)) => http
                .staged_capabilities(deadline, &cancellation)
                .await
                .map_err(connect_error)?,
            (None, ProxyRoute::Exchange(exchange)) => {
                await_proxy(exchange.capabilities(), &cancellation, deadline).await?
            }
            (None, ProxyRoute::Endpoint(_)) => unreachable!("the endpoint was opened above"),
        };
        let capabilities = RemoteCapabilities::decode(&advertisement).map_err(remote_diagnostic)?;
        options.admission_window_milliseconds = options.admission_window_milliseconds.min(
            std::num::NonZeroU64::new(capabilities.admission_window_milliseconds())
                .expect("advertised admission windows are nonzero"),
        );
        options.advertisement = Some(advertisement);
        Ok(Self {
            options: Some(options),
            runtime: None,
            installed: None,
            registry: None,
            limits: None,
            cancellation: None,
            marker: PhantomData,
        })
    }

    /// Verify and bind one generated schema package and its remote authority.
    pub fn with_schema<S: Schema>(mut self, schema: SchemaPackage<S>) -> Result<ProxyDatabase<S>> {
        let (installed, embedded_authority) = schema.verify_and_install_with_authority()?;
        let registry = installed.shared_match_registry().map_err(Error::from_orm)?;
        let options = self.options.take().ok_or_else(|| {
            Error::coded(
                ErrorCode::INTERNAL_FAILURE,
                Vec::new(),
                "proxy connection policy is unavailable",
                None,
            )
        })?;
        let authority = if let Some(embedded) = embedded_authority {
            let embedded_scope = embedded.managed_scope().id().as_str();
            let embedded_profile = embedded.semantic_profile().id().as_str();
            if options
                .scope
                .as_deref()
                .is_some_and(|scope| scope != embedded_scope)
                || options
                    .semantic_profile
                    .as_deref()
                    .is_some_and(|profile| profile != embedded_profile)
            {
                return Err(Error::coded(
                    ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH,
                    Vec::new(),
                    "proxy policy authority disagrees with the generated schema authority",
                    None,
                ));
            }
            let declared =
                type_bridge_contract::schema::encode_declared_schema(embedded.declared_schema())
                    .map_err(|error| {
                        Error::coded(
                            ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
                            Vec::new(),
                            "verified generated authority cannot reconstruct its declaration",
                            Some(Box::new(error)),
                        )
                    })?;
            QueryAuthority::from_declared_bytes(&declared, embedded_scope, embedded_profile)
                .map_err(remote_diagnostic)?
        } else {
            let declared = schema.declared_schema_json().ok_or_else(|| {
                Error::coded(
                    ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
                    Vec::new(),
                    "generated schema package omits remote declared-schema authority",
                    None,
                )
            })?;
            let scope = options.scope.as_deref().ok_or_else(|| {
                Error::coded(
                    ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
                    Vec::new(),
                    "schema package has no embedded managed scope",
                    None,
                )
            })?;
            let semantic_profile = options.semantic_profile.as_deref().ok_or_else(|| {
                Error::coded(
                    ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
                    Vec::new(),
                    "schema package has no embedded semantic profile",
                    None,
                )
            })?;
            QueryAuthority::from_declared_bytes(declared.as_bytes(), scope, semantic_profile)
                .map_err(remote_diagnostic)?
        };
        if !authority.matches_semantic_fingerprint(installed.projection().semantic_fingerprint()) {
            return Err(Error::coded(
                ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH,
                Vec::new(),
                "remote declared-schema authority does not match the generated projection",
                None,
            ));
        }
        let advertisement = options.advertisement.ok_or_else(|| {
            Error::coded(
                ErrorCode::INTERNAL_FAILURE,
                Vec::new(),
                "remote capability advertisement is unavailable",
                None,
            )
        })?;
        let (http, exchange) = match options.route {
            ProxyRoute::Http(http) => (Some(http), None),
            ProxyRoute::Exchange(exchange) => (None, Some(exchange)),
            ProxyRoute::Endpoint(_) => unreachable!("the endpoint is opened when connecting"),
        };
        let connection = ProxyQueryConnection::new(
            http,
            advertisement,
            Arc::new(authority),
            options.answer_limits,
        )
        .map_err(connect_error)?
        .with_admission_window_milliseconds(options.admission_window_milliseconds)
        .with_caller_item_limit(options.caller_item_limit);
        let connection = match options.query_limits {
            Some(limits) => connection
                .with_query_limits(*limits)
                .map_err(query_limits_error)?,
            None => connection,
        };
        let connection = match options.staged_advertisement {
            Some(staged) => connection
                .with_staged_advertisement(staged)
                .map_err(connect_error)?,
            None => connection,
        };
        let connection = match &exchange {
            Some(exchange) => {
                connection.with_staged_transport(Arc::new(ExchangeTransport(Arc::clone(exchange))))
            }
            None => connection,
        };
        let runtime = Arc::new(RemoteRuntime {
            advertisement: connection.staged_advertisement(),
            connection,
            exchange,
            answer_limits: options.answer_limits,
        });
        Ok(ProxyDatabase {
            options: None,
            runtime: Some(runtime),
            installed: Some(installed),
            registry: Some(registry),
            limits: None,
            cancellation: None,
            marker: PhantomData,
        })
    }
}

impl<S: crate::schema::PlanSchema> ProxyDatabase<S> {
    /// A handle over the same proxy connection whose plans and transactions
    /// run under `limits`. Limits only tighten: a limit looser than this
    /// handle's own (the connection's policy) is clamped to it.
    #[must_use]
    pub fn with_limits(&self, limits: QueryExecutionResourceLimits) -> Self {
        Self {
            options: None,
            runtime: self.runtime.clone(),
            installed: self.installed.clone(),
            registry: self.registry.clone(),
            limits: Some(Box::new(limits.constrained_by(self.answer_limits()))),
            cancellation: self.cancellation.clone(),
            marker: PhantomData,
        }
    }

    /// A handle over the same proxy connection whose step reads, writes
    /// and transactions are interrupted when `token`, or a token this
    /// handle was derived with, is cancelled. A cancelled read answers
    /// `provider_cancelled`; nothing is sent when it is cancelled before
    /// the exchange, and a pending exchange is abandoned.
    #[must_use]
    pub fn with_cancellation(&self, token: AnswerCancellation) -> Self {
        Self {
            options: None,
            runtime: self.runtime.clone(),
            installed: self.installed.clone(),
            registry: self.registry.clone(),
            limits: self.limits.clone(),
            cancellation: Some(match &self.cancellation {
                Some(own) => own.join(&token),
                None => token,
            }),
            marker: PhantomData,
        }
    }

    /// The token this handle's step operations answer to.
    pub(crate) fn cancellation(&self) -> AnswerCancellation {
        self.cancellation.clone().unwrap_or_default()
    }
}

impl<S: Schema> ProxyDatabase<S> {
    /// The limits this handle's operations run under: the connection's, or
    /// the tighter ones of [`ProxyDatabase::with_limits`].
    pub(crate) fn answer_limits(&self) -> QueryExecutionResourceLimits {
        self.limits.as_deref().copied().unwrap_or_else(|| {
            self.runtime
                .as_ref()
                .map(|runtime| runtime.connection.answer_limits())
                .unwrap_or_default()
        })
    }

    /// Open a single-query raw context. It does not require a schema binding.
    pub async fn raw_transaction(
        &self,
        kind: crate::raw::TransactionKind,
    ) -> crate::Result<crate::RawTransaction> {
        if let Some(runtime) = &self.runtime {
            return runtime
                .connection
                .raw_transaction(kind.into())
                .map(crate::RawTransaction::new)
                .map_err(Error::from_raw);
        }
        let options = self
            .options
            .as_ref()
            .expect("connected proxy retains its route");
        let exchange: type_bridge_orm::session::raw::RawExchangeFn = match &options.route {
            ProxyRoute::Http(http) => http.raw_exchange(kind.into()),
            ProxyRoute::Exchange(exchange) => {
                let exchange = Arc::clone(exchange);
                Arc::new(move |request| {
                    let exchange = Arc::clone(&exchange);
                    Box::pin(async move {
                        exchange
                            .exchange_raw(&request)
                            .await
                            .map_err(raw_query_error)
                    })
                })
            }
            ProxyRoute::Endpoint(_) => unreachable!("connected endpoint is opened"),
        };
        Ok(crate::RawTransaction::new(
            type_bridge_orm::session::raw::RawTransaction::proxy(
                exchange,
                kind.into(),
                options.admission_window_milliseconds,
            ),
        ))
    }

    /// Raw, unchecked TypeQL: the escape hatch. The TypeQL text is sent
    /// to TypeDB as written, and TypeDB's output comes back as it
    /// answered, in this SDK's native data types. TypeBridge adds no
    /// validation, rewriting, hydration, hooks, limits or extra
    /// queries. It runs in read, write and schema transactions and
    /// accepts any TypeQL, schema-breaking changes included. The caller
    /// owns its correctness; TypeBridge makes no promise about its
    /// effects. On a proxy connection it posts to the server's opt-in
    /// `/v3/raw` endpoint, which is off by default.
    pub async fn execute_query(
        &self,
        query: &str,
        kind: crate::raw::TransactionKind,
    ) -> crate::Result<serde_json::Value> {
        self.raw_transaction(kind).await?.execute_one(query).await
    }

    /// Fetch the server's schema-authority fingerprint on demand: the 64-hex
    /// authority fingerprint embedded in the bytes
    /// [`Self::schema_authority`] downloads.
    ///
    /// Compare it with [`SchemaPackage::authority_fingerprint`] or
    /// [`SchemaAuthority::fingerprint`](crate::SchemaAuthority::fingerprint)
    /// to ask "is my copy current?". It does not require a schema binding.
    /// No query path calls it: queries never fetch or compare the authority,
    /// they run and fail (for example with `stale_schema`) when the schema
    /// changed.
    ///
    /// # Errors
    ///
    /// Returns the transport, deadline or cancellation error,
    /// `proxy_authority_route_unsupported` for an exchange that does not
    /// opt in, or `proxy_authority_response_invalid` when the server does not
    /// answer with a fingerprint.
    pub async fn authority_fingerprint(&self) -> Result<String> {
        self.authority_fingerprint_with_cancellation(AnswerCancellation::default())
            .await
    }

    /// [`Self::authority_fingerprint`] with a cancellation owner.
    pub async fn authority_fingerprint_with_cancellation(
        &self,
        cancellation: AnswerCancellation,
    ) -> Result<String> {
        if let Some(runtime) = self
            .runtime
            .as_ref()
            .filter(|runtime| runtime.exchange.is_none())
        {
            return runtime
                .connection
                .authority_fingerprint(&cancellation)
                .await
                .map_err(connect_error);
        }
        let body = self.authority_route(true, &cancellation).await?;
        type_bridge_orm::decode_authority_fingerprint_reply(&body).map_err(connect_error)
    }

    /// Download the server's exact canonical schema-authority bytes on
    /// demand. Verify them with
    /// [`SchemaAuthority::from_bytes`](crate::SchemaAuthority::from_bytes)
    /// and the fingerprint before use; this call does not verify them. It
    /// does not require a schema binding, and no query path calls it.
    ///
    /// # Errors
    ///
    /// As [`Self::authority_fingerprint`], with the canonical
    /// schema-authority byte ceiling.
    pub async fn schema_authority(&self) -> Result<Vec<u8>> {
        self.schema_authority_with_cancellation(AnswerCancellation::default())
            .await
    }

    /// [`Self::schema_authority`] with a cancellation owner.
    pub async fn schema_authority_with_cancellation(
        &self,
        cancellation: AnswerCancellation,
    ) -> Result<Vec<u8>> {
        self.authority_route(false, &cancellation).await
    }

    /// Fetch one authority route under the connection's answer limits and
    /// read the server's signed refusal as its diagnostic.
    async fn authority_route(
        &self,
        fingerprint: bool,
        cancellation: &AnswerCancellation,
    ) -> Result<Vec<u8>> {
        if let Some(runtime) = &self.runtime {
            let Some(exchange) = runtime.exchange.clone() else {
                return runtime
                    .connection
                    .schema_authority(cancellation)
                    .await
                    .map_err(connect_error);
            };
            let deadline = QueryExecutionDeadline::for_limits(runtime.answer_limits);
            let body = if fingerprint {
                await_proxy(exchange.authority_fingerprint(), cancellation, deadline).await?
            } else {
                await_proxy(exchange.schema_authority(), cancellation, deadline).await?
            };
            return match &runtime.advertisement {
                Some(advertisement) => type_bridge_orm::authority_route_reply(body, advertisement)
                    .map_err(connect_error),
                None => Ok(body),
            };
        }
        let options = self.options.as_ref().ok_or_else(remote_not_bound)?;
        let deadline = QueryExecutionDeadline::for_limits(options.answer_limits);
        let body = match &options.route {
            ProxyRoute::Exchange(exchange) => {
                if fingerprint {
                    await_proxy(exchange.authority_fingerprint(), cancellation, deadline).await?
                } else {
                    await_proxy(exchange.schema_authority(), cancellation, deadline).await?
                }
            }
            ProxyRoute::Http(http) => if fingerprint {
                http.authority_fingerprint(deadline, cancellation).await
            } else {
                http.schema_authority(deadline, cancellation).await
            }
            .map_err(connect_error)?,
            ProxyRoute::Endpoint(_) => unreachable!("connected endpoint is opened"),
        };
        match options
            .staged_advertisement
            .as_deref()
            .or(options.advertisement.as_deref())
        {
            Some(advertisement) => {
                type_bridge_orm::authority_route_reply(body, advertisement).map_err(connect_error)
            }
            None => Ok(body),
        }
    }

    fn manager_target(&self) -> Option<crate::manager_target::ManagerTarget<'_>> {
        self.installed
            .as_deref()
            .zip(self.runtime.as_deref())
            .map(
                |(installed, runtime)| crate::manager_target::ManagerTarget {
                    installed,
                    target: QueryTarget::Proxy(&runtime.connection),
                },
            )
    }

    /// Create a lightweight exact entity manager using this proxy connection.
    #[doc(hidden)]
    pub fn entities<M>(&self) -> crate::entity_manager::EntityManager<'_, S, M>
    where
        M: crate::__codegen::EntityModel<Schema = S>,
    {
        crate::entity_manager::EntityManager::for_target(self.manager_target())
    }

    /// Create a lightweight exact relation manager using this proxy connection.
    #[doc(hidden)]
    pub fn relations<M>(&self) -> crate::relation_manager::RelationManager<'_, S, M>
    where
        M: crate::__codegen::RelationModel<Schema = S>,
    {
        crate::relation_manager::RelationManager::for_target(self.manager_target())
    }

    /// Open a staged transaction over this proxy.
    ///
    /// It has the same API as a direct
    /// [`Database::transaction`](crate::Database::transaction): `stage`
    /// queues [`Plan`](crate::plan::Plan)s, and `commit` sends them as one
    /// signed `query-remote/v3` envelope with a fresh nonce and verifies the
    /// signed reply. A lost write reply is `commit_outcome_unknown` because the
    /// stack may have applied. A lost read reply reports a read failure.
    /// The staged advertisement is
    /// pinned on the policy, or fetched on first use and verified against
    /// the connection's executor and reply key, then reused; nothing else is
    /// sent until commit.
    ///
    /// # Errors
    ///
    /// Returns an error before [`ProxyDatabase::with_schema`], or when the
    /// staged advertisement cannot be fetched or decoded.
    #[doc(hidden)]
    pub async fn transaction(&self, mut options: TransactionOptions) -> Result<Transaction<S>> {
        let runtime = self.runtime.as_ref().ok_or_else(remote_not_bound)?;
        let cancellation = options.answer_limits.answer.cancellation.clone();
        if let Some(limits) = self.limits.as_deref() {
            // The connection tightens these again when it stages them.
            options.collect_phase_timestamps |= limits.collect_phase_timestamps;
            options.timeout = Some(
                options
                    .timeout
                    .unwrap_or(limits.timeout_milliseconds)
                    .constrained_by(limits.timeout_milliseconds),
            );
            // The derived limits bound the transaction's answers, and the
            // request policy built from them. ponytail: a field-by-field
            // conversion until 12.2d's one public conversion lands.
            options = options.with_answer_limits(type_bridge_orm::session::backend::AnswerLimits {
                answer: type_bridge_orm::session::backend::BoundedAnswerLimits {
                    max_items: limits.items,
                    max_bytes: limits.bytes,
                    deadline: None,
                    cancellation: cancellation.clone(),
                },
                max_graph_nodes: limits.graph_nodes,
                max_attribute_values: limits.attribute_values,
                max_collection_members: limits.collection_members,
                max_role_players: limits.role_players,
            });
        }
        runtime
            .connection
            .staged_transaction_on_target(options, &cancellation)
            .await
            .map(|inner| {
                Transaction::new(inner)
                    .with_query_schema(self.installed.clone(), self.registry.clone())
            })
            .map_err(target_error)
    }

    /// Start one owner-branded query session over this proxy connection.
    #[must_use]
    #[doc(hidden)]
    pub fn query(&self) -> QuerySession<'_, S> {
        self.query_with_resources(self.answer_limits(), AnswerCancellation::default())
    }

    /// Start a query under this connection's resource ceiling.
    #[must_use]
    #[doc(hidden)]
    pub fn query_with_resources(
        &self,
        resources: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> QuerySession<'_, S> {
        let authority = self
            .installed
            .as_ref()
            .zip(self.registry.as_ref())
            .zip(self.runtime.as_ref());
        let limits = if self.runtime.is_some() {
            resources.constrained_by(self.answer_limits())
        } else {
            resources
        };
        QuerySession::remote(
            authority.map(|((installed, registry), _)| (installed.clone(), registry.clone())),
            self,
            limits,
            cancellation,
        )
    }

    pub(crate) async fn execute_match(
        &self,
        registry: &DescriptorRegistry,
        validated: ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
        deadline: QueryExecutionDeadline,
    ) -> Result<(ValidatedMatchRequest, ValidatedMatchResult)> {
        let runtime = self.runtime.as_ref().ok_or_else(remote_not_bound)?;
        QueryTarget::Proxy(&runtime.connection)
            .execute(registry, validated, resources, &cancellation, deadline)
            .await
            .map_err(target_error)
    }
}

impl<S: Schema> ProxyDatabase<S> {
    /// Inspect the program [`Self::execute_match`] would send, from cached policy.
    pub(crate) fn explain_match(
        &self,
        registry: &DescriptorRegistry,
        validated: &ValidatedMatchRequest,
        resources: QueryExecutionResourceLimits,
    ) -> Result<crate::plan::ExecutionProgramExplanation> {
        let runtime = self.runtime.as_ref().ok_or_else(remote_not_bound)?;
        QueryTarget::Proxy(&runtime.connection)
            .explain_match(registry, validated, resources)
            .map_err(target_error)
    }
}

async fn await_proxy(
    exchange: impl Future<Output = Result<Vec<u8>>>,
    cancellation: &AnswerCancellation,
    deadline: QueryExecutionDeadline,
) -> Result<Vec<u8>> {
    check_remote_execution_budget(cancellation, deadline)?;
    tokio::pin!(exchange);
    let cancellation_wait = cancellation.cancelled();
    tokio::pin!(cancellation_wait);
    let timeout = deadline.elapsed();
    tokio::pin!(timeout);
    let result = tokio::select! {
        biased;
        result = &mut exchange => result,
        () = &mut cancellation_wait => Err(remote_cancelled()),
        () = &mut timeout => Err(remote_timeout()),
    };
    check_remote_execution_budget(cancellation, deadline)?;
    result
}

fn check_remote_execution_budget(
    cancellation: &AnswerCancellation,
    deadline: QueryExecutionDeadline,
) -> Result<()> {
    deadline.check(cancellation).map_err(Error::from_sdk)
}

fn remote_cancelled() -> Error {
    Error::coded(
        ErrorCode::PROVIDER_CANCELLED,
        Vec::new(),
        "query execution was cancelled",
        None,
    )
}

fn remote_timeout() -> Error {
    Error::coded(
        ErrorCode::TRANSACTION_DEADLINE_EXCEEDED,
        Vec::new(),
        "query execution exceeded its timeout",
        None,
    )
}

pub(crate) fn remote_not_bound() -> Error {
    Error::coded(
        ErrorCode::SCHEMA_NOT_BOUND,
        Vec::new(),
        "remote database is not schema-bound",
        None,
    )
}

/// Lower a read terminal's failure: a direct provider failure was a read.
pub(crate) fn read_target_error(error: QueryTargetError) -> Error {
    match error {
        QueryTargetError::Direct(error) => Error::from_orm_at(
            error,
            type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read,
        ),
        other => target_error(other),
    }
}

/// Lower a terminal failure, keeping the phase it happened in.
pub(crate) fn target_error(error: QueryTargetError) -> Error {
    match error {
        QueryTargetError::Direct(error) => Error::from_orm(error),
        QueryTargetError::Commit(error) => Error::from(*error),
        QueryTargetError::Prepare(error) => remote_model_input_error(error),
        QueryTargetError::Reply(error) => remote_model_hydration_error(error),
        QueryTargetError::Callback(error) => match error.downcast::<Error>() {
            Ok(error) => *error,
            Err(source) => Error::remote(
                "proxy_transport_failure",
                "Caller-owned proxy transport failed",
                Some(source),
            ),
        },
        QueryTargetError::Interrupted(error) => Error::from_sdk(error),
    }
}

fn connect_error(error: type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic) -> Error {
    Error::from_sdk(error)
}

fn remote_diagnostic(error: type_bridge_contract::diagnostic::Diagnostic) -> Error {
    Error::from_sdk(lower_remote_query_diagnostic(error))
}

fn remote_model_input_error(error: RemoteModelQueryError) -> Error {
    match error {
        RemoteModelQueryError::Execution(error) => Error::from_sdk(error),
        RemoteModelQueryError::Diagnostic(error) => {
            Error::from_sdk(lower_remote_query_diagnostic(error))
        }
        RemoteModelQueryError::Match(error) => Error::from_match(error),
    }
}

fn remote_model_hydration_error(error: RemoteModelQueryError) -> Error {
    match error {
        RemoteModelQueryError::Execution(error) => Error::from_sdk(error),
        RemoteModelQueryError::Diagnostic(error) => {
            Error::from_sdk(lower_remote_query_diagnostic(error))
        }
        RemoteModelQueryError::Match(error) => Error::from_match(error),
    }
}

#[cfg(test)]
mod tests {

    fn typed_iids(iids: &[String]) -> Vec<crate::Iid> {
        iids.iter()
            .map(|iid| crate::Iid::new(iid.as_str()).unwrap())
            .collect()
    }

    fn typed_update_inputs<T>(inputs: Vec<(String, T)>) -> Vec<(crate::Iid, T)> {
        inputs
            .into_iter()
            .map(|(iid, input)| (crate::Iid::new(iid).unwrap(), input))
            .collect()
    }
    #[test]
    fn admission_window_defaults_and_round_trips() {
        let policy = super::ProxyConnectionPolicy::new(type_bridge_orm::ProxyEndpoint::new(
            "http://localhost:41650",
        ));
        assert_eq!(policy.admission_window_milliseconds.get(), 60_000);
        let policy = policy.admission_window_milliseconds(std::num::NonZeroU64::new(1234).unwrap());
        assert_eq!(policy.admission_window_milliseconds.get(), 1234);
    }

    #[test]
    fn a_default_proxy_policy_carries_the_proxy_defaults() {
        use super::{
            AnswerTransport, ProxyConnectionPolicy, ProxyEndpoint, QueryExecutionResourceLimits,
        };

        let policy = ProxyConnectionPolicy::new(ProxyEndpoint::new("http://127.0.0.1:1"));
        let proxy = QueryExecutionResourceLimits::default_for(AnswerTransport::Proxy);
        assert_eq!(policy.answer_limits, proxy);
        assert_eq!(policy.caller_item_limit, None);
        let explicit = ProxyConnectionPolicy::new(ProxyEndpoint::new("http://127.0.0.1:1"))
            .answer_limits(proxy);
        assert_eq!(explicit.caller_item_limit, Some(proxy.items));
        assert_eq!(policy.connection_limits, proxy);
        assert_ne!(
            proxy,
            QueryExecutionResourceLimits::default(),
            "a proxy connection does not inherit the looser direct defaults"
        );
    }

    #[test]
    fn proxy_connection_policy_admits_independent_query_limits_before_connecting() {
        let policy = ProxyConnectionPolicy::new(ProxyEndpoint::new("http://127.0.0.1:1"));
        assert!(policy.query_limits.is_none());
        let mut limits = crate::QueryLimits::PLAN;
        limits.structural.bindings = 1024;
        limits.structural.boolean_terms = 512;
        let policy = policy.query_limits(limits).unwrap();
        assert_eq!(policy.query_limits.as_deref(), Some(&limits));
        let policy = policy.query_limits(crate::QueryLimits::PLAN).unwrap();
        assert!(policy.query_limits.is_none());
        limits.structural.bindings = 0;
        assert_eq!(
            policy.query_limits(limits).unwrap_err().code(),
            "query_limits_invalid"
        );
    }

    use std::env;
    use std::fs::{self, OpenOptions};
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};

    use sha2::{Digest as _, Sha256};
    use tokio::sync::Notify;
    use type_bridge_contract::capability::{CapabilityId, CapabilitySet};
    use type_bridge_contract::codec::to_canonical_json;
    use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticPath, DiagnosticPathSegment};
    use type_bridge_contract::error_code::ErrorCode;

    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::managed_scope::ManagedScopeId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig};
    use type_bridge_contract::query_plan::{Operation, Stage, query_plan_capability_vocabulary};
    use type_bridge_contract::query_remote::RemoteExecutorBinding;

    use type_bridge_contract::query_remote::{
        CAP_QUERY_REMOTE_ANSWER_DIMENSIONS, CAP_QUERY_REMOTE_STAGED, StagedAnswer, StagedOutcome,
        StagedReply, StagedRequest,
    };
    use type_bridge_contract::schema::{DocumentId, encode_declared_schema};
    use type_bridge_orm::OrmError;
    use type_bridge_orm::match_request::CapabilitySet as MatchCapabilitySet;
    use type_bridge_orm::match_request::SessionHandle;
    use type_bridge_orm::remote_signing::RemoteReplySigningKey;
    use type_bridge_orm::session::backend::{
        AnswerLimits, BoundedAnswerReader, BoxFuture, DriverBackend, GivenRowsSpec, QueryResult,
        TransactionOps, TxType,
    };
    use type_bridge_schema::{
        ManagedDeltaContext, SchemaDocumentSet, build_schema_authority, encode_schema_authority,
        normalize_documents, project, resolve,
    };
    use type_bridge_schema_codegen::RustEmitter;

    use super::*;
    use crate::__codegen::{
        self, CompleteModel, EncodedCreate, EntityModel, HydratedRow, HydrationCapability,
        IntoEncodedCreate, MaterializeModel, Model, ThingModel, ValidationError,
    };
    use crate::schema::sealed;

    struct TestSchema;
    impl sealed::Sealed for TestSchema {}
    impl Schema for TestSchema {}
    impl crate::plan::StageSchema<TestSchema> for TestSchema {}

    #[derive(Debug)]
    struct Person {
        iid: String,
        origin: __codegen::ReferenceOrigin,
    }
    impl sealed::Sealed for Person {}
    impl Model for Person {
        type Schema = TestSchema;
        const TYPE_ID_JSON: &'static str = r#"{"kind":"entity","label":"person"}"#;
    }
    impl ThingModel for Person {
        fn thing_kind() -> __codegen::ThingKind {
            __codegen::ThingKind::Entity
        }
    }
    impl EntityModel for Person {}
    impl CompleteModel for Person {
        type Create = PersonCreate;

        fn iid(&self) -> &str {
            &self.iid
        }
    }
    impl MaterializeModel for Person {
        fn materialize(
            row: &HydratedRow,
            _: &HydrationCapability,
        ) -> std::result::Result<Self, ValidationError> {
            Ok(Self {
                iid: row.iid().to_owned(),
                origin: row.origin().clone(),
            })
        }
    }

    #[derive(Clone)]
    struct PersonCreate;
    impl sealed::Sealed for PersonCreate {}
    impl IntoEncodedCreate for PersonCreate {
        fn into_encoded_create(self) -> std::result::Result<EncodedCreate, ValidationError> {
            Ok(EncodedCreate::new(
                Person::TYPE_ID_JSON,
                vec![(
                    r#"{"attribute":"name","owner":{"kind":"entity","label":"person"}}"#,
                    vec![__codegen::EncodedScalar::String("alice".into())],
                )],
                vec![],
            ))
        }
    }

    #[derive(Default)]
    struct DirectCancellationState {
        entered: Notify,
        opens: AtomicUsize,
        statements: AtomicUsize,
        closes: AtomicUsize,
    }

    struct DirectCancellationBackend {
        state: Arc<DirectCancellationState>,
    }

    impl DriverBackend for DirectCancellationBackend {
        fn match_capabilities(&self) -> MatchCapabilitySet {
            MatchCapabilitySet::all()
        }

        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, std::result::Result<Box<dyn TransactionOps>, OrmError>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move {
                state.opens.fetch_add(1, AtomicOrdering::SeqCst);
                Ok(Box::new(DirectCancellationTransaction { state }) as Box<dyn TransactionOps>)
            })
        }

        fn is_open(&self) -> bool {
            true
        }
    }

    struct DirectCancellationTransaction {
        state: Arc<DirectCancellationState>,
    }

    impl TransactionOps for DirectCancellationTransaction {
        fn query(
            &mut self,
            _typeql: &str,
        ) -> BoxFuture<'_, std::result::Result<QueryResult, OrmError>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move {
                state.statements.fetch_add(1, AtomicOrdering::SeqCst);
                state.entered.notify_one();
                std::future::pending().await
            })
        }

        // As a real provider does, wake on the call's cancellation while
        // the answer is pending.
        fn query_materialized_bounded<'a>(
            &'a mut self,
            typeql: &'a str,
            _rows: Option<GivenRowsSpec>,
            limits: AnswerLimits,
            _canonical: bool,
            _statement_display: Option<&'a str>,
        ) -> BoxFuture<'a, std::result::Result<QueryResult, OrmError>> {
            Box::pin(async move {
                let reader = BoundedAnswerReader::new(limits.answer.clone());
                reader.check_before_read()?;
                tokio::select! {
                    result = self.query(typeql) => result,
                    () = limits.answer.cancellation.cancelled() => reader
                        .check_before_read()
                        .map(|()| unreachable!("the call was cancelled")),
                }
            })
        }

        fn commit(&mut self) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn rollback(&mut self) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn close(&mut self) -> BoxFuture<'_, std::result::Result<(), OrmError>> {
            self.state.closes.fetch_add(1, AtomicOrdering::SeqCst);
            Box::pin(async { Ok(()) })
        }
    }

    fn direct_cancellation_database(
        state: Arc<DirectCancellationState>,
    ) -> crate::session::Database<TestSchema> {
        let generated = package();
        let installed = generated
            .verify_and_install()
            .expect("Rust cancellation proof installs the generated package");
        crate::session::Database::from_test_install(
            type_bridge_orm::Database::with_backend(
                Box::new(DirectCancellationBackend { state }),
                "rust-queries-proof",
            ),
            installed,
        )
    }

    /// The proofs' step read: how many people there are.
    fn people() -> crate::step::Plan<u64, crate::step::Read, TestSchema> {
        use crate::step::RowStage;
        crate::step::Binding::<Person>::__all().count()
    }

    async fn observe_sdk_queries_direct_cancellation() -> serde_json::Value {
        let pre_state = Arc::new(DirectCancellationState::default());
        let pre_database = direct_cancellation_database(Arc::clone(&pre_state));
        let pre_signal = AnswerCancellation::default();
        pre_signal.cancel();
        let pre_result = pre_database
            .with_cancellation(pre_signal)
            .read(people())
            .await;
        let pre_partial_result = pre_result.is_ok();
        let pre_error = pre_result.expect_err("pre-cancellation rejects the step read");
        let pre_provider_calls = pre_state.opens.load(AtomicOrdering::SeqCst)
            + pre_state.statements.load(AtomicOrdering::SeqCst);
        assert_eq!(pre_error.category(), crate::ErrorCategory::Cancelled);
        assert_eq!(pre_error.code(), "provider_cancelled");
        assert!(!pre_partial_result);
        assert_eq!(pre_provider_calls, 0);

        let in_flight_state = Arc::new(DirectCancellationState::default());
        let in_flight_database = direct_cancellation_database(Arc::clone(&in_flight_state));
        let in_flight_signal = AnswerCancellation::default();
        let requester_state = Arc::clone(&in_flight_state);
        let requester_signal = in_flight_signal.clone();
        let requester = tokio::spawn(async move {
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                requester_state.entered.notified(),
            )
            .await
            .expect("direct provider await is reached before cancellation");
            requester_signal.cancel();
            true
        });
        let in_flight_result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            in_flight_database
                .with_cancellation(in_flight_signal)
                .read(people()),
        )
        .await
        .expect("cancellation wakes the pending provider await");
        let in_flight_partial_result = in_flight_result.is_ok();
        let in_flight_error =
            in_flight_result.expect_err("in-flight cancellation rejects the step read");
        let provider_await_woken = requester
            .await
            .expect("direct cancellation requester completes")
            && in_flight_state.statements.load(AtomicOrdering::SeqCst) == 1;
        assert_eq!(in_flight_error.category(), crate::ErrorCategory::Cancelled);
        assert_eq!(in_flight_error.code(), "provider_cancelled");
        assert!(!in_flight_partial_result);
        assert!(provider_await_woken);
        assert_eq!(in_flight_state.opens.load(AtomicOrdering::SeqCst), 1);
        assert_eq!(in_flight_state.closes.load(AtomicOrdering::SeqCst), 1);

        serde_json::json!({
            "in_flight": {
                "category": in_flight_error.category().as_str(),
                "code": in_flight_error.code().as_str(),
                "partial_result": in_flight_partial_result,
                "provider_await_woken": provider_await_woken,
            },
            "pre_dispatch": {
                "category": pre_error.category().as_str(),
                "code": pre_error.code().as_str(),
                "partial_result": pre_partial_result,
                "provider_calls": pre_provider_calls,
            },
        })
    }

    #[test]
    fn local_and_remote_failures_preserve_classification_codes_and_paths() {
        let session = SessionHandle::new(Arc::new(DescriptorRegistry::new()));
        let match_error = match session.exact("missing") {
            Err(OrmError::Match(error)) => error,
            Err(other) => panic!("unexpected ORM error: {other:?}"),
            Ok(_) => panic!("missing descriptor unexpectedly resolved"),
        };
        let local = Error::from_orm(OrmError::Match(match_error.clone()));
        let remote = remote_model_input_error(RemoteModelQueryError::Match(match_error));

        assert_eq!(local.category(), crate::ErrorCategory::InvalidPlan);
        assert_eq!(remote.category(), local.category());
        assert_eq!(remote.code(), "unknown_descriptor");
        assert_eq!(remote.code(), local.code());
        assert_eq!(remote.path(), local.path());

        let diagnostic = Diagnostic::new(
            ErrorCode::MISSING_REMOTE_CAPABILITY,
            "the remote executor does not advertise one required capability",
        )
        .at(DiagnosticPathSegment::Field("capabilities".into()))
        .at(DiagnosticPathSegment::Index(2));
        let classified = remote_diagnostic(diagnostic);

        assert_eq!(
            classified.category(),
            crate::ErrorCategory::UnsupportedCapability
        );
        assert_eq!(classified.code(), "missing_remote_capability");
        assert_eq!(
            classified.path(),
            &[
                crate::ErrorPathSegment::ContractField("capabilities".to_owned()),
                crate::ErrorPathSegment::Index(2)
            ][..]
        );
    }

    #[test]
    fn remote_model_resource_limits_use_released_generated_error_codes() {
        let internal = Diagnostic::new(
            ErrorCode::QUERY_MODEL_ROLE_PLAYER_LIMIT,
            "internal model execution detail",
        );
        let error = remote_model_hydration_error(RemoteModelQueryError::Diagnostic(internal));

        assert_eq!(error.category(), crate::ErrorCategory::ResourceLimit);
        assert_eq!(error.code(), "hydrated_role_player_limit");
        assert_eq!(
            error.path(),
            &[crate::ErrorPathSegment::Query(
                crate::QueryDiagnosticPathKind::ProviderEvidence,
            )][..]
        );
    }

    fn package() -> SchemaPackage<TestSchema> {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("remote.yaml").unwrap(),
            "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\nentities:\n  person:\n    owns: { name: { key: true } }\nrelations:\n  peer:\n    owns: { name: { key: true } }\n    relates: { member: { card: 1 } }\nplays:\n  person:\n    peer: [member]\n",
        )])
        .unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        let authority = build_schema_authority(
            &declared,
            declared.required_capabilities(),
            &ManagedDeltaContext::new(
                ManagedScopeId::new("rust-client-test").unwrap(),
                profile,
                CapabilitySet::new(),
            ),
        )
        .unwrap();
        let emitter = RustEmitter::new();
        let projection = project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &emitter.generator_handlers(),
            &emitter.code_resources().unwrap(),
        )
        .unwrap();
        let leak = |bytes: Vec<u8>| {
            Box::leak(String::from_utf8(bytes).unwrap().into_boxed_str()) as &'static str
        };
        SchemaPackage::new_with_authority(
            leak(to_canonical_json(projection.semantic_fingerprint()).unwrap()),
            leak(to_canonical_json(projection.projection_fingerprint()).unwrap()),
            leak(to_canonical_json(&projection).unwrap()),
            leak(encode_schema_authority(&authority)),
            leak(encode_declared_schema(&declared).unwrap()),
            "rust-client-test",
            "typedb-3.13.6/v1",
        )
    }

    fn released_declared_package() -> SchemaPackage<TestSchema> {
        let generated = package();
        SchemaPackage::new_with_declared(
            generated.semantic_fingerprint_json(),
            generated.projection_fingerprint_json(),
            generated.runtime_projection_json(),
            generated
                .declared_schema_json()
                .expect("test package carries a declaration"),
        )
    }

    struct UnusedTransport;

    impl ProxyExchange for UnusedTransport {
        fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            Box::pin(async { panic!("compatibility test performs no transport I/O") })
        }

        fn exchange<'a>(
            &'a self,
            _request: &'a [u8],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
            Box::pin(async { panic!("compatibility test performs no transport I/O") })
        }
    }

    /// An exchange that answers only the on-demand authority routes and
    /// counts how often they are called.
    struct AuthorityTransport {
        body: Vec<u8>,
        bytes: Vec<u8>,
        calls: Arc<Mutex<Vec<&'static str>>>,
    }

    impl ProxyExchange for AuthorityTransport {
        fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            Box::pin(async { panic!("the authority test performs no capability I/O") })
        }

        fn exchange<'a>(
            &'a self,
            _request: &'a [u8],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
            Box::pin(async { panic!("the authority test performs no staged I/O") })
        }

        fn authority_fingerprint(
            &self,
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            self.calls.lock().unwrap().push("fingerprint");
            Box::pin(async { Ok(self.body.clone()) })
        }

        fn schema_authority(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            self.calls.lock().unwrap().push("authority");
            Box::pin(async { Ok(self.bytes.clone()) })
        }
    }

    #[tokio::test]
    async fn authority_accessors_fetch_on_demand_bound_or_not() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/plan_builder/purchase_authority.json"
        )))
        .unwrap();
        let fingerprint = fixture["fingerprint"].as_str().unwrap();
        let hex = fixture["authority_hex"].as_str().unwrap();
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let transport = |body: String| AuthorityTransport {
            body: body.into_bytes(),
            bytes: bytes.clone(),
            calls: Arc::clone(&calls),
        };
        let unbound = unconnected_remote(
            ProxyConnectionPolicy::with_exchange(transport(format!(
                "{{\"fingerprint\":\"{fingerprint}\"}}"
            )))
            .authority("rust-client-test", "typedb-3.13.6/v1"),
        );
        assert_eq!(unbound.authority_fingerprint().await.unwrap(), fingerprint);
        let downloaded = unbound.schema_authority().await.unwrap();
        let verified = crate::SchemaAuthority::from_bytes(&downloaded, fingerprint).unwrap();
        assert_eq!(verified.fingerprint(), fingerprint);
        // Binding a package fetches nothing; the bound proxy still answers.
        let bound = unbound.with_schema(package()).unwrap();
        assert_eq!(calls.lock().unwrap().len(), 2);
        assert_eq!(bound.authority_fingerprint().await.unwrap(), fingerprint);
        assert_eq!(bound.schema_authority().await.unwrap(), bytes);
        assert_eq!(
            *calls.lock().unwrap(),
            ["fingerprint", "authority", "fingerprint", "authority"]
        );

        for body in [
            "{}".to_owned(),
            format!("{{\"fingerprint\":\"{}\"}}", fingerprint.to_uppercase()),
            format!("{{\"fingerprint\":\"{fingerprint}\",\"extra\":1}}"),
            format!("{{\"fingerprint\":\"{fingerprint}\",\"fingerprint\":\"{fingerprint}\"}}"),
        ] {
            let proxy = unconnected_remote(ProxyConnectionPolicy::with_exchange(transport(body)));
            assert_eq!(
                proxy.authority_fingerprint().await.unwrap_err().code(),
                "proxy_authority_response_invalid"
            );
        }
        // An executor that publishes nothing answers a signed refusal; both
        // accessors surface its code instead of treating it as a body.
        let advertisement =
            RemoteCapabilities::decode(&sdk_queries_transport(0x70).0.advertisement).unwrap();
        let refusal = type_bridge_orm::remote_signing::encode_unbound_staged_failure(
            None,
            &type_bridge_contract::diagnostic::Diagnostic::new(
                ErrorCode::QUERY_REMOTE_AUTHORITY_UNPUBLISHED,
                "the executor does not publish its schema authority",
            ),
            &advertisement.fingerprint().unwrap(),
            &type_bridge_orm::remote_signing::RemoteReplySigningKey::from_secret_bytes([0x70; 32]),
        );
        let unpublished =
            unconnected_remote(ProxyConnectionPolicy::with_exchange(AuthorityTransport {
                body: refusal.clone(),
                bytes: refusal,
                calls: Arc::clone(&calls),
            }));
        for error in [
            unpublished.authority_fingerprint().await.unwrap_err(),
            unpublished.schema_authority().await.unwrap_err(),
        ] {
            assert_eq!(error.code(), "query_remote_authority_unpublished");
        }
        let unsupported = unconnected_remote(ProxyConnectionPolicy::with_exchange(UnusedTransport));
        for error in [
            unsupported.authority_fingerprint().await.unwrap_err(),
            unsupported.schema_authority().await.unwrap_err(),
        ] {
            assert_eq!(error.code(), "proxy_authority_route_unsupported");
        }
    }

    /// The answer-limit ceiling these tests connect with.
    fn small_limits() -> QueryExecutionResourceLimits {
        QueryExecutionResourceLimits {
            items: 10,
            bytes: 1 << 20,
            collection_members: 10,
            graph_nodes: 100,
            attribute_values: 100,
            role_players: 100,
            ..QueryExecutionResourceLimits::default()
        }
    }

    fn unconnected_remote(mut options: ProxyConnectionPolicy) -> ProxyDatabase<Unbound> {
        options.advertisement = Some(sdk_queries_transport(0x70).0.advertisement);
        ProxyDatabase {
            options: Some(options),
            runtime: None,
            installed: None,
            registry: None,
            limits: None,
            cancellation: None,
            marker: PhantomData,
        }
    }

    impl crate::schema::PlanSchema for TestSchema {
        fn package() -> SchemaPackage<Self> {
            package()
        }
    }

    #[test]
    fn derived_handles_only_tighten_the_connection_limits() {
        let remote = unconnected_remote(
            ProxyConnectionPolicy::with_exchange(UnusedTransport)
                .authority("rust-client-test", "typedb-3.13.6/v1")
                .answer_limits(small_limits()),
        )
        .with_schema(package())
        .unwrap();
        let connection = remote.answer_limits();
        assert_eq!(connection.items, 10);

        // A looser value is clamped to the connection's, never refused.
        let looser = QueryExecutionResourceLimits::default_for(AnswerTransport::Proxy);
        assert_eq!(remote.with_limits(looser).answer_limits(), connection);

        // Mixed: each dimension keeps the tighter of the two.
        let mixed = QueryExecutionResourceLimits {
            items: 1_000,
            bytes: 1 << 10,
            ..looser
        };
        let derived = remote.with_limits(mixed);
        assert_eq!(derived.answer_limits(), mixed.constrained_by(connection));
        assert_eq!(
            (derived.answer_limits().items, derived.answer_limits().bytes),
            (10, 1 << 10)
        );
        // A derived handle bounds its own derivations in turn.
        assert_eq!(
            derived.with_limits(looser).answer_limits(),
            derived.answer_limits()
        );
        // The parent keeps its own limits.
        assert_eq!(remote.answer_limits(), connection);
    }

    #[test]
    fn generated_authority_accepts_matching_legacy_options_and_rejects_overrides() {
        let limits = small_limits;
        let matching = ProxyConnectionPolicy::with_exchange(UnusedTransport)
            .authority("rust-client-test", "typedb-3.13.6/v1")
            .answer_limits(limits());
        unconnected_remote(matching)
            .with_schema(package())
            .expect("matching 2.0.1-style options remain compatible");

        for mismatched in [
            ProxyConnectionPolicy::with_exchange(UnusedTransport)
                .authority("other-scope", "typedb-3.13.6/v1")
                .answer_limits(limits()),
            ProxyConnectionPolicy::with_exchange(UnusedTransport)
                .authority("rust-client-test", "typedb-9.9.9/v1")
                .answer_limits(limits()),
        ] {
            let error = unconnected_remote(mismatched)
                .with_schema(package())
                .expect_err("caller strings cannot override generated authority");
            assert!(
                error
                    .to_string()
                    .contains("disagrees with the generated schema authority"),
                "{error}"
            );
        }
    }

    #[test]
    fn released_declared_package_retains_explicit_remote_options_compatibility() {
        let limits = small_limits;
        let options = ProxyConnectionPolicy::with_exchange(UnusedTransport)
            .authority("rust-client-test", "typedb-3.13.6/v1")
            .answer_limits(limits());
        unconnected_remote(options)
            .with_schema(released_declared_package())
            .expect("2.0.1 generated package and explicit options remain compatible");

        let generated_options =
            ProxyConnectionPolicy::with_exchange(UnusedTransport).answer_limits(limits());
        let error = unconnected_remote(generated_options)
            .with_schema(released_declared_package())
            .expect_err("detached 2.0.1 package cannot invent embedded deployment authority");
        assert!(error.to_string().contains("no embedded managed scope"));
    }

    fn remote_fixture_authority() -> QueryAuthority {
        QueryAuthority::from_declared_bytes(
            package().declared_schema_json().unwrap().as_bytes(),
            "rust-client-test",
            "typedb-3.13.6/v1",
        )
        .unwrap()
    }

    struct Transport {
        advertisement_contract: RemoteCapabilities,
        advertisement: Vec<u8>,
        capabilities: Arc<Mutex<usize>>,
        exchanges: Arc<Mutex<Vec<Vec<u8>>>>,
        failure: Option<Diagnostic>,
        signer: RemoteReplySigningKey,
    }

    impl ProxyExchange for Transport {
        fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            *self.capabilities.lock().unwrap() += 1;
            let bytes = self.advertisement.clone();
            Box::pin(async move { Ok(bytes) })
        }

        fn exchange<'a>(
            &'a self,
            request: &'a [u8],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
            self.exchanges.lock().unwrap().push(request.to_vec());
            let response = (|| {
                let authority = remote_fixture_authority();
                let request = StagedRequest::decode(
                    request,
                    authority.declared(),
                    &self.advertisement_contract,
                )
                .map_err(remote_diagnostic)?;
                let (outcome, answers) = if let Some(diagnostic) = &self.failure {
                    (
                        StagedOutcome::Failed {
                            diagnostic: type_bridge_orm::lower_remote_query_diagnostic(
                                diagnostic.clone(),
                            ),
                        },
                        vec![],
                    )
                } else {
                    let has_fetch = request
                        .plans()
                        .iter()
                        .any(|entry| entry.plan().fetch_document_shape().is_some());
                    let answers = (|| -> std::result::Result<Vec<StagedAnswer>, Diagnostic> {
                        let mut answers = Vec::new();
                        for entry in request.plans() {
                            let plan = entry.bind_results(&answers, authority.declared())?;
                            let answer = (|| {
                                if plan
                                    .bindings()
                                    .iter()
                                    .any(|binding| binding.variable().as_str() == "actual1")
                                    && plan
                                        .bindings()
                                        .iter()
                                        .any(|binding| binding.variable().as_str() == "matched2")
                                {
                                    use type_bridge_contract::query_remote::RemoteValue;
                                    return StagedAnswer::Rows {
                                        rows: plan
                                            .given_rows()
                                            .unwrap()
                                            .iter()
                                            .map(|row| {
                                                vec![
                                                    RemoteValue::Value {
                                                        value: row.values()[0].clone().unwrap(),
                                                    },
                                                    RemoteValue::Absent,
                                                    RemoteValue::Absent,
                                                ]
                                            })
                                            .collect(),
                                    };
                                }
                                if plan.operation() == Operation::Count {
                                    // A page's total is staged with its (empty) fetch.
                                    return StagedAnswer::Count {
                                        value: if has_fetch { 0 } else { 7 },
                                    };
                                }
                                if plan.operation() == Operation::Exists {
                                    return StagedAnswer::Exists {
                                        // A key-only replacement may contain no mutation stages.
                                        value: request.plans().len() == 1,
                                    };
                                }
                                if let Some(rows) = plan.standalone_entity_rows() {
                                    use type_bridge_contract::query_remote::RemoteFieldValue;
                                    use type_bridge_contract::value::{
                                        CanonicalString, CanonicalValue,
                                    };
                                    let string = |value: &str| RemoteFieldValue::Scalar {
                                        value: CanonicalValue::String(
                                            CanonicalString::new(value).unwrap(),
                                        ),
                                    };
                                    let documents = rows
                                        .values
                                        .iter()
                                        .enumerate()
                                        .map(|(index, values)| {
                                            let fields = rows
                                                .fields
                                                .iter()
                                                .zip(values)
                                                .map(|(field, value)| {
                                                    (
                                                        field
                                                            .attribute()
                                                            .label()
                                                            .as_str()
                                                            .to_owned(),
                                                        RemoteFieldValue::Scalar {
                                                            value: value.clone(),
                                                        },
                                                    )
                                                })
                                                .collect();
                                            let mut document = std::collections::BTreeMap::from([
                                                (
                                                    "_iid".into(),
                                                    string(&format!("0x{:x}", 32 + index)),
                                                ),
                                                (
                                                    "_type".into(),
                                                    string(rows.fields[0].owner().label().as_str()),
                                                ),
                                                (
                                                    "attributes".into(),
                                                    RemoteFieldValue::Document { fields },
                                                ),
                                            ]);
                                            if let Some(fetch) =
                                                plan.pipeline().iter().find_map(|stage| match stage
                                                {
                                                    Stage::Fetch(fetch) => Some(fetch),
                                                    _ => None,
                                                })
                                            {
                                                for scalar in &fetch.scalars {
                                                    document.insert(
                                                        scalar.key.as_str().to_owned(),
                                                        RemoteFieldValue::Scalar {
                                                            value: CanonicalValue::Long(
                                                                index as i64,
                                                            ),
                                                        },
                                                    );
                                                }
                                            }
                                            document
                                        })
                                        .collect();
                                    return StagedAnswer::Documents { documents };
                                }
                                if plan.fetch_document_shape().is_some() {
                                    return StagedAnswer::Documents { documents: vec![] };
                                }
                                let rows = if plan
                                    .pipeline()
                                    .iter()
                                    .any(|stage| matches!(stage, Stage::Reduce { .. }))
                                {
                                    let type_bridge_contract::query_plan::QueryOutput::Rows {
                                        columns,
                                    } = plan.output()
                                    else {
                                        panic!("scalar output");
                                    };
                                    vec![columns.iter().map(|_| type_bridge_contract::query_remote::RemoteValue::Value {value:type_bridge_contract::value::CanonicalValue::Long(if has_fetch {0} else {7})}).collect()]
                                } else {
                                    vec![]
                                };
                                StagedAnswer::Rows { rows }
                            })();
                            answers.push(answer);
                        }
                        Ok(answers)
                    })();
                    match answers {
                        Ok(answers) => (StagedOutcome::Committed, answers),
                        Err(diagnostic) => (
                            StagedOutcome::Failed {
                                diagnostic: type_bridge_orm::lower_remote_query_diagnostic(
                                    diagnostic,
                                ),
                            },
                            vec![],
                        ),
                    }
                };
                StagedReply::new(&request, outcome, answers)
                    .and_then(|reply| {
                        reply.encode_signed(&request, &self.advertisement_contract, &self.signer)
                    })
                    .map_err(remote_diagnostic)
            })();
            Box::pin(async move { response })
        }
    }

    struct CancelBeforeDecodeTransport {
        inner: Transport,
        cancellation: AnswerCancellation,
        response_completed: Arc<AtomicBool>,
    }

    impl ProxyExchange for CancelBeforeDecodeTransport {
        fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            self.inner.capabilities()
        }

        fn exchange<'a>(
            &'a self,
            request: &'a [u8],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
            Box::pin(async move {
                let response = self.inner.exchange(request).await?;
                self.response_completed.store(true, AtomicOrdering::SeqCst);
                self.cancellation.cancel();
                Ok(response)
            })
        }
    }

    struct ExchangeDropProbe(Arc<AtomicBool>);

    impl Drop for ExchangeDropProbe {
        fn drop(&mut self) {
            self.0.store(true, AtomicOrdering::SeqCst);
        }
    }

    struct CallerAbortTransport {
        advertisement: Vec<u8>,
        exchanges: Arc<AtomicUsize>,
        entered: Arc<Notify>,
        exchange_dropped: Arc<AtomicBool>,
    }

    impl ProxyExchange for CallerAbortTransport {
        fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            let advertisement = self.advertisement.clone();
            Box::pin(async move { Ok(advertisement) })
        }

        fn exchange<'a>(
            &'a self,
            _request: &'a [u8],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
            self.exchanges.fetch_add(1, AtomicOrdering::SeqCst);
            self.entered.notify_one();
            let probe = ExchangeDropProbe(Arc::clone(&self.exchange_dropped));
            Box::pin(async move {
                let _probe = probe;
                std::future::pending().await
            })
        }
    }

    #[derive(Debug)]
    struct Peer {
        iid: String,
        origin: __codegen::ReferenceOrigin,
    }
    impl sealed::Sealed for Peer {}
    impl Model for Peer {
        type Schema = TestSchema;
        const TYPE_ID_JSON: &'static str = r#"{"kind":"relation","label":"peer"}"#;
    }
    impl ThingModel for Peer {
        fn thing_kind() -> __codegen::ThingKind {
            __codegen::ThingKind::Relation
        }
    }
    impl __codegen::RelationModel for Peer {}
    impl CompleteModel for Peer {
        type Create = PeerCreate;
        fn iid(&self) -> &str {
            &self.iid
        }
    }
    impl MaterializeModel for Peer {
        fn materialize(
            row: &HydratedRow,
            _: &HydrationCapability,
        ) -> std::result::Result<Self, ValidationError> {
            Ok(Self {
                iid: row.iid().to_owned(),
                origin: row.origin().clone(),
            })
        }
    }
    impl __codegen::SubtypeRootModel for Peer {
        type Subtypes = Self;
        fn __tb_dispatch_subtype(
            row: &HydratedRow,
            capability: &HydrationCapability,
        ) -> std::result::Result<Self, ValidationError> {
            Self::materialize(row, capability)
        }
    }
    #[derive(Clone)]
    struct PeerCreate;
    impl sealed::Sealed for PeerCreate {}
    impl IntoEncodedCreate for PeerCreate {
        fn into_encoded_create(self) -> std::result::Result<EncodedCreate, ValidationError> {
            Ok(EncodedCreate::new(
                Peer::TYPE_ID_JSON,
                vec![(
                    r#"{"attribute":"name","owner":{"kind":"relation","label":"peer"}}"#,
                    vec![__codegen::EncodedScalar::String("peers".into())],
                )],
                vec![(
                    Box::leak(
                        String::from_utf8(
                            to_canonical_json(
                                &type_bridge_contract::id::RoleId::new("peer", "member").unwrap(),
                            )
                            .unwrap(),
                        )
                        .unwrap()
                        .into_boxed_str(),
                    ),
                    vec![__codegen::EncodedReference::try_new(
                        Person::TYPE_ID_JSON,
                        Some("0x10".into()),
                        vec![],
                        &__codegen::ValidationPath::root(),
                    )?],
                )],
            ))
        }
    }

    struct Name(String);
    impl sealed::Sealed for Name {}
    impl Model for Name {
        type Schema = TestSchema;
        const TYPE_ID_JSON: &'static str = r#"{"kind":"attribute","label":"name"}"#;
    }
    impl __codegen::IntoEncodedScalar for Name {
        fn into_encoded_scalar(&self) -> __codegen::EncodedScalar {
            __codegen::EncodedScalar::String(self.0.clone())
        }
    }
    impl __codegen::QueryValued for Name {
        type Domain = String;
    }

    impl __codegen::SubtypeRootModel for Person {
        type Subtypes = Person;
        fn __tb_dispatch_subtype(
            row: &HydratedRow,
            capability: &HydrationCapability,
        ) -> std::result::Result<Self, ValidationError> {
            Self::materialize(row, capability)
        }
    }

    #[tokio::test]
    async fn connection_managers_use_one_staged_exchange_per_terminal() {
        let (transport, exchanges) = sdk_queries_transport(0x7b);
        let capabilities = Arc::clone(&transport.capabilities);
        let remote = ProxyDatabase::connect(ProxyConnectionPolicy::with_exchange(transport))
            .await
            .unwrap()
            .with_schema(package())
            .unwrap();
        let connection = crate::Connection::Proxy(remote);
        macro_rules! exercise_manager {
            ($manager:expr, $create:expr, $model:ty, $insert_count:expr) => {{
                let manager = $manager;
                let base = exchanges.lock().unwrap().len();
                let mut expected = base;
                macro_rules! one_exchange {
                    ($call:expr) => {{
                        let value = $call
                            .await
                            .unwrap_or_else(|error| panic!("{}: {error:?}", stringify!($call)));
                        expected += 1;
                        assert_eq!(exchanges.lock().unwrap().len(), expected);
                        value
                    }};
                }
                assert!(
                    manager
                        .insert_many(Vec::<<$model as crate::__codegen::CompleteModel>::Create>::new())
                        .await
                        .unwrap()
                        .items()
                        .is_empty()
                );
                assert!(manager.put_many(Vec::<<$model as crate::__codegen::CompleteModel>::Create>::new()).await.unwrap().items().is_empty());
                assert!(
                    manager
                        .update_many(vec![])
                        .await
                        .unwrap()
                        .items()
                        .is_empty()
                );
                manager.delete_many(&[]).await.unwrap();
                assert!(
                    manager
                        .delete_many_returning(&[])
                        .await
                        .unwrap()
                        .items()
                        .is_empty()
                );
                assert_eq!(exchanges.lock().unwrap().len(), base);
                assert!(one_exchange!(manager.all()).is_empty());
                assert_eq!(one_exchange!(manager.count()), 7);
                assert!(one_exchange!(manager.get_by_iid(&crate::Iid::new("0x10").unwrap())).is_none());
                assert!(one_exchange!(manager.filter().unwrap().all()).is_empty());
                let refusal = manager.filter().unwrap().first().await.unwrap_err();
                assert_eq!(refusal.code(), "manager_first_requires_identity");
                assert_eq!(exchanges.lock().unwrap().len(), expected);
                let crate::Connection::Proxy(proxy) = &connection else {
                    unreachable!()
                };
                let field = proxy
                    .installed
                    .as_deref()
                    .unwrap()
                    .projection()
                    .models()
                    .values()
                    .find(|model| {
                        to_canonical_json(model.id()).unwrap() == <$model>::TYPE_ID_JSON.as_bytes()
                    })
                    .unwrap()
                    .query_tokens()
                    .fields()
                    .values()
                    .next()
                    .unwrap();
                let name = __codegen::FieldToken::<$model, Name>::new(
                    Box::leak(
                        String::from_utf8(to_canonical_json(field.declaring_id()).unwrap())
                            .unwrap()
                            .into_boxed_str(),
                    ),
                    Box::leak(
                        String::from_utf8(to_canonical_json(field).unwrap())
                            .unwrap()
                            .into_boxed_str(),
                    ),
                );
                let keyed = manager
                    .where_(
                        name,
                        type_bridge_orm::ProjectedManagerComparison::Eq,
                        &Name("alice".into()),
                    ).unwrap();
                assert!(one_exchange!(keyed.first()).is_none());
                assert_eq!(one_exchange!(manager.filter().unwrap().count()), 7);
                assert!(one_exchange!(manager.filter().unwrap().exists()));
                assert!(one_exchange!(manager.subtypes().all()).is_empty());
                assert_eq!(one_exchange!(manager.subtypes().count()), 7);
                assert!(one_exchange!(manager.subtypes().get_by_iid(&crate::Iid::new("0x10").unwrap())).is_none());
                let inserted = one_exchange!(manager.insert($create));
                assert_eq!(inserted.count(), $insert_count);
                if let Some(item) = inserted.item() {
                    assert_eq!(item.iid(), "0x20");
                    assert!(item.origin.projected().is_some());
                }
                assert_eq!(one_exchange!(manager.put($create)).count(), 0);
                assert_eq!(one_exchange!(manager.update(&crate::Iid::new("0x10").unwrap(), $create)).count(), 0);
                assert!(
                    one_exchange!(manager.insert_many(vec![$create]))
                        .items()
                        .is_empty()
                );
                assert!(
                    one_exchange!(manager.put_many(vec![$create]))
                        .items()
                        .is_empty()
                );
                assert!(
                    one_exchange!(manager.update_many(typed_update_inputs(vec![("0x10".into(), $create)])))
                        .items()
                        .is_empty()
                );
                one_exchange!(manager.delete(&crate::Iid::new("0x10").unwrap()));
                one_exchange!(manager.delete_many(&typed_iids(&["0x10".into()])));
                assert_eq!(one_exchange!(manager.delete_returning(&crate::Iid::new("0x10").unwrap())).count(), 0);
                assert!(
                    one_exchange!(manager.delete_many_returning(&typed_iids(&["0x10".into()])))
                        .items()
                        .is_empty()
                );
                assert_eq!(expected, base + 20);
            }};
        }
        exercise_manager!(connection.entities::<Person>(), PersonCreate, Person, 1);
        exercise_manager!(connection.relations::<Peer>(), PeerCreate, Peer, 0);
        assert_eq!(*capabilities.lock().unwrap(), 1);
        let authority = remote_fixture_authority();
        let (decoder, _) = sdk_queries_transport(0x7b);
        assert_eq!(exchanges.lock().unwrap().len(), 40);
        for (index, bytes) in exchanges.lock().unwrap().iter().enumerate() {
            let request =
                StagedRequest::decode(bytes, authority.declared(), &decoder.advertisement_contract)
                    .unwrap();
            assert_eq!(request.plans().len(), 1, "exchange {index}");
            if index % 20 >= 18 {
                // One plan owns the snapshot and deletion provider statements.
                assert_eq!(request.plans()[0].plan().statement_counts(), (1, 1));
            }
        }
    }

    #[derive(Debug)]
    struct RejectedPerson;
    impl sealed::Sealed for RejectedPerson {}
    impl Model for RejectedPerson {
        type Schema = TestSchema;
        const TYPE_ID_JSON: &'static str = Person::TYPE_ID_JSON;
    }
    impl ThingModel for RejectedPerson {
        fn thing_kind() -> __codegen::ThingKind {
            __codegen::ThingKind::Entity
        }
    }
    impl EntityModel for RejectedPerson {}
    impl CompleteModel for RejectedPerson {
        type Create = PersonCreate;
        fn iid(&self) -> &str {
            unreachable!()
        }
    }
    impl MaterializeModel for RejectedPerson {
        fn materialize(
            row: &HydratedRow,
            _: &HydrationCapability,
        ) -> std::result::Result<Self, ValidationError> {
            assert!(row.origin().projected().is_some());
            Err(ValidationError::new(
                "name",
                crate::ErrorCode::WRONG_CONCRETE_TYPE,
            ))
        }
    }

    #[tokio::test]
    async fn proxy_manager_materializer_failure_retains_commit_outcome_and_original_cause() {
        let (transport, exchanges) = sdk_queries_transport(0x7c);
        let remote = ProxyDatabase::connect(ProxyConnectionPolicy::with_exchange(transport))
            .await
            .unwrap()
            .with_schema(package())
            .unwrap();
        let error = remote
            .entities::<RejectedPerson>()
            .insert(PersonCreate)
            .await
            .unwrap_err();
        assert!(matches!(
            error.failure(),
            Some(type_bridge_contract::failure::Failure::Indeterminate { .. })
        ));
        let commit = std::error::Error::source(&error)
            .unwrap()
            .downcast_ref::<type_bridge_orm::session::staged::CommitError>()
            .unwrap();
        assert_eq!(
            commit.diagnostic().code().as_str(),
            "commit_outcome_unknown"
        );
        let callback = std::error::Error::source(commit)
            .unwrap()
            .downcast_ref::<QueryTargetError>()
            .unwrap();
        assert!(matches!(callback, QueryTargetError::Callback(_)));
        let original = std::error::Error::source(callback)
            .unwrap()
            .downcast_ref::<Error>()
            .unwrap();
        assert_eq!(original.reported_code(), "wrong_concrete_type");
        assert_eq!(original.flat_path(), ["name"]);
        assert!(
            std::error::Error::source(original)
                .unwrap()
                .is::<ValidationError>()
        );
        assert_eq!(exchanges.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn caller_owned_queries_and_transactions_share_the_staged_transport() {
        let (transport, exchanges) = sdk_queries_transport(0x79);
        let capabilities = Arc::clone(&transport.capabilities);
        let remote = ProxyDatabase::connect(ProxyConnectionPolicy::with_exchange(transport))
            .await
            .unwrap()
            .with_schema(package())
            .unwrap();
        let mut session = remote.query();
        let person = session.exact::<Person>();
        assert_eq!(session.select(person).count().await.unwrap(), 7);
        let mut builder = crate::plan::PlanBuilder::<TestSchema>::new();
        let _person = builder.exact::<Person>();
        builder.count();
        let plan = builder.build(&package()).unwrap();
        let mut transaction = remote
            .transaction(TransactionOptions::default())
            .await
            .unwrap();
        let pending = transaction.stage(&plan).unwrap();
        transaction.commit().await.unwrap();
        assert!(matches!(
            pending.get().unwrap().as_ref(),
            crate::staged::PlanAnswer::Count(7)
        ));
        assert_eq!(*capabilities.lock().unwrap(), 1);
        assert_eq!(exchanges.lock().unwrap().len(), 2);
    }

    struct FailingStagedTransport(Transport);
    impl ProxyExchange for FailingStagedTransport {
        fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
            self.0.capabilities()
        }
        fn exchange<'a>(
            &'a self,
            _: &'a [u8],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
            Box::pin(async {
                Err(Error::remote(
                    "application_transport_down",
                    "Application transport is unavailable",
                    Some(Box::new(std::io::Error::other("application cause"))),
                ))
            })
        }
    }

    #[tokio::test]
    async fn shared_transport_preserves_application_error_codes_and_sources() {
        let (transport, _) = sdk_queries_transport(0x7a);
        let remote = ProxyDatabase::connect(ProxyConnectionPolicy::with_exchange(
            FailingStagedTransport(transport),
        ))
        .await
        .unwrap()
        .with_schema(package())
        .unwrap();
        let mut session = remote.query();
        let person = session.exact::<Person>();
        let error = session.select(person).count().await.unwrap_err();
        assert_eq!(error.code(), crate::ErrorCode::REMOTE_CODE_UNKNOWN);
        assert_eq!(error.reported_code(), "application_transport_down");
        assert_eq!(
            std::error::Error::source(&error).unwrap().to_string(),
            "application cause"
        );
        for error in [
            remote.entities::<Person>().count().await.unwrap_err(),
            remote.entities::<Person>().all().await.unwrap_err(),
            remote
                .entities::<Person>()
                .get_by_iid(&crate::Iid::new("0x10").unwrap())
                .await
                .unwrap_err(),
            remote
                .entities::<Person>()
                .filter()
                .unwrap()
                .count()
                .await
                .unwrap_err(),
        ] {
            assert_eq!(error.code(), crate::ErrorCode::REMOTE_CODE_UNKNOWN);
            assert_eq!(error.reported_code(), "application_transport_down");
            assert_eq!(
                std::error::Error::source(&error).unwrap().to_string(),
                "application cause"
            );
        }
        let installed = remote.installed.as_ref().unwrap();
        let filter = type_bridge_orm::ProjectedManagerFilter::try_new(
            installed,
            type_bridge_contract::id::TypeId::new(
                type_bridge_contract::id::TypeKind::Entity,
                "person",
            )
            .unwrap(),
        )
        .unwrap();
        let error = type_bridge_orm::ProjectedManagerFilterExecutor::new(installed)
            .count_on_target(
                QueryTarget::Proxy(&remote.runtime.as_ref().unwrap().connection),
                &filter,
                type_bridge_orm::ProjectedManagerFilterInvocationControl::capture(
                    QueryExecutionResourceLimits::default(),
                    AnswerCancellation::default(),
                ),
            )
            .await
            .unwrap_err();
        assert_eq!(format!("{error:?}"), "Callback([REDACTED])");
        let error = target_error(error);
        assert_eq!(error.code(), crate::ErrorCode::REMOTE_CODE_UNKNOWN);
        assert_eq!(error.reported_code(), "application_transport_down");
        assert_eq!(
            std::error::Error::source(&error).unwrap().to_string(),
            "application cause"
        );
        let mut builder = crate::plan::PlanBuilder::<TestSchema>::new();
        let _person = builder.exact::<Person>();
        builder.count();
        let plan = builder.build(&package()).unwrap();
        let mut transaction = remote
            .transaction(TransactionOptions::default())
            .await
            .unwrap();
        let pending = transaction.stage(&plan).unwrap();
        let error = transaction.commit().await.unwrap_err();
        assert_eq!(error.code(), crate::ErrorCode::PROVIDER_OPERATION_FAILED);
        assert_eq!(error.commit_failure(), None);
        assert_eq!(pending.get().unwrap_err().code(), error.code());
        let source = std::error::Error::source(&error).unwrap();
        assert!(source.is::<type_bridge_orm::session::staged::CommitError>());
        let mut cause = Some(source);
        let mut found = false;
        while let Some(source) = cause {
            if let Some(source) = source.downcast_ref::<std::io::Error>() {
                assert_eq!(source.to_string(), "application cause");
                found = true;
                break;
            }
            cause = source.source();
        }
        assert!(
            found,
            "the original application transport cause must survive SDK conversion"
        );
        let rendered = format!("{error} {error:?}");
        assert!(!rendered.contains("application cause"));
        assert!(!rendered.contains("Application transport is unavailable"));
    }

    fn sdk_queries_transport(seed: u8) -> (Transport, Arc<Mutex<Vec<Vec<u8>>>>) {
        let signer = RemoteReplySigningKey::from_secret_bytes([seed; 32]);
        let mut capabilities = query_plan_capability_vocabulary();
        for capability in [
            CAP_QUERY_REMOTE_STAGED,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_WRITE,
            type_bridge_contract::query_remote::CAP_QUERY_STAGE_RESULT_REF,
            CAP_QUERY_REMOTE_ANSWER_DIMENSIONS,
        ] {
            capabilities.insert(CapabilityId::new(capability).unwrap());
        }
        let advertisement_contract = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("rust-client-test", "epoch-00000000003").unwrap(),
            signer.public_key(),
        );
        let advertisement = advertisement_contract.encode().unwrap();
        let exchanges = Arc::new(Mutex::new(Vec::new()));
        (
            Transport {
                advertisement_contract,
                advertisement,
                capabilities: Arc::new(Mutex::new(0)),
                exchanges: Arc::clone(&exchanges),
                failure: None,
                signer,
            },
            exchanges,
        )
    }

    async fn observe_sdk_queries_remote_cancellation() -> serde_json::Value {
        let (pre_transport, pre_exchanges) = sdk_queries_transport(0x71);
        let remote = ProxyDatabase::connect(
            ProxyConnectionPolicy::with_exchange(pre_transport)
                .answer_limits(QueryExecutionResourceLimits::default()),
        )
        .await
        .expect("Rust remote cancellation proof connects")
        .with_schema(package())
        .expect("Rust remote cancellation proof binds generated schema authority");
        let pre_signal = AnswerCancellation::default();
        pre_signal.cancel();
        let pre_result = remote.with_cancellation(pre_signal).read(people()).await;
        let pre_partial_result = pre_result.is_ok();
        let pre_error = pre_result.expect_err("pre-cancellation rejects before remote exchange");
        let pre_exchange_count = pre_exchanges.lock().unwrap().len();
        assert_eq!(pre_error.category(), crate::ErrorCategory::Cancelled);
        assert_eq!(pre_error.code(), "provider_cancelled");
        assert_eq!(pre_exchange_count, 0);
        assert!(!pre_partial_result);

        let decode_signal = AnswerCancellation::default();
        let response_completed = Arc::new(AtomicBool::new(false));
        let (decode_inner, decode_exchanges) = sdk_queries_transport(0x72);
        let decode_remote = ProxyDatabase::connect(ProxyConnectionPolicy::with_exchange(
            CancelBeforeDecodeTransport {
                inner: decode_inner,
                cancellation: decode_signal.clone(),
                response_completed: Arc::clone(&response_completed),
            },
        ))
        .await
        .expect("Rust decode-cancel remote connects")
        .with_schema(package())
        .expect("Rust decode-cancel remote binds generated schema authority");
        let decode_result = decode_remote
            .with_cancellation(decode_signal)
            .read(people())
            .await;
        let decode_partial_result = decode_result.is_ok();
        let decode_error = decode_result.expect_err("cancellation rejects before reply decode");
        let decode_exchange_count = decode_exchanges.lock().unwrap().len();
        assert_eq!(decode_error.category(), crate::ErrorCategory::Cancelled);
        assert_eq!(decode_error.code(), "provider_cancelled");
        assert_eq!(decode_exchange_count, 1);
        assert!(!decode_partial_result);

        let (abort_contract_transport, _) = sdk_queries_transport(0x73);
        let abort_exchanges = Arc::new(AtomicUsize::new(0));
        let abort_entered = Arc::new(Notify::new());
        let abort_dropped = Arc::new(AtomicBool::new(false));
        let abort_transport = CallerAbortTransport {
            advertisement: abort_contract_transport.advertisement,
            exchanges: Arc::clone(&abort_exchanges),
            entered: Arc::clone(&abort_entered),
            exchange_dropped: Arc::clone(&abort_dropped),
        };
        let abort_remote = ProxyDatabase::connect(
            ProxyConnectionPolicy::with_exchange(abort_transport)
                .answer_limits(QueryExecutionResourceLimits::default()),
        )
        .await
        .expect("Rust caller-abort remote connects")
        .with_schema(package())
        .expect("Rust caller-abort remote binds generated schema authority");
        let abort_signal = AnswerCancellation::default();
        let requester_signal = abort_signal.clone();
        let requester_entered = Arc::clone(&abort_entered);
        let requester = tokio::spawn(async move {
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                requester_entered.notified(),
            )
            .await
            .expect("caller transport exchange starts before cancellation");
            requester_signal.cancel();
        });
        let abort_error = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            abort_remote.with_cancellation(abort_signal).read(people()),
        )
        .await
        .expect("caller cancellation wakes the remote exchange")
        .expect_err("caller cancellation rejects the remote terminal");
        requester
            .await
            .expect("caller transport cancellation requester completes");
        let caller_transport_abort_supported = abort_error.category()
            == crate::ErrorCategory::Cancelled
            && abort_error.code() == "provider_cancelled"
            && abort_exchanges.load(AtomicOrdering::SeqCst) == 1
            && abort_dropped.load(AtomicOrdering::SeqCst);
        assert!(caller_transport_abort_supported);

        serde_json::json!({
            "before_exchange": {
                "category": pre_error.category().as_str(),
                "code": pre_error.code().as_str(),
                "exchange_count": pre_exchange_count,
                "partial_result": pre_partial_result,
            },
            "during_decode": {
                "category": decode_error.category().as_str(),
                "code": decode_error.code().as_str(),
                "exchange_count": decode_exchange_count,
                "partial_result": decode_partial_result,
            },
            "caller_transport_abort_supported": caller_transport_abort_supported,
            "server_exchange_cancelled_after_send": !response_completed.load(AtomicOrdering::SeqCst),
        })
    }

    fn sdk_queries_remote_diagnostic_observation(
        error: &crate::Error,
        claim_consumed: bool,
    ) -> serde_json::Value {
        let path = error
            .path()
            .iter()
            .map(|segment| match segment {
                crate::ErrorPathSegment::ContractField(value) => {
                    serde_json::json!({"kind": "contract_field", "value": value})
                }
                crate::ErrorPathSegment::Index(value) => {
                    serde_json::json!({"kind": "index", "value": value})
                }
                crate::ErrorPathSegment::ContractIdentity(value) => {
                    serde_json::json!({"kind": "contract_identity", "value": value})
                }
                other => panic!("unexpected authenticated proof path segment: {other:?}"),
            })
            .collect::<Vec<_>>();
        let mut details = serde_json::Map::new();
        for (name, detail) in error.details() {
            let value = match detail {
                crate::ErrorDetail::Long(value) => {
                    serde_json::json!({"kind": "signed", "value": value.to_string()})
                }
                crate::ErrorDetail::Boolean(value) => {
                    serde_json::json!({"kind": "boolean", "value": value})
                }
                crate::ErrorDetail::QueryIdentity(value) => {
                    serde_json::json!({"kind": "query_identity", "value": value})
                }
                crate::ErrorDetail::QueryIdentityList(values) => {
                    serde_json::json!({"kind": "query_identity_list", "value": values})
                }
                other => panic!("unexpected authenticated proof detail: {other:?}"),
            };
            assert!(details.insert(name.clone(), value).is_none());
        }
        let visible = format!("{}{:?}{:?}", error.message(), path, details);
        let redacted = !visible.contains("provider-secret") && !visible.contains("must-not-cross");
        serde_json::json!({
            "category": error.category().as_str(),
            "code": error.code().as_str(),
            "message": error.message(),
            "path": path,
            "details": details,
            "redacted": redacted,
            "claim_consumed": claim_consumed,
        })
    }

    async fn observe_sdk_queries_remote_structured_diagnostic() -> serde_json::Value {
        let signer = RemoteReplySigningKey::from_secret_bytes([0x42; 32]);
        let mut capabilities = query_plan_capability_vocabulary();
        for capability in [CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_ANSWER_DIMENSIONS] {
            capabilities.insert(CapabilityId::new(capability).unwrap());
        }
        let advertisement_contract = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("rust-generated-acceptance", "epoch-00000000002").unwrap(),
            signer.public_key(),
        );
        let advertisement = advertisement_contract.encode().unwrap();
        let exchanges = Arc::new(Mutex::new(Vec::new()));
        let failure = Diagnostic::new(
            ErrorCode::REMOTE_APPLICATION_FAILURE,
            "provider-secret remote query literal and endpoint",
        )
        .with_path(DiagnosticPath::from_segments([
            DiagnosticPathSegment::Field("plan".into()),
            DiagnosticPathSegment::Index(2),
            DiagnosticPathSegment::Identifier("person".into()),
        ]))
        .with_detail("attempt", -7_i64)
        .with_detail("expected", vec!["person".to_owned(), "employee".to_owned()])
        .with_detail("retryable", false)
        .with_detail("subject", "person")
        .with_detail("provider_secret", "must-not-cross");
        let transport = Transport {
            advertisement_contract,
            advertisement,
            capabilities: Arc::new(Mutex::new(0)),
            exchanges: Arc::clone(&exchanges),
            failure: Some(failure),
            signer,
        };
        let remote = ProxyDatabase::connect(
            ProxyConnectionPolicy::with_exchange(transport).answer_limits(small_limits()),
        )
        .await
        .expect("Rust structured-diagnostic proof connects")
        .with_schema(package())
        .expect("Rust structured-diagnostic proof binds generated schema authority");
        let mut session = remote.query();
        let person = session.exact::<Person>();
        let query = session.select(person);
        let error = query
            .one()
            .await
            .expect_err("signed application failure reaches the generated query facade");
        let exchange_count = exchanges.lock().unwrap().len();
        let claim_consumed = exchange_count == 1
            && error.code() == "remote_application_failure"
            && !error.details().is_empty();
        assert_eq!(exchange_count, 1);
        assert!(claim_consumed);
        let observation = sdk_queries_remote_diagnostic_observation(&error, claim_consumed);
        assert_eq!(observation["redacted"], true);
        observation
    }

    fn sdk_queries_proof_source(root: &Path, relative: &str) -> serde_json::Value {
        let path = root.join(relative);
        let bytes = fs::read(&path)
            .unwrap_or_else(|error| panic!("proof source {} is readable: {error}", path.display()));
        serde_json::json!({
            "path": relative,
            "sha256": format!("{:x}", Sha256::digest(bytes)),
        })
    }

    fn requested_sdk_queries_proof_fragment() -> Option<(PathBuf, String)> {
        let destination = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT");
        let run_nonce = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE");
        assert_eq!(
            destination.is_some(),
            run_nonce.is_some(),
            "Rust proof fragment output and run nonce must be configured together",
        );
        let destination = PathBuf::from(destination?);
        assert!(
            destination.is_absolute(),
            "Rust proof destination must be absolute"
        );
        let parent = destination
            .parent()
            .expect("Rust proof destination has a parent");
        let parent_metadata =
            fs::symlink_metadata(parent).expect("Rust proof destination parent exists");
        assert!(
            parent_metadata.is_dir() && !parent_metadata.file_type().is_symlink(),
            "Rust proof destination parent must be a non-symlink directory"
        );
        assert!(
            matches!(fs::symlink_metadata(&destination), Err(error) if error.kind() == std::io::ErrorKind::NotFound),
            "Rust proof destination must not already exist"
        );
        let run_nonce = run_nonce
            .expect("Rust proof run nonce exists")
            .into_string()
            .expect("Rust proof run nonce must be UTF-8");
        assert!(
            run_nonce.len() == 64
                && run_nonce
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "Rust proof run nonce must be 64 lowercase hexadecimal digits"
        );
        Some((destination, run_nonce))
    }

    fn publish_sdk_queries_rust_proof_fragment(
        destination: &Path,
        run_nonce: &str,
        results: Vec<serde_json::Value>,
    ) {
        let core = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("Rust crate lives beneath type-bridge-core");
        let repository = core
            .parent()
            .expect("type-bridge-core has a repository parent");
        let sources = ["type-bridge-core/crates/rust/src/remote.rs"];
        let fragment = serde_json::json!({
            "format": "typebridge.sdk-queries-proof-fragment/v1",
            "binding": "rust",
            "semantic_profile": crate::sdk_profile_matrix::requested("queries").semantic_profile,
            "run_nonce": run_nonce,
            "contract": {
                "allowlist": sdk_queries_proof_source(repository, "tests/contracts/sdk_conformance/queries/proof-fragment-allowlist.json"),
                "journey": sdk_queries_proof_source(repository, "tests/contracts/sdk_conformance/queries/journey.json"),
                "proof_schema": sdk_queries_proof_source(repository, "tests/contracts/sdk_conformance/queries/proof-fragment-schema.json"),
            },
            "producer": {
                "id": "type-bridge-rust.generated-query-proof",
                "sources": sources
                    .iter()
                    .map(|source| sdk_queries_proof_source(repository, source))
                    .collect::<Vec<_>>(),
            },
            "results": results,
        });
        let mut bytes =
            to_canonical_json(&fragment).expect("Rust queries proof fragment canonicalizes");
        bytes.push(b'\n');
        assert!(bytes.len() <= 64 * 1024);
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .expect("Rust queries proof fragment is created once");
        output
            .write_all(&bytes)
            .expect("Rust queries proof fragment is written completely");
        output
            .sync_all()
            .expect("Rust queries proof fragment is durable");
    }

    #[tokio::test]
    async fn remote_database_fetches_capabilities_once_and_exchanges_once_per_terminal() {
        let signer = RemoteReplySigningKey::from_secret_bytes([0x31; 32]);
        let mut capabilities = query_plan_capability_vocabulary();
        for capability in [CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_ANSWER_DIMENSIONS] {
            capabilities.insert(CapabilityId::new(capability).unwrap());
        }
        let advertisement_contract = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("rust-client-test", "epoch-00000000001").unwrap(),
            signer.public_key(),
        );
        let advertisement = advertisement_contract.encode().unwrap();
        let capability_calls = Arc::new(Mutex::new(0));
        let exchanges = Arc::new(Mutex::new(Vec::new()));
        let transport = Transport {
            advertisement_contract,
            advertisement,
            capabilities: Arc::clone(&capability_calls),
            exchanges: Arc::clone(&exchanges),
            failure: None,
            signer,
        };
        let connection_resources =
            QueryExecutionResourceLimits::tightened(20_000, 10, 1_000_000, 90, 80, 70, 60, 2);
        let options =
            ProxyConnectionPolicy::with_exchange(transport).answer_limits(connection_resources);
        let remote = ProxyDatabase::connect(options)
            .await
            .unwrap()
            .with_schema(package())
            .unwrap();
        let mut session = remote.query();
        let person = session.exact::<Person>();
        let query = session.select(person);

        assert_eq!(query.count().await.unwrap(), 7);
        assert!(query.exists().await.unwrap());
        assert!(
            query
                .rows(crate::RowsOptions::new(2))
                .await
                .unwrap()
                .is_empty()
        );
        let page = query
            .page_by(person, crate::PageOptions::new(2).include_total(true))
            .await
            .unwrap();
        assert!(page.items().is_empty());
        assert_eq!(page.total(), Some(0));
        let reduction = query
            .reduce((crate::aggregate::count(person),))
            .await
            .expect("typed reductions use the same authenticated exchange");
        assert_eq!(reduction, (7,));
        assert_eq!(*capability_calls.lock().unwrap(), 1);

        let zero_timeout = QueryExecutionResourceLimits {
            timeout_milliseconds: type_bridge_orm::QueryTimeout::from_milliseconds(0),
            ..QueryExecutionResourceLimits::default()
        };
        let mut timed_session =
            remote.query_with_resources(zero_timeout, AnswerCancellation::default());
        let timed_person = timed_session.exact::<Person>();
        let count_without_deadline = timed_session
            .select(timed_person)
            .count()
            .await
            .expect("no deadline allows the caller transport");
        assert_eq!(count_without_deadline, 7);

        let cancellation = AnswerCancellation::default();
        cancellation.cancel();
        let mut cancelled_session =
            remote.query_with_resources(QueryExecutionResourceLimits::default(), cancellation);
        let cancelled_person = cancelled_session.exact::<Person>();
        let cancelled_error = cancelled_session
            .select(cancelled_person)
            .count()
            .await
            .expect_err("pre-cancellation must reject before caller transport");
        assert_eq!(cancelled_error.category(), crate::ErrorCategory::Cancelled);
        assert_eq!(cancelled_error.code(), "provider_cancelled");

        // A session's own query limits bound what it may prepare: a plan
        // ceiling of one byte refuses before the caller's transport.
        let mut limited_session = remote
            .query_with_resources(
                QueryExecutionResourceLimits::default(),
                AnswerCancellation::default(),
            )
            .with_query_limits(
                crate::QueryLimits::from_overrides([("canonical_bytes", 1)]).unwrap(),
            )
            .unwrap();
        let limited_person = limited_session.exact::<Person>();
        let limited_error = limited_session
            .select(limited_person)
            .count()
            .await
            .expect_err("a lowered plan ceiling must reject before caller transport");
        assert_eq!(
            limited_error.category(),
            crate::ErrorCategory::ResourceLimit
        );
        assert_eq!(limited_error.code(), "canonical_json_too_large");
        let Err(after_binding) = limited_session.with_query_limits(crate::QueryLimits::CANONICAL)
        else {
            panic!("limits cannot change once a binding exists");
        };
        assert_eq!(after_binding.code(), "query_limits_after_binding");

        let terminal_resources =
            QueryExecutionResourceLimits::tightened(10_000, 20, 900_000, 100, 70, 80, 50, 1);
        let mut tightened_session =
            remote.query_with_resources(terminal_resources, AnswerCancellation::default());
        let tightened_person = tightened_session.exact::<Person>();
        assert_eq!(
            tightened_session
                .select(tightened_person)
                .count()
                .await
                .unwrap(),
            7,
        );

        let requests = exchanges.lock().unwrap();
        assert_eq!(requests.len(), 7);
        assert!(
            std::str::from_utf8(&requests[0])
                .unwrap()
                .contains("\"format\":\"typebridge.query-remote-request/v3\"")
        );
        let authority = remote_fixture_authority();
        let request = StagedRequest::decode(
            &requests[6],
            authority.declared(),
            &RemoteCapabilities::decode(
                &remote
                    .runtime
                    .as_ref()
                    .unwrap()
                    .connection
                    .staged_advertisement()
                    .unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        let limits = request.limits();
        assert!(
            limits
                .deadline_ms
                .is_some_and(|deadline| deadline <= 10_000),
            "the wire carries the remaining portion of the tighter terminal timeout",
        );
        assert_eq!(limits.max_items, 10);
        assert_eq!(limits.max_bytes, 900_000);
        assert_eq!(limits.max_graph_nodes, Some(90));
        assert_eq!(limits.max_attribute_values, Some(70));
        assert_eq!(limits.max_collection_members, Some(70));
        assert_eq!(limits.max_role_players, Some(50));
        assert_eq!(limits.max_read_statements, 1);
    }

    #[tokio::test]
    async fn generated_remote_query_preserves_complete_authenticated_structured_diagnostic() {
        let signer = RemoteReplySigningKey::from_secret_bytes([0x42; 32]);
        let mut capabilities = query_plan_capability_vocabulary();
        for capability in [CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_ANSWER_DIMENSIONS] {
            capabilities.insert(CapabilityId::new(capability).unwrap());
        }
        let advertisement_contract = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("rust-generated-acceptance", "epoch-00000000002").unwrap(),
            signer.public_key(),
        );
        let advertisement = advertisement_contract.encode().unwrap();
        let capability_calls = Arc::new(Mutex::new(0));
        let exchanges = Arc::new(Mutex::new(Vec::new()));
        let diagnostic = Diagnostic::new(
            ErrorCode::REMOTE_APPLICATION_FAILURE,
            "the remote application rejected this query",
        )
        .with_path(DiagnosticPath::from_segments([
            DiagnosticPathSegment::Field("plan".into()),
            DiagnosticPathSegment::Index(2),
            DiagnosticPathSegment::Identifier("person".into()),
        ]))
        .with_detail("attempt", -7_i64)
        .with_detail("expected", vec!["person".to_owned(), "employee".to_owned()])
        .with_detail("retryable", false)
        .with_detail("subject", "person");
        let transport = Transport {
            advertisement_contract,
            advertisement,
            capabilities: Arc::clone(&capability_calls),
            exchanges: Arc::clone(&exchanges),
            failure: Some(diagnostic),
            signer,
        };
        let options = ProxyConnectionPolicy::with_exchange(transport).answer_limits(small_limits());
        let remote = ProxyDatabase::connect(options)
            .await
            .unwrap()
            .with_schema(package())
            .unwrap();
        let mut session = remote.query();
        let person = session.exact::<Person>();
        let error = session
            .select(person)
            .one()
            .await
            .expect_err("generated query must return the authenticated application failure");

        assert_eq!(error.category(), crate::ErrorCategory::Provider);
        assert_eq!(error.code(), "remote_application_failure");
        assert_eq!(error.message(), "The application's remote transport failed");
        assert_eq!(
            error.path(),
            &[
                crate::ErrorPathSegment::ContractField("plan".into()),
                crate::ErrorPathSegment::Index(2),
                crate::ErrorPathSegment::ContractIdentity("person".into()),
            ][..]
        );
        let details = error.details();
        assert_eq!(details.get("attempt"), Some(&crate::ErrorDetail::Long(-7)));
        assert_eq!(
            details.get("expected"),
            Some(&crate::ErrorDetail::QueryIdentityList(vec![
                "person".to_owned(),
                "employee".to_owned(),
            ]))
        );
        assert_eq!(
            details.get("retryable"),
            Some(&crate::ErrorDetail::Boolean(false))
        );
        assert_eq!(
            details.get("subject"),
            Some(&crate::ErrorDetail::QueryIdentity("person".to_owned()))
        );
        assert_eq!(*capability_calls.lock().unwrap(), 1);
        assert_eq!(exchanges.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn sdk_queries_rust_deterministic_proof_fragment() {
        let test_id = "remote::tests::sdk_queries_rust_deterministic_proof_fragment";
        let results = vec![
            serde_json::json!({
                "observation_ref": "cancellation_direct",
                "proof_kind": "direct_runtime",
                "test_id": test_id,
                "outcome": "passed",
                "observation": observe_sdk_queries_direct_cancellation().await,
            }),
            serde_json::json!({
                "observation_ref": "cancellation_remote",
                "proof_kind": "remote_runtime",
                "test_id": test_id,
                "outcome": "passed",
                "observation": observe_sdk_queries_remote_cancellation().await,
            }),
            serde_json::json!({
                "observation_ref": "remote_structured_diagnostic",
                "proof_kind": "diagnostic",
                "test_id": test_id,
                "outcome": "passed",
                "observation": observe_sdk_queries_remote_structured_diagnostic().await,
            }),
        ];
        if let Some((destination, run_nonce)) = requested_sdk_queries_proof_fragment() {
            publish_sdk_queries_rust_proof_fragment(&destination, &run_nonce, results);
        }
    }
    #[tokio::test]
    async fn raw_pair_works_before_and_after_schema_binding_with_one_proxy_call() {
        use crate::raw::TransactionKind;
        struct RawOnly(Arc<Mutex<Vec<Vec<u8>>>>, u64);
        impl ProxyExchange for RawOnly {
            fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
                panic!("raw fetched capabilities")
            }
            fn exchange<'a>(
                &'a self,
                _: &'a [u8],
            ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
                panic!("raw used typed exchange")
            }
            fn exchange_raw<'a>(
                &'a self,
                request: &'a [u8],
            ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
                let wire: serde_json::Value = serde_json::from_slice(request).unwrap();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as u64;
                assert!(wire["expires_at_unix_ms"].as_u64().unwrap() <= now + self.1);
                self.0.lock().unwrap().push(request.to_vec());
                Box::pin(async {
                    Ok(br#"{"answers":[{"large":9223372036854775807}],"answerType":"conceptDocuments"}"#.to_vec())
                })
            }
        }
        async fn check<S: Schema>(database: &ProxyDatabase<S>) {
            let answer = database
                .execute_query("exact raw query", TransactionKind::Read)
                .await
                .unwrap();
            assert_eq!(answer["answers"][0]["large"].as_i64(), Some(i64::MAX));
            let mut transaction = database
                .raw_transaction(TransactionKind::Write)
                .await
                .unwrap();
            transaction.execute_query("exact raw write").await.unwrap();
            assert_eq!(
                transaction
                    .execute_query("second")
                    .await
                    .unwrap_err()
                    .code(),
                "raw_transaction_single_query"
            );
            transaction.commit().await.unwrap();
            assert_eq!(
                transaction.rollback().await.unwrap_err().code(),
                "raw_transaction_already_committed"
            );
        }
        for caller_window in [1_000, 60_000] {
            let requests = Arc::new(Mutex::new(vec![]));
            let advertisement = sdk_queries_transport(0x70)
                .0
                .advertisement_contract
                .with_admission_window_milliseconds(5_000)
                .unwrap()
                .encode()
                .unwrap();
            let options = ProxyConnectionPolicy::with_exchange(RawOnly(
                requests.clone(),
                caller_window.min(5_000),
            ))
            .advertisement(advertisement)
            .admission_window_milliseconds(std::num::NonZeroU64::new(caller_window).unwrap());
            let database = ProxyDatabase::connect(options).await.unwrap();
            check(&database).await;
            let database = database.with_schema(package()).unwrap();
            check(&database).await;
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 4);
            for (request, query) in requests
                .iter()
                .zip(["exact raw query", "exact raw write"].into_iter().cycle())
            {
                let request: serde_json::Value = serde_json::from_slice(request).unwrap();
                assert_eq!(request["query"], query);
            }
        }
    }

    #[tokio::test]
    async fn a_raw_exchange_keeps_the_commit_outcome_its_error_names() {
        use crate::raw::TransactionKind;
        struct Failing(&'static str);
        impl ProxyExchange for Failing {
            fn capabilities(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + '_>> {
                panic!("raw fetched capabilities")
            }
            fn exchange<'a>(
                &'a self,
                _: &'a [u8],
            ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
                panic!("raw used typed exchange")
            }
            fn exchange_raw<'a>(
                &'a self,
                _: &'a [u8],
            ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send + 'a>> {
                let code = self.0;
                Box::pin(async move { Err(Error::remote(code, "transport text", None)) })
            }
        }
        for (code, outcome, retry_safe) in [
            (
                "commit_outcome_unknown",
                Some(crate::CommitFailure::OutcomeUnknown),
                false,
            ),
            (
                "commit_definitely_aborted",
                Some(crate::CommitFailure::Rejected),
                true,
            ),
            ("proxy_transport_failure", None, true),
        ] {
            let advertisement = sdk_queries_transport(0x71)
                .0
                .advertisement_contract
                .encode()
                .unwrap();
            let options =
                ProxyConnectionPolicy::with_exchange(Failing(code)).advertisement(advertisement);
            let database = ProxyDatabase::connect(options).await.unwrap();
            let error = database
                .execute_query("insert", TransactionKind::Write)
                .await
                .unwrap_err();
            assert_eq!(error.code(), code);
            assert_eq!(error.commit_failure(), outcome, "{code}");
            assert_eq!(error.retry_safe(), retry_safe, "{code}");
        }
    }
}
