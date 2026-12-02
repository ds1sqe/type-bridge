//! The live `/v3/staged` proxy fixture over TypeDB 3.13.6 (TYPEDB_ADDRESS /
//! TYPEDB_HTTP_PORT): seeded race databases, a recording transport policy
//! and an in-process proxy router. Shared by the server's staged live tests
//! and the Rust SDK's live plan-builder tests, so the server's own tests
//! never depend on the SDK crate.

#![allow(dead_code)]

#[path = "../../../orm/tests/support/plan_race.rs"]
pub mod race;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;
use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::query_remote::RemoteCapabilities;
use type_bridge_contract::schema::DeclaredSchema;
use type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome;
use type_bridge_core_lib::version::semantic_profile_id;
use type_bridge_orm::TxType;
use type_bridge_orm::session::backend::{AnswerLimits, QueryResult};
use type_bridge_orm::session::database::Database;
use type_bridge_orm::session::real_driver::ConnectOptions;
use type_bridge_schema::{ManagedDeltaContext, managed_schema_state};
use type_bridge_server::interceptor::{
    CommitOutcome, InterceptError, Interceptor, PolicyOutcome, PolicyPlan, RequestContext,
    StagedWriteAuthority,
};
use type_bridge_server::pipeline::PipelineBuilder;
use type_bridge_server::transport::staged::create_router;
use type_bridge_server::transport::staged::{StagedExecutor, StagedOutcome};
use type_bridge_server::transport::staged_state::StagedQueryState;

pub static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub type CommitRecord = (
    bool,
    String,
    Option<SdkCommitFailureOutcome>,
    Option<String>,
);

/// A transport policy: optionally vouches for writes, refuses plans
/// requiring one capability, withholds the next reply once armed, and
/// records every commit outcome.
#[derive(Default)]
pub struct LivePolicy {
    pub managed_control: bool,
    pub vouch: bool,
    pub refuse: Option<&'static str>,
    pub query_limits: Option<type_bridge_contract::limits::QueryLimits>,
    pub execution_timeout: Option<type_bridge_orm::QueryTimeout>,
    pub answer_limits: Option<type_bridge_orm::QueryExecutionResourceLimits>,
    pub withhold_next_reply: Arc<AtomicBool>,
    pub record_writes_only: bool,
    pub commits: Arc<Mutex<Vec<CommitRecord>>>,
}

impl Interceptor for LivePolicy {
    fn name(&self) -> &str {
        "live-staged-policy"
    }

    /// A vouching policy authenticates its caller.
    fn on_transport<'a>(
        &'a self,
        ctx: &'a mut RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        if self.vouch {
            ctx.client_id = "live-staged-client".to_owned();
        }
        Box::pin(async { Ok(()) })
    }

    fn on_write_authority<'a>(
        &'a self,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<StagedWriteAuthority, InterceptError>> + Send + 'a>>
    {
        let vouch = self.vouch;
        Box::pin(async move {
            if vouch {
                Ok(StagedWriteAuthority::Authenticated)
            } else {
                Ok(StagedWriteAuthority::Abstain)
            }
        })
    }

    fn on_plan<'a>(
        &'a self,
        _index: usize,
        plan: &'a PolicyPlan<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        let refused = self.refuse.is_some_and(|cap| plan.requires(cap));
        Box::pin(async move {
            if refused {
                Err(InterceptError::AccessDenied {
                    reason: "refused capability".into(),
                })
            } else {
                Ok(())
            }
        })
    }

    fn on_response<'a>(
        &'a self,
        _outcome: &'a PolicyOutcome<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        let withhold = self.withhold_next_reply.swap(false, Ordering::SeqCst);
        Box::pin(async move {
            if withhold {
                Err(InterceptError::AccessDenied {
                    reason: "audit sink unavailable".into(),
                })
            } else {
                Ok(())
            }
        })
    }

    fn on_commit<'a>(
        &'a self,
        outcome: &'a CommitOutcome<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        if self.record_writes_only
            && outcome.kind() != type_bridge_orm::session::staged::TransactionKind::Write
        {
            return Box::pin(async { Ok(()) });
        }
        self.commits.lock().expect("commits").push((
            outcome.committed(),
            outcome.code().to_owned(),
            outcome.certainty(),
            outcome.failure().and_then(|f| f.code()).map(str::to_owned),
        ));
        Box::pin(async { Ok(()) })
    }
}

pub fn connect_options() -> ConnectOptions {
    {
        let mut options = ConnectOptions::default();
        options.http_port = std::env::var("TYPEDB_HTTP_PORT")
            .unwrap_or_else(|_| "8000".into())
            .parse()
            .expect("TYPEDB_HTTP_PORT is a u16");
        options
    }
}

