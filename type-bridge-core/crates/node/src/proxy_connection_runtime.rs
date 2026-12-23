//! N-API seam for proxy connections over the built-in HTTP route.
//!
//! A [`NodeProxyConnection`] owns one verified [`ProxyQueryConnection`] and a
//! private provider runtime. Every terminal validates its request on the
//! JavaScript thread, then runs through [`QueryTarget::Proxy`] on that runtime
//! and settles a Promise, so neither the event loop nor the libuv pool waits on
//! the network.

use std::future::Future;
use std::sync::Arc;

use napi::bindgen_prelude::{Array, Env, JsValue, Object, Reference, Unknown};
use napi_derive::napi;
use type_bridge_orm::{
    AnswerTransport, ProviderRuntimeOwner, ProxyEndpoint, ProxyQueryConnection,
    QueryExecutionResourceLimits, QueryTarget, ValidatedMatchRequest,
};

use crate::match_runtime::{
    NodeMatchBindingHandle, NodeMatchFieldHandle, NodeMatchQueryHandle, NodeQueryCancellation,
    NodeQueryExecutionResources, NodeQueryLimits, napi_sdk_diagnostic, napi_target_error,
};
use crate::plan_model_remote_runtime::{
    count_request, exists_request, owned_advertisement, page_request, reduce_by_field_request,
    reduce_by_fields_request, reduce_request, rows_request,
};
use crate::plan_runtime::{NodePlanAuthority, coded_error};
use crate::runtime_projection::direct_tls_from_node;
use type_bridge_contract::error_code::ErrorCode;

/// A verified connection to a TypeBridge server reached over HTTP.
#[napi]
pub struct NodeProxyConnection {
    connection: Arc<ProxyQueryConnection>,
    runtime: Arc<ProviderRuntimeOwner>,
    /// Limits tighter than the connection's, set by `withAnswerLimits`.
    limits: Option<QueryExecutionResourceLimits>,
}

impl NodeProxyConnection {
    /// The limits this handle's plans run under: the connection's, or the
    /// tighter ones of `withAnswerLimits`.
    fn limits(&self) -> QueryExecutionResourceLimits {
        self.limits
            .unwrap_or_else(|| self.connection.answer_limits())
    }
}

#[napi]
impl NodeProxyConnection {
    /// Request delivery window in milliseconds; execution is independent.
    #[napi(getter, js_name = "admissionWindowMilliseconds")]
    pub fn admission_window_milliseconds(&self) -> napi::bindgen_prelude::BigInt {
        self.connection.admission_window_milliseconds().into()
    }