pub async fn connect(name: &str) -> Database {
    Database::connect_with_options(
        &std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into()),
        name,
        &std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into()),
        &std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into()),
        connect_options(),
    )
    .await
    .expect("connected database")
}

/// Whether the live server takes `given` rows, which every staged purchase
/// plan binds. A custom provider must also advertise given-row transport.
pub async fn given_rows_supported(test: &str) -> bool {
    let db = connect("tb_server_given_rows_probe").await;
    let supported = db.supports_given_stage();
    if !supported {
        eprintln!(
            "skipping {test}: TypeDB {} does not support given rows (3.12+)",
            db.server_version()
                .map_or_else(|| "of unknown version".to_owned(), |v| v.to_string())
        );
    }
    db.close().expect("probe connection closes");
    supported
}

/// The step purchase identifies its item and account by key.
pub async fn seeded(test: &str) -> (String, Database) {
    seeded_with(test, true).await
}

pub async fn seeded_keyless(test: &str) -> (String, Database) {
    seeded_with(test, false).await
}

pub fn database_name(test: &str) -> String {
    match std::env::var("TB_STAGED_DATABASE_PREFIX") {
        Ok(prefix) => format!(
            "{prefix}{test}_{}_{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
        Err(_) => live_database::name(&format!("server_staged_{test}")),
    }
}

async fn seeded_with(test: &str, keyed: bool) -> (String, Database) {
    let name = database_name(test);
    let db = connect(&name).await;
    db.create_database().await.expect("database created");
    let schema = race::SCHEMA_TYPEQL.replace(" @card(0..1)", "");
    let schema = if keyed {
        schema
            .replace("owns order-id @key", "owns order-id")
            .replace("owns name @key", "owns name")
    } else {
        schema.replace(" @key", "")
    };
    db.execute_raw(&schema, TxType::Schema)
        .await
        .expect("schema");
    seed(&db, "I1", "A1").await;
    (name, db)
}

pub async fn seed(db: &Database, item: &str, account: &str) {
    db.execute_raw(
        &format!(
            r#"insert $i isa item, has item-id "{item}", has stock 1, has price 40;
               $a isa account, has account-id "{account}", has balance 100;"#
        ),
        TxType::Write,
    )
    .await
    .expect("seed data");
}

pub struct Proxy {
    pub router: Router,
    pub advertisement: RemoteCapabilities,
    pub declared: DeclaredSchema,
    /// The managed semantics of the executor's authority, for plans built
    /// under it.
    pub semantics: type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint,
    pub commits: Arc<Mutex<Vec<CommitRecord>>>,
    /// The library entry over the same pipeline and state as the router.
    pub executor: Arc<StagedExecutor>,
}

impl Proxy {
    pub fn transaction(
        &self,
        options: type_bridge_orm::session::staged::TransactionOptions,
    ) -> type_bridge_orm::session::staged::Transaction {
        let router = self.router.clone();
        type_bridge_orm::session::staged::Transaction::over_proxy(
            self.declared.clone(),
            &self.advertisement.encode().unwrap(),
            Arc::new(move |body| {
                let router = router.clone();
                Box::pin(async move { Ok(call(&router, "POST", "/v3/staged", body).await) })
            }),
            options,
        )
        .unwrap()
    }

    /// Run signed request bytes through the library entry as an embedding
    /// host would: admit the caller through the pipeline, then execute.
    pub async fn execute_direct(&self, body: Vec<u8>) -> StagedOutcome {
        let pipeline = self.executor.pipeline();
        let metadata = std::collections::HashMap::from([
            ("transport".to_owned(), serde_json::json!("v3")),
            ("endpoint".to_owned(), serde_json::json!("staged")),
        ]);
        let mut ctx = pipeline.request_context(metadata);
        pipeline
            .begin_request(&mut ctx)
            .await
            .expect("transport admission");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        self.executor
            .execute_staged_request(ctx, body.into(), deadline)
            .await
    }
}

pub async fn proxy(name: &str, policy: LivePolicy, allow_unauthenticated: bool) -> Proxy {
    let scope = format!("server-live-{name}");
    proxy_with(name, policy, allow_unauthenticated, race::schema(), &scope).await
}

/// A proxy over `name` serving `declared` under managed `scope`.
pub async fn proxy_with(
    name: &str,
    policy: LivePolicy,
    allow_unauthenticated: bool,
    declared: DeclaredSchema,
    scope: &str,
) -> Proxy {
    let database = connect(name).await;
    proxy_with_database(
        name,
        policy,
        allow_unauthenticated,
        declared,
        scope,
        database,
    )
    .await
}

/// The same signed proxy fixture over a controlled provider backend.
pub async fn proxy_with_database(
    name: &str,
    policy: LivePolicy,
    allow_unauthenticated: bool,
    declared: DeclaredSchema,
    scope: &str,
    database: Database,
) -> Proxy {
    let profile = SemanticProfileId::new(
        semantic_profile_id(&database.server_version().expect("server version"))
            .expect("supported profile"),
    )
    .expect("profile");
    let delta_context = ManagedDeltaContext::new(
        ManagedScopeId::new(scope).expect("scope"),
        profile,
        CapabilitySet::new(),
    );
    let managed = managed_schema_state(&declared, &delta_context).expect("managed");
    let published = published_authority(&declared, &delta_context);
    let semantics = managed.managed_semantic_schema().clone();
    let constructor = if policy.managed_control {
        StagedQueryState::new
    } else {
        StagedQueryState::new_query_only
    };
    let mut state = constructor(
        CapabilitySet::new(),
        AnswerLimits::default(),
        database,
        declared.clone(),
        delta_context,
        managed,
    )
    .expect("executor advertisement")
    .with_query_limits(policy.query_limits.unwrap_or_default())
    .expect("query limits")
    .with_unauthenticated_staged_writes(allow_unauthenticated)
    .with_published_authority(&published)
    .expect("the proxy publishes its own authority");
    let answer_limits = policy
        .answer_limits
        .map(|mut limits| {
            if let Some(timeout) = policy.execution_timeout {
                limits.timeout_milliseconds = timeout;
            }
            limits
        })
        .or_else(|| {
            policy
                .execution_timeout
                .map(|timeout| type_bridge_orm::QueryExecutionResourceLimits {
                    timeout_milliseconds: timeout,
                    ..type_bridge_orm::QueryExecutionResourceLimits::default()
                })
        });
    if let Some(limits) = answer_limits {
        state = state.with_answer_limits(limits).expect("answer limits");
    }
    let state = Arc::new(state);
    let commits = Arc::clone(&policy.commits);
    let pipeline = PipelineBuilder::new()
        .with_default_database(name)
        .with_interceptor(policy)
        .build()
        .expect("pipeline");
    let pipeline = Arc::new(pipeline);
    let executor = Arc::new(StagedExecutor::new(
        Arc::clone(&pipeline),
        Arc::clone(&state),
    ));
    let router = create_router(pipeline, state);
    let bytes = call(&router, "GET", "/v3/capabilities", Vec::new()).await;
    let advertisement = RemoteCapabilities::decode(&bytes).expect("staged advertisement");
    Proxy {
        router,
        advertisement,
        declared,
        semantics,
        commits,
        executor,
    }
}

/// The verified, source-free authority a proxy over `declared` serves at
/// `GET /v3/authority`, as a generated package embeds it.
pub fn published_authority(
    declared: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> type_bridge_schema::VerifiedSchemaAuthority {
    type_bridge_schema::build_schema_authority(
        declared,
        declared.required_capabilities(),
        &ManagedDeltaContext::new(
            context.scope_id().clone(),
            context.semantic_profile().clone(),
            type_bridge_schema::schema_authority_capability_vocabulary(),
        ),
    )
    .expect("verified proxy authority")
}

pub async fn call(router: &Router, method: &str, uri: &str, body: Vec<u8>) -> Vec<u8> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .expect("request"),
        )
        .await
        .expect("route response");
    assert_eq!(response.status(), StatusCode::OK);
    response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec()
}

pub async fn row_count(db: &Database, query: &str) -> usize {
    match db.execute_raw(query, TxType::Read).await.expect("read") {
        QueryResult::Rows(rows) => rows.len(),
        other => panic!("expected rows, got {other:?}"),
    }
}

/// Stock, balance and purchases of `I1` / `A1`, as one comparable state.
pub async fn state(db: &Database) -> (usize, usize, usize, usize) {
    (
        row_count(
            db,
            r#"match $i isa item, has item-id "I1", has stock 0; select $i;"#,
        )
        .await,
        row_count(
            db,
            r#"match $a isa account, has account-id "A1", has balance 60; select $a;"#,
        )
        .await,
        row_count(db, "match $p isa purchase; select $p;").await,
        row_count(db, "match $i isa item, has price $p; select $i;").await,
    )
}

pub async fn drop_database(db: Database) {
    db.delete_database().await.expect("database deleted");
}

#[path = "../../../orm/tests/support/live_database.rs"]
pub mod live_database;