    /// Open `endpoint`, fetch its advertisement unless one is pinned, and
    /// verify it.
    ///
    /// `connectionLimits` bounds the fetch; `answerLimits` is the ceiling
    /// every terminal on the connection is constrained by. Header names and
    /// values are parallel arrays.
    #[napi(ts_return_type = "Promise<NodeProxyConnection>")]
    #[allow(clippy::too_many_arguments, reason = "flat explicit connect contract")]
    pub fn connect(
        env: Env,
        authority: &NodePlanAuthority,
        endpoint: String,
        tls_mode: String,
        tls_root_ca: Option<String>,
        header_names: Vec<String>,
        header_values: Vec<String>,
        advertisement: Option<Unknown>,
        connection_limits: Option<&NodeQueryExecutionResources>,
        answer_limits: Option<&NodeQueryExecutionResources>,
        cancellation: Option<&NodeQueryCancellation>,
        staged_advertisement: Option<Unknown>,
        admission_window_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        query_limits: Option<&NodeQueryLimits>,
    ) -> napi::Result<Object<'static>> {
        let query_limits = query_limits
            .map(|limits| limits.inner().validate_plan())
            .transpose()
            .map_err(|error| coded_error(ErrorCode::QUERY_LIMITS_INVALID, error.to_string()))?;
        if header_names.len() != header_values.len() {
            return Err(coded_error(
                ErrorCode::INTERNAL_FAILURE,
                "proxy header names and values must have the same length",
            ));
        }
        let admission_window_milliseconds = admission_window_milliseconds
            .map(|value| crate::match_runtime::bigint_u64(&value, "admissionWindowMilliseconds"))
            .transpose()?
            .unwrap_or(type_bridge_contract::query_remote::DEFAULT_ADMISSION_WINDOW_MILLISECONDS);
        let admission_window_milliseconds =
            std::num::NonZeroU64::new(admission_window_milliseconds).ok_or_else(|| {
                coded_error(
                    ErrorCode::PROXY_ADMISSION_WINDOW_INVALID,
                    "admissionWindowMilliseconds must be positive",
                )
            })?;
        let endpoint = header_names.into_iter().zip(header_values).fold(
            ProxyEndpoint::new(endpoint).tls(direct_tls_from_node(&tls_mode, tls_root_ca)?),
            |endpoint, (name, value)| endpoint.header(name, value),
        );
        let advertisement = advertisement
            .map(|advertisement| owned_advertisement(&env, advertisement))
            .transpose()?;
        let staged_advertisement = staged_advertisement
            .map(|advertisement| owned_advertisement(&env, advertisement))
            .transpose()?;
        let authority = authority.authority();
        // A proxy connection without explicit limits runs at the wire defaults,
        // not the direct ones an omitted `QueryExecutionResourceLimits` takes.
        let proxy_default = || QueryExecutionResourceLimits::default_for(AnswerTransport::Proxy);
        let connection_limits =
            connection_limits.map_or_else(proxy_default, NodeQueryExecutionResources::inner);
        let caller_item_limit = answer_limits.map(|limits| limits.inner().items);
        let answer_limits =
            answer_limits.map_or_else(proxy_default, NodeQueryExecutionResources::inner);
        let cancellation = cancellation
            .map(NodeQueryCancellation::inner)
            .unwrap_or_default();
        let runtime = ProviderRuntimeOwner::new().map(Arc::new).map_err(|error| {
            coded_error(
                ErrorCode::INTERNAL_FAILURE,
                format!("Failed to create Tokio runtime: {error}"),
            )
        })?;
        let owner = Arc::clone(&runtime);
        settle(&env, &runtime, async move {
            let connection = ProxyQueryConnection::connect(
                &endpoint,
                advertisement,
                authority,
                connection_limits,
                answer_limits,
                &cancellation,
            )
            .await
            .map_err(napi_sdk_diagnostic)?
            .with_admission_window_milliseconds(admission_window_milliseconds)
            .with_caller_item_limit(caller_item_limit);
            let connection = match query_limits {
                Some(limits) => connection.with_query_limits(limits).map_err(|error| {
                    coded_error(ErrorCode::QUERY_LIMITS_INVALID, error.to_string())
                })?,
                None => connection,
            };
            // A pinned staged advertisement must name the connection's
            // executor and reply key.
            let connection = match staged_advertisement {
                Some(staged) => connection
                    .with_staged_advertisement(staged)
                    .map_err(napi_sdk_diagnostic)?,
                None => connection,
            };
            Ok(Self {
                connection: Arc::new(connection),
                runtime: owner,
                limits: None,
            })
        })
    }

    /// Open a staged transaction whose commit is one signed
    /// `query-remote/v3` exchange. The staged advertisement is fetched from
    /// `/v3/capabilities` now; nothing else is sent until commit. An omitted
    /// kind is inferred from the staged writes.
    #[napi(ts_return_type = "Promise<NodeStagedTransaction>")]
    pub fn transaction(
        &self,
        env: Env,
        kind: Option<String>,
        cancellation: Option<&NodeQueryCancellation>,
    ) -> napi::Result<Object<'static>> {
        let mut options =
            crate::staged_transaction_runtime::staged_options(kind.as_deref(), None, None)?;
        let limits = self.limits();
        let token = cancellation.map(NodeQueryCancellation::inner);
        if self.limits.is_some() || token.is_some() {
            // A derived handle's limits bound every staged answer, value
            // plans included; the connection tightens them again. A
            // cancellable handle's token interrupts them.
            options = options.with_answer_limits(
                crate::staged_transaction_runtime::staged_answer_limits(
                    limits,
                    token.clone().unwrap_or_default(),
                ),
            );
        }
        if self.limits.is_some() {
            options.collect_phase_timestamps |= limits.collect_phase_timestamps;
            options.timeout = Some(
                options
                    .timeout
                    .unwrap_or(limits.timeout_milliseconds)
                    .constrained_by(limits.timeout_milliseconds),
            );
        }
        let cancellation = token.clone().unwrap_or_default();
        let connection = Arc::clone(&self.connection);
        let owner = Arc::clone(&self.runtime);
        settle(&env, &self.runtime, async move {
            let transaction = connection
                .staged_transaction(options, &cancellation)
                .await
                .map_err(napi_sdk_diagnostic)?;
            Ok(
                crate::staged_transaction_runtime::NodeStagedTransaction::new(transaction, owner)
                    .with_limits(limits)
                    .with_cancellation(token),
            )
        })
    }

    /// A handle over the same proxy connection whose plans and transactions
    /// run under `limits`. Limits only tighten: a limit looser than this
    /// handle's own (the connection's policy) is clamped to it.
    #[napi(js_name = "withAnswerLimits")]
    pub fn with_answer_limits(&self, limits: &NodeQueryExecutionResources) -> NodeProxyConnection {
        NodeProxyConnection {
            connection: Arc::clone(&self.connection),
            runtime: Arc::clone(&self.runtime),
            limits: Some(limits.inner().constrained_by(self.limits())),
        }
    }

    /// Fetch the server's schema-authority fingerprint (64 hex) on demand.
    /// No query path calls this.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn authority_fingerprint(
        &self,
        env: Env,
        cancellation: Option<&NodeQueryCancellation>,
    ) -> napi::Result<Object<'static>> {
        let cancellation = cancellation
            .map(NodeQueryCancellation::inner)
            .unwrap_or_default();
        let connection = Arc::clone(&self.connection);
        settle(&env, &self.runtime, async move {
            connection
                .authority_fingerprint(&cancellation)
                .await
                .map_err(napi_sdk_diagnostic)
        })
    }

    /// Download the server's exact canonical schema-authority bytes on
    /// demand, unverified. No query path calls this.
    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn schema_authority(
        &self,
        env: Env,
        cancellation: Option<&NodeQueryCancellation>,
    ) -> napi::Result<Object<'static>> {
        let cancellation = cancellation
            .map(NodeQueryCancellation::inner)
            .unwrap_or_default();
        let connection = Arc::clone(&self.connection);
        settle(&env, &self.runtime, async move {
            connection
                .schema_authority(&cancellation)
                .await
                .map(napi::bindgen_prelude::Buffer::from)
                .map_err(napi_sdk_diagnostic)
        })
    }

    /// The ceiling every terminal on this connection is constrained by.
    #[napi(getter)]
    pub fn answer_limits(&self) -> NodeQueryExecutionResources {
        NodeQueryExecutionResources::from_inner(self.limits())
    }

    /// Query policy tightened by the currently pinned staged server ceiling.
    #[napi(getter)]
    pub fn query_limits(&self) -> NodeQueryLimits {
        NodeQueryLimits::from_inner(self.connection.query_limits())
    }

    /// The query limits this connection was given, which bound its step
    /// statements; null leaves them the released defaults.
    #[napi(getter)]
    pub fn given_query_limits(&self) -> Option<NodeQueryLimits> {
        self.connection
            .given_query_limits()
            .map(NodeQueryLimits::from_inner)
    }

    /// Run a selected-row or exactly-one query.
    #[napi(ts_return_type = "Promise<NodeValidatedMatchResultHandle>")]
    pub fn rows(
        &self,
        env: Env,
        query: &NodeMatchQueryHandle,
        orders: Array,
        offset: Unknown,
        limit: Unknown,
        cardinality: String,
    ) -> napi::Result<Object<'static>> {
        self.execute(&env, query, || {
            rows_request(query, &orders, offset, limit, &cardinality)
        })
    }

    /// Run one distinct-root page.
    #[napi(ts_return_type = "Promise<NodeValidatedMatchResultHandle>")]
    #[allow(
        clippy::too_many_arguments,
        reason = "terminal mirrors released grammar"
    )]
    pub fn page(
        &self,
        env: Env,
        query: &NodeMatchQueryHandle,
        root: &NodeMatchBindingHandle,
        orders: Array,
        offset: Unknown,
        limit: Unknown,
        include_total: Unknown,
    ) -> napi::Result<Object<'static>> {
        self.execute(&env, query, || {
            page_request(query, root, &orders, offset, limit, include_total)
        })
    }

    /// Run one lossless distinct-root count.
    #[napi(ts_return_type = "Promise<NodeValidatedMatchResultHandle>")]
    pub fn count(
        &self,
        env: Env,
        query: &NodeMatchQueryHandle,
        root: &NodeMatchBindingHandle,
    ) -> napi::Result<Object<'static>> {
        self.execute(&env, query, || count_request(query, root))
    }

    /// Run one distinct-root existence query.
    #[napi(ts_return_type = "Promise<NodeValidatedMatchResultHandle>")]
    pub fn exists(
        &self,
        env: Env,
        query: &NodeMatchQueryHandle,
        root: &NodeMatchBindingHandle,
    ) -> napi::Result<Object<'static>> {
        self.execute(&env, query, || exists_request(query, root))
    }

    /// Run one typed ungrouped or grouped reduction over a distinct root.
    #[napi(ts_return_type = "Promise<NodeValidatedMatchResultHandle>")]
    pub fn reduce(
        &self,
        env: Env,
        query: &NodeMatchQueryHandle,
        root: &NodeMatchBindingHandle,
        group: Option<&NodeMatchBindingHandle>,
        reducers: Vec<String>,
        inputs: Vec<Option<Reference<NodeMatchFieldHandle>>>,
    ) -> napi::Result<Object<'static>> {
        self.execute(&env, query, || {
            reduce_request(query, root, group, &reducers, &inputs)
        })
    }

    /// Run one typed reduction grouped by a projected owned field.
    #[napi(
        js_name = "reduceByField",
        ts_return_type = "Promise<NodeValidatedMatchResultHandle>"
    )]
    pub fn reduce_by_field(
        &self,
        env: Env,
        query: &NodeMatchQueryHandle,
        root: &NodeMatchBindingHandle,
        group: &NodeMatchFieldHandle,
        reducers: Vec<String>,
        inputs: Vec<Option<Reference<NodeMatchFieldHandle>>>,
    ) -> napi::Result<Object<'static>> {
        self.execute(&env, query, || {
            reduce_by_field_request(query, root, group, &reducers, &inputs)
        })
    }

    /// Run one typed reduction grouped by an ordered tuple of projected owned
    /// fields.
    #[napi(
        js_name = "reduceByFields",
        ts_return_type = "Promise<NodeValidatedMatchResultHandle>"
    )]
    pub fn reduce_by_fields(
        &self,
        env: Env,
        query: &NodeMatchQueryHandle,
        root: &NodeMatchBindingHandle,
        groups: Vec<Reference<NodeMatchFieldHandle>>,
        reducers: Vec<String>,
        inputs: Vec<Option<Reference<NodeMatchFieldHandle>>>,
    ) -> napi::Result<Object<'static>> {
        self.execute(&env, query, || {
            reduce_by_fields_request(query, root, &groups, &reducers, &inputs)
        })
    }
}

impl NodeProxyConnection {
    pub(crate) fn handles(&self) -> (Arc<ProxyQueryConnection>, Arc<ProviderRuntimeOwner>) {
        (Arc::clone(&self.connection), Arc::clone(&self.runtime))
    }

    /// Validate one request on the JavaScript thread, then run it on this
    /// connection under the query session's policy constrained by the
    /// connection's ceiling.
    fn execute(
        &self,
        env: &Env,
        query: &NodeMatchQueryHandle,
        request: impl FnOnce() -> napi::Result<ValidatedMatchRequest>,
    ) -> napi::Result<Object<'static>> {
        let (deadline, cancellation) = query.begin_invocation()?;
        let validated = request()?;
        let (resources, deadline) =
            query.terminal_budget(&QueryTarget::Proxy(&self.connection), deadline);
        let registry = query.inner().registry_arc();
        let result_context = query.result_context(resources, deadline, cancellation.clone());
        let connection = Arc::clone(&self.connection);
        settle(env, &self.runtime, async move {
            let (request, result) = QueryTarget::Proxy(&connection)
                .execute(&registry, validated, resources, &cancellation, deadline)
                .await
                .map_err(napi_target_error)?;
            result_context.attach(request, result, registry)
        })
    }
}

/// Run `work` on the connection's runtime and return a Promise settled with
/// its outcome.
pub(crate) fn settle<T>(
    env: &Env,
    runtime: &Arc<ProviderRuntimeOwner>,
    work: impl Future<Output = napi::Result<T>> + Send + 'static,
) -> napi::Result<Object<'static>>
where
    T: napi::bindgen_prelude::ToNapiValue + Send + 'static,
{
    let (deferred, promise) = env.create_deferred::<T, _>()?;
    let execution = runtime.spawn(work);
    // Keep the runtime alive through completion, and turn a panic in `work`
    // into a rejection instead of a Promise that never settles.
    let owner = Arc::clone(runtime);
    runtime.spawn(async move {
        match execution.await {
            Ok(Ok(output)) => deferred.resolve(move |_env| Ok(output)),
            Ok(Err(error)) => deferred.reject(error),
            Err(_) => deferred.reject(coded_error(
                ErrorCode::INTERNAL_FAILURE,
                "query worker terminated unexpectedly",
            )),
        }
        drop(owner);
    });
    Ok(Object::from_raw(env.raw(), promise.raw()))
}
