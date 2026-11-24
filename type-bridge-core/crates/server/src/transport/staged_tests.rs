// Staged route tests sharing the mock backend, authority and policy fixtures.

use type_bridge_contract::codec::to_canonical_json;
use type_bridge_contract::query_plan::{
    DeleteItem, InsertThing, Operation, PlanSpec, QueryPlan, Stage, WriteReturns,
};
use type_bridge_contract::query_plan::{InputColumn, InputColumnId, InputRow, QueryOperand};
use type_bridge_contract::query_remote::{
    CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_WRITE, StagedAnswer,
    StagedLimits, StagedPlan, StagedRequestSpec, StagedRequest, VerifiedStagedReply,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint;
use type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

use super::*;
use crate::interceptor::{StagedWriteAuthority, CommitOutcome, PolicyPlan};
use crate::transport::staged::{
    create_router, STAGED_WRITE_NOT_AUTHORIZED, StagedExecutor, StagedOutcome, StagedOutcomeKind,
};
use type_bridge_orm::session::backend::BoundedAnswerLimits;

struct StagedFixture {
    advertisement: RemoteCapabilities,
    declared: DeclaredSchema,
    metrics: Arc<BackendMetrics>,
    query: Arc<StagedQueryState>,
    router: Router,
    /// The library entry over the same pipeline and query state as the router.
    executor: Arc<StagedExecutor>,
}

fn staged_fixture(pipeline: QueryPipeline, allow_unauthenticated_writes: bool) -> StagedFixture {
    timed_staged_fixture(pipeline, allow_unauthenticated_writes, None)
}

fn timed_staged_fixture(
    pipeline: QueryPipeline,
    allow_unauthenticated_writes: bool,
    timeout: Option<Duration>,
) -> StagedFixture {
    configured_staged_fixture(
        pipeline,
        allow_unauthenticated_writes,
        timeout,
        AnswerLimits::default(),
    )
}

fn configured_staged_fixture(
    pipeline: QueryPipeline,
    allow_unauthenticated_writes: bool,
    timeout: Option<Duration>,
    ceilings: AnswerLimits,
) -> StagedFixture {
    staged_fixture_on_server(
        pipeline,
        allow_unauthenticated_writes,
        timeout,
        ceilings,
        type_bridge_core_lib::version::Version::new(3, 12, 1),
    )
}

fn staged_fixture_on_server(
    pipeline: QueryPipeline,
    allow_unauthenticated_writes: bool,
    timeout: Option<Duration>,
    ceilings: AnswerLimits,
    server_version: type_bridge_core_lib::version::Version,
) -> StagedFixture {
    let authority = authority_fixture(false);
    let declared = authority.declared.clone();
    let metrics = Arc::new(BackendMetrics::default());
    metrics.staged_insert_rows.store(true, Ordering::SeqCst);
    let mut backend = CountingBackend::new(Arc::clone(&metrics));
    backend.server_version = server_version;
    let database = Database::with_backend(Box::new(backend), "server-staged-route");
    let query = StagedQueryState::new_query_only(
        CapabilitySet::new(),
        ceilings,
        database,
        authority.declared,
        authority.delta_context,
        authority.managed,
    )
    .expect("executor advertisement is canonical")
    .with_unauthenticated_staged_writes(allow_unauthenticated_writes)
    .with_published_authority(&verified_fixture_authority(false))
    .expect("the fixture publishes its own authority");
    let query = Arc::new(match timeout {
        Some(timeout) => query.with_execution_timeout(timeout),
        None => query,
    });
    let pipeline = Arc::new(pipeline);
    let executor = Arc::new(StagedExecutor::new(
        Arc::clone(&pipeline),
        Arc::clone(&query),
    ));
    let advertisement = executor.advertisement().clone();
    let router = create_router(pipeline, Arc::clone(&query));
    StagedFixture {
        advertisement,
        declared,
        metrics,
        query,
        router,
        executor,
    }
}

/// Call the library entry the way an embedding host does: admit the caller
/// through the pipeline, then hand over the signed request bytes.
async fn direct(fixture: &StagedFixture, request: &StagedRequest) -> StagedOutcome {
    let body = request.encode().expect("request bytes");
    let pipeline = fixture.executor.pipeline();
    let mut metadata = staged_request_metadata(&HeaderMap::new(), "staged");
    metadata.insert("transport".to_owned(), serde_json::json!("v3"));
    let mut ctx = pipeline
        .request_context(metadata);
    pipeline
        .begin_request(&mut ctx)
        .await
        .expect("transport admission");
    let deadline = fixture.query.execution_timeout.map(|timeout| Instant::now() + timeout);
    fixture
        .executor
        .execute_staged_request(ctx, body.into(), deadline)
        .await
}

/// The client identity the vouching test policies authenticate.
const VOUCHED_CLIENT: &str = "vouched-client";

/// A policy that authenticated its caller and vouches for staged writes.
struct VouchingPolicy;

impl Interceptor for VouchingPolicy {
    fn name(&self) -> &str {
        "vouching-policy"
    }

    fn on_transport<'a>(
        &'a self,
        ctx: &'a mut RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        ctx.client_id = VOUCHED_CLIENT.to_owned();
        Box::pin(async { Ok(()) })
    }




    fn on_write_authority<'a>(
        &'a self,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<StagedWriteAuthority, InterceptError>> + Send + 'a>>
    {
        Box::pin(async { Ok(StagedWriteAuthority::Authenticated) })
    }
}

fn vouching_pipeline() -> QueryPipeline {
    PipelineBuilder::new()
        .with_default_database("server-staged-route")
        .with_interceptor(VouchingPolicy)
        .build()
        .expect("query pipeline")
}

fn person() -> TypeId {
    TypeId::new(TypeKind::Entity, "transport-person").expect("type")
}

fn spec(operation: Operation, pipeline: Vec<Stage>, columns: Vec<BindingId>) -> PlanSpec {
    PlanSpec {
        bindings: vec![AssertionBinding::new(
            BindingId::new(0).expect("binding"),
            QueryVariable::new("person").expect("variable"),
        )],
        inputs: vec![],
        given_rows: None,
        operation,
        pipeline,
        output: QueryOutput::Rows { columns },
        managed_semantics: executor_semantics(),
        functions: vec![],
    }
}

/// The fixture authority as the verified, source-free artifact a generated
/// package embeds and a server loads.
fn verified_fixture_authority(include_unexpected: bool) -> type_bridge_schema::VerifiedSchemaAuthority {
    let authority = authority_fixture(include_unexpected);
    type_bridge_schema::build_schema_authority(
        &authority.declared,
        authority.declared.required_capabilities(),
        &type_bridge_schema::ManagedDeltaContext::new(
            authority.delta_context.scope_id().clone(),
            authority.delta_context.semantic_profile().clone(),
            type_bridge_schema::schema_authority_capability_vocabulary(),
        ),
    )
    .expect("verified fixture authority")
}

/// The managed semantics of the fixture executor's authority, which every
/// plan it admits carries.
fn executor_semantics() -> ManagedSemanticSchemaFingerprint {
    authority_fixture(false).managed.managed_semantic_schema().clone()
}

fn insert_plan(declared: &DeclaredSchema) -> QueryPlan {
    insert_returning(declared, WriteReturns::Matched, vec![])
}

fn insert_returning(
    declared: &DeclaredSchema,
    returns: WriteReturns,
    columns: Vec<BindingId>,
) -> QueryPlan {
    insert_named(declared, returns, columns, "ada")
}

fn insert_named(
    declared: &DeclaredSchema,
    returns: WriteReturns,
    columns: Vec<BindingId>,
    value: &str,
) -> QueryPlan {
    let name = AttributeId::new("transport-name").expect("attribute");
    let thing = InsertThing {
        binding: BindingId::new(0).expect("binding"),
        type_id: person(),
        fields: vec![(
            OwnsFactId::new(person(), name).expect("owns"),
            QueryOperand::Literal {
                value: CanonicalValue::String(CanonicalString::new(value).expect("text")),
            },
        )],
        players: vec![],
    };
    let operation = Operation::Write { returns };
    let pipeline = vec![Stage::Insert {
        things: vec![thing],
    }];
    QueryPlan::new(spec(operation, pipeline, columns), declared).expect("insert plan")
}

fn rows_plan(declared: &DeclaredSchema) -> QueryPlan {
    let binding = BindingId::new(0).expect("binding");
    let pattern = QueryPattern::Isa {
        binding,
        include_subtypes: false,
        type_id: person(),
    };
    let pipeline = vec![Stage::Match {
        patterns: vec![pattern.into()],
    }];
    QueryPlan::new(spec(Operation::Rows, pipeline, vec![binding]), declared).expect("rows plan")
}

fn count_plan(declared: &DeclaredSchema) -> QueryPlan {
    rows_plan(declared)
        .with_operation(Operation::Count, declared)
        .expect("count plan")
}

fn now_ms() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("millis")
}

fn staged(fixture: &StagedFixture, plans: &[QueryPlan], nonce: &str) -> StagedRequest {
    let spec = StagedRequestSpec {
        nonce: nonce.into(),
        kind: None,
        limits: StagedLimits::default(),
        plans: plans
            .iter()
            .map(|plan| StagedPlan::new(plan, vec![], &fixture.declared).expect("entry"))
            .collect(),
        prepared_at_unix_ms: now_ms(),
    };
    StagedRequest::new(spec, &fixture.declared, &fixture.advertisement).expect("request")
}

async fn call(router: &Router, method: &str, uri: &str, body: Vec<u8>) -> Vec<u8> {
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

async fn post(fixture: &StagedFixture, request: &StagedRequest) -> Vec<u8> {
    let body = request.encode().expect("request bytes");
    call(&fixture.router, "POST", "/v3/staged", body).await
}

fn verify(fixture: &StagedFixture, request: &StagedRequest, reply: &[u8]) -> VerifiedStagedReply {
    VerifiedStagedReply::decode(
        reply,
        request,
        &fixture.advertisement,
        fixture.query.signer.public_key(),
        &Ed25519RemoteReplyVerifier,
    )
    .expect("signed staged reply verifies")
}

fn failure_code(reply: &VerifiedStagedReply) -> &str {
    reply.diagnostic().expect("failed reply").code()
}

#[tokio::test]
async fn staged_capabilities_match_the_executor_authority() {
    let fixture = staged_fixture(default_pipeline(), false);
    let advertised = call(&fixture.router, "GET", "/v3/capabilities", Vec::new()).await;
    let advertised = RemoteCapabilities::decode(&advertised).expect("staged advertisement");
    assert_eq!(advertised, fixture.advertisement);
    for capability in [
        CAP_QUERY_REMOTE_STAGED,
        CAP_QUERY_REMOTE_WRITE,
        type_bridge_contract::query_remote::CAP_QUERY_STAGE_RESULT_REF,
        type_bridge_contract::query_remote::CAP_QUERY_STAGE_HYDRATION_V1,
        "query.fetch.thing",
        "query.write.attach",
    ] {
        assert!(
            advertised.capabilities()
                .contains(&CapabilityId::new(capability).expect("capability"))
        );
    }
    assert_eq!(advertised.executor(), fixture.query.advertisement.executor());
    let capabilities = fixture.query.advertisement.capabilities();
    assert!(capabilities.contains(&CapabilityId::new(CAP_QUERY_REMOTE_STAGED).expect("capability")));
}

#[tokio::test]
async fn staged_read_commits_and_signs_its_reply() {
    let fixture = staged_fixture(default_pipeline(), false);
    let request = staged(&fixture, &[count_plan(&fixture.declared)], TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(reply.committed());
    assert_eq!(reply.answers(), [StagedAnswer::Count { value: 0 }]);
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);

    // An unkeyed request replays its nonce only once.
    let replay = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&replay), "query_remote_replay");
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unauthenticated_staged_write_is_refused_before_anything_opens() {
    let fixture = staged_fixture(default_pipeline(), false);
    let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), STAGED_WRITE_NOT_AUTHORIZED);
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
}

/// Code of a refusal signed before any request was decoded.
fn unbound_code(fixture: &StagedFixture, bytes: &[u8]) -> String {
    decode_signed_staged_failure(
        bytes,
        &fixture.advertisement.fingerprint().expect("fingerprint"),
        fixture.advertisement.reply_key(),
        u64::try_from(type_bridge_contract::limits::MAX_REMOTE_ENVELOPE_BYTES)
            .expect("wire ceiling"),
        &Ed25519RemoteReplyVerifier,
    )
    .expect("unbound failure envelope")
    .diagnostic()
    .expect("failure diagnostic")
    .code()
    .as_str()
    .to_owned()
}

#[derive(Clone, Copy)]
enum WriteVouch {
    Vouch,
    Fail,
    Hang,
}

/// A host policy with transport hooks and explicit write admission.
struct StagedGate {
    vouch: WriteVouch,
    transports: AtomicUsize,
}

impl StagedGate {
    fn new(vouch: WriteVouch) -> Arc<Self> {
        Arc::new(Self {
            vouch,
            transports: AtomicUsize::new(0),
        })
    }
}

impl Interceptor for Arc<StagedGate> {
    fn name(&self) -> &str {
        "staged-gate"
    }




    fn on_transport<'a>(
        &'a self,
        _ctx: &'a mut RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        self.transports.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }


    fn on_write_authority<'a>(
        &'a self,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<StagedWriteAuthority, InterceptError>> + Send + 'a>>
    {
        let vouch = self.vouch;
        Box::pin(async move {
            match vouch {
                WriteVouch::Vouch => Ok(StagedWriteAuthority::Authenticated),
                WriteVouch::Fail => Err(InterceptError::Internal("identity store down".into())),
                WriteVouch::Hang => std::future::pending().await,
            }
        })
    }
}

fn gate_pipeline(gate: &Arc<StagedGate>) -> QueryPipeline {
    PipelineBuilder::new()
        .with_default_database("server-staged-route")
        .with_interceptor(Arc::clone(gate))
        .build()
        .expect("query pipeline")
}



#[tokio::test]
async fn policy_transport_is_admitted() {
    let gate = StagedGate::new(WriteVouch::Vouch);
    let fixture = staged_fixture(gate_pipeline(&gate), false);
    let request = staged(&fixture, &[count_plan(&fixture.declared)], TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(reply.committed());
    assert_eq!(gate.transports.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn failing_write_authority_refuses_before_anything_opens() {
    let gate = StagedGate::new(WriteVouch::Fail);
    let fixture = staged_fixture(gate_pipeline(&gate), false);
    let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "query_remote_policy_rejected");
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn hanging_write_authority_times_out_before_anything_opens() {
    let gate = StagedGate::new(WriteVouch::Hang);
    let fixture = timed_staged_fixture(
        gate_pipeline(&gate),
        false,
        Some(Duration::from_millis(200)),
    );
    let request = staged_with(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE,
        StagedLimits { collect_phase_timestamps: true, ..Default::default() }, now_ms());
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "transaction_deadline_exceeded");
    let host = reply.diagnostic().unwrap().host_json().unwrap();
    assert_eq!(host["details"]["execution_phase"]["value"], "accepted");
    let stamps = host["details"]["execution_timeline"]["value"]["stamps"].as_array().unwrap();
    assert_eq!(stamps.iter().map(|stamp| stamp["phase"].as_str().unwrap()).collect::<Vec<_>>(), ["fired", "accepted", "failed"]);
    assert_eq!(stamps[1]["offset_milliseconds"], 0);
    assert_eq!(stamps[2]["failing_phase"], "accepted");
    assert!(stamps.iter().all(|stamp| stamp.get("statement_index").is_none()));
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn vouched_or_explicitly_allowed_staged_writes_commit() {
    for fixture in [
        staged_fixture(vouching_pipeline(), false),
        staged_fixture(default_pipeline(), true),
    ] {
        let plans = [
            insert_plan(&fixture.declared),
            count_plan(&fixture.declared),
        ];
        let request = staged(&fixture, &plans, TEST_NONCE);
        let reply = verify(&fixture, &request, &post(&fixture, &request).await);
        assert!(reply.committed());
        assert_eq!(
            reply.answers(),
            [
                StagedAnswer::Matched { value: 1 },
                StagedAnswer::Count { value: 0 }
            ]
        );
        assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test]
async fn staged_standalone_inserts_refuse_missing_or_extra_provider_rows() {
    for count in [0, 2] {
        let fixture = staged_fixture(vouching_pipeline(), false);
        fixture.metrics.staged_insert_rows.store(false, Ordering::SeqCst);
        *fixture.metrics.rows.lock().expect("rows lock") = vec![serde_json::json!({}); count];
        let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
        let reply = verify(&fixture, &request, &post(&fixture, &request).await);
        assert!(!reply.committed());
        assert_eq!(failure_code(&reply), "query_remote_document_value");
        assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn unsignable_reply_after_a_committed_write_reports_an_unknown_outcome() {
    let fixture = staged_fixture(default_pipeline(), true);
    // The provider row fits, but the signed reply does not: commit stays unknown.
    let spec = StagedRequestSpec {
        nonce: TEST_NONCE.into(),
        kind: None,
        limits: StagedLimits {
            max_bytes: 128,
            ..StagedLimits::default()
        },
        plans: vec![
            StagedPlan::new(&insert_plan(&fixture.declared), vec![], &fixture.declared)
                .expect("entry"),
        ],
        prepared_at_unix_ms: now_ms(),
    };
    let request =
        StagedRequest::new(spec, &fixture.declared, &fixture.advertisement).expect("request");
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "commit_outcome_unknown");
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 1);
}

/// A response policy that withholds every reply while `withhold` is set,
/// and records every `(success, code)` it audits.
#[derive(Default)]
struct WithholdsReplies {
    withhold: AtomicBool,
    audited: Mutex<Vec<(bool, String)>>,
}

impl Interceptor for Arc<WithholdsReplies> {
    fn name(&self) -> &str {
        "withholds-replies"
    }




    fn on_response<'a>(
        &'a self,
        outcome: &'a PolicyOutcome<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        self.audited
            .lock()
            .expect("audited")
            .push((outcome.success(), outcome.code().to_owned()));
        let withhold = self.withhold.load(Ordering::SeqCst);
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
}

fn withholding_fixture() -> (Arc<WithholdsReplies>, StagedFixture) {
    let policy = Arc::new(WithholdsReplies::default());
    let pipeline = PipelineBuilder::new()
        .with_default_database("server-staged-route")
        .with_interceptor(VouchingPolicy)
        .with_interceptor(Arc::clone(&policy))
        .build()
        .expect("query pipeline");
    (policy, staged_fixture(pipeline, true))
}

#[tokio::test]
async fn reply_withheld_after_a_committed_write_reports_an_unknown_outcome() {
    let (policy, fixture) = withholding_fixture();
    let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
    policy.withhold.store(true, Ordering::SeqCst);
    let first = post(&fixture, &request).await;
    policy.withhold.store(false, Ordering::SeqCst);
    let reply = verify(&fixture, &request, &first);
    // Committed but withheld: never the safe-to-retry policy refusal.
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "commit_outcome_unknown");
    let projected = reply
        .diagnostic()
        .expect("failed reply")
        .host_json()
        .expect("json");
    assert_eq!(projected["details"]["commit_outcome"]["value"], "unknown");
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 1);

    // A withheld read stays the policy refusal.
    let (policy, fixture) = withholding_fixture();
    policy.withhold.store(true, Ordering::SeqCst);
    let request = staged(&fixture, &[count_plan(&fixture.declared)], TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&reply), "query_remote_policy_rejected");
}

#[tokio::test]
async fn unmappable_write_answers_are_refused_before_commit() {
    let fixture = staged_fixture(vouching_pipeline(), false);
    // The provider row lacks the projected column and must fail before commit.
    *fixture.metrics.rows.lock().expect("rows lock") = vec![serde_json::json!({})];
    let binding = BindingId::new(0).expect("binding");
    let plan = insert_returning(&fixture.declared, WriteReturns::Rows, vec![binding]);
    let request = staged(&fixture, &[plan], TEST_NONCE);
    let first = post(&fixture, &request).await;
    let reply = verify(&fixture, &request, &first);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "query_remote_answer_concept");
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 1);

    // A read keeps its mapping diagnostic.
    let fixture = staged_fixture(default_pipeline(), true);
    *fixture.metrics.rows.lock().expect("rows lock") = vec![serde_json::json!({})];
    let request = staged(&fixture, &[rows_plan(&fixture.declared)], TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&reply), "query_remote_answer_concept");
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn schema_kind_is_refused_before_anything_opens() {
    let fixture = staged_fixture(default_pipeline(), true);
    let request = staged(&fixture, &[count_plan(&fixture.declared)], TEST_NONCE);
    let mut wire: serde_json::Value =
        serde_json::from_slice(&request.encode().expect("bytes")).expect("json");
    wire["kind"] = serde_json::json!("schema");
    let body = to_canonical_json(&wire).expect("canonical bytes");
    let reply = call(&fixture.router, "POST", "/v3/staged", body).await;
    assert!(String::from_utf8_lossy(&reply).contains("query_remote_kind"));
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_replayed_request_never_executes_twice() {
    let fixture = staged_fixture(vouching_pipeline(), false);
    let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
    assert!(verify(&fixture, &request, &post(&fixture, &request).await).committed());
    // The spent nonce refuses re-execution; the first copy of these write
    // bytes may have committed, so the replay reads as unknown.
    let replay = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&replay), "commit_outcome_unknown");
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 1);

    // A replayed read is the replay refusal.
    let request = staged(
        &fixture,
        &[count_plan(&fixture.declared)],
        "server-route-nonce-000002",
    );
    assert!(verify(&fixture, &request, &post(&fixture, &request).await).committed());
    let replay = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&replay), "query_remote_replay");
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn concurrent_writes_from_one_caller_are_all_in_flight_at_once() {
    let fixture = staged_fixture(vouching_pipeline(), false);
    fixture.metrics.hold_commit.store(true, Ordering::SeqCst);
    let mut writes = tokio::task::JoinSet::new();
    let mut requests = Vec::new();
    for index in 0..8 {
        let request = staged(
            &fixture,
            &[insert_plan(&fixture.declared)],
            &format!("server-route-concurrent-{index:04}"),
        );
        let body = request.encode().expect("request bytes");
        let router = fixture.router.clone();
        writes.spawn(async move { (index, call(&router, "POST", "/v3/staged", body).await) });
        requests.push(request);
    }
    // Every write executed and waits at its commit: none was refused for
    // another being in flight.
    let metrics = Arc::clone(&fixture.metrics);
    eventually(|| metrics.query_executions.load(Ordering::SeqCst) == 8).await;
    fixture.metrics.release_commit.notify_waiters();
    while let Some(done) = writes.join_next().await {
        let (index, reply) = done.expect("write task");
        assert!(verify(&fixture, &requests[index], &reply).committed());
    }
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 8);
}

/// What one plan policy saw: index, capabilities, types and row count.
type SeenPlan = (usize, Vec<String>, Vec<String>, Option<usize>);
type SeenReferences = (usize, Vec<type_bridge_contract::query_remote::StagedResultRef>, Option<Vec<InputRow>>);
/// What one commit observer saw: kind, committed, code, certainty, provider
/// code.
type SeenCommit = (
    type_bridge_orm::session::staged::TransactionKind,
    bool,
    String,
    Option<SdkCommitFailureOutcome>,
    Option<String>,
);

/// A vouching policy recording plan and commit hooks; it refuses any plan
/// requiring `refuse`.
#[derive(Default)]
struct HookPolicy {
    refuse: Option<&'static str>,
    /// The commit observer never resolves.
    hang: bool,
    wants_rows: bool,
    plans: Mutex<Vec<SeenPlan>>,
    debug: Mutex<Vec<String>>,
    references: Mutex<Vec<SeenReferences>>,
    commits: Mutex<Vec<SeenCommit>>,
}

impl Interceptor for Arc<HookPolicy> {
    fn name(&self) -> &str {
        "hook-policy"
    }

    fn on_transport<'a>(
        &'a self,
        ctx: &'a mut RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        ctx.client_id = VOUCHED_CLIENT.to_owned();
        Box::pin(async { Ok(()) })
    }




    fn on_write_authority<'a>(
        &'a self,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<StagedWriteAuthority, InterceptError>> + Send + 'a>>
    {
        Box::pin(async { Ok(StagedWriteAuthority::Authenticated) })
    }

    fn wants_plan_rows(&self) -> bool {
        self.wants_rows
    }

    fn on_plan<'a>(
        &'a self,
        index: usize,
        plan: &'a PolicyPlan<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        self.plans.lock().expect("plans").push((
            index,
            plan.capabilities()
                .iter()
                .map(|cap| cap.to_string())
                .collect(),
            plan.types()
                .iter()
                .map(|ty| ty.label().to_string())
                .collect(),
            plan.rows().map(<[InputRow]>::len),
        ));
        self.debug.lock().expect("debug").push(format!("{plan:?}"));
        self.references.lock().expect("references").push((index, plan.result_refs().to_vec(), plan.rows().map(<[InputRow]>::to_vec)));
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

    fn on_commit<'a>(
        &'a self,
        outcome: &'a CommitOutcome<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        self.commits.lock().expect("commits").push((
            outcome.kind(),
            outcome.committed(),
            outcome.code().to_owned(),
            outcome.certainty(),
            outcome.failure().and_then(|f| f.code()).map(str::to_owned),
        ));
        if self.hang {
            return Box::pin(std::future::pending());
        }
        // Observer errors are logged only; they never change the reply.
        Box::pin(async {
            Err(InterceptError::Internal(
                "observer failure is ignored".into(),
            ))
        })
    }
}

fn hook_pipeline(policies: &[&Arc<HookPolicy>]) -> QueryPipeline {
    policies
        .iter()
        .fold(
            PipelineBuilder::new().with_default_database("server-staged-route"),
            |builder, policy| builder.with_interceptor(Arc::clone(policy)),
        )
        .build()
        .expect("query pipeline")
}

fn delete_plan(declared: &DeclaredSchema) -> QueryPlan {
    let binding = BindingId::new(0).expect("binding");
    let pattern = QueryPattern::Isa {
        binding,
        include_subtypes: false,
        type_id: person(),
    };
    let pipeline = vec![
        Stage::Match {
            patterns: vec![pattern.into()],
        },
        Stage::Delete {
            items: vec![DeleteItem::Thing { binding }],
        },
    ];
    let operation = Operation::Write {
        returns: WriteReturns::Matched,
    };
    QueryPlan::new(spec(operation, pipeline, vec![]), declared).expect("delete plan")
}

/// An insert whose name is an input column, staged with one bound row.
fn insert_input_entry(declared: &DeclaredSchema) -> StagedPlan {
    let name = AttributeId::new("transport-name").expect("attribute");
    let column = InputColumnId::new(0);
    let thing = InsertThing {
        binding: BindingId::new(0).expect("binding"),
        type_id: person(),
        fields: vec![(
            OwnsFactId::new(person(), name).expect("owns"),
            QueryOperand::Input { column },
        )],
        players: vec![],
    };
    let mut spec = spec(
        Operation::Write {
            returns: WriteReturns::Matched,
        },
        vec![Stage::Insert {
            things: vec![thing],
        }],
        vec![],
    );
    spec.inputs = vec![InputColumn::new(
        column,
        QueryVariable::new("name").expect("variable"),
        ValueTypeTag::String,
        false,
    )];
    let plan = QueryPlan::new(spec, declared).expect("input insert plan");
    let row = InputRow::new(vec![Some(CanonicalValue::String(
        CanonicalString::new("grace").expect("text"),
    ))]);
    StagedPlan::new(&plan, vec![row], declared).expect("entry")
}

#[tokio::test]
async fn plan_policy_refuses_a_staged_delete_before_reservation_or_io() {
    let policy = Arc::new(HookPolicy {
        refuse: Some("query.write.delete"),
        ..HookPolicy::default()
    });
    let fixture = staged_fixture(hook_pipeline(&[&policy]), false);
    let plans = [
        insert_plan(&fixture.declared),
        delete_plan(&fixture.declared),
        count_plan(&fixture.declared),
    ];
    let request = staged(&fixture, &plans, TEST_NONCE);
    let reply = post(&fixture, &request).await;
    let verified = verify(&fixture, &request, &reply);
    assert!(!verified.committed());
    assert_eq!(failure_code(&verified), "query_remote_policy_rejected");
    // The refused plan stops the stack: the count plan is never consulted.
    let seen = policy.plans.lock().expect("plans").clone();
    assert_eq!(seen.iter().map(|plan| plan.0).collect::<Vec<_>>(), [0, 1]);
    assert!(seen[1].1.contains(&"query.write.delete".to_owned()));
    // Refused before provider I/O, staging or commit: nothing ran,
    // so the commit observer has nothing to observe.
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 0);
    assert!(policy.commits.lock().expect("commits").is_empty());

    // Nothing was reserved: a retry is re-authorized, never replayed ...
    let retried = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&retried), "query_remote_policy_rejected");
    assert_eq!(policy.plans.lock().expect("plans").len(), 4);
    // ... and the same key and nonce still admit a different request.
    let admitted = staged(&fixture, &plans[..1], TEST_NONCE);
    assert!(verify(&fixture, &admitted, &post(&fixture, &admitted).await).committed());
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 1);
    // The admitted commit ran provider I/O without exporting the schema.
    assert!(fixture.metrics.transaction_opens.load(Ordering::SeqCst) > 0);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn plan_policy_sees_capabilities_and_types_but_rows_only_on_request() {
    let blind = Arc::new(HookPolicy::default());
    let sighted = Arc::new(HookPolicy {
        refuse: Some("query.write.insert"),
        wants_rows: true,
        ..HookPolicy::default()
    });
    let fixture = staged_fixture(hook_pipeline(&[&blind, &sighted]), false);
    let spec = StagedRequestSpec {
        nonce: TEST_NONCE.into(),
        kind: None,
        limits: StagedLimits::default(),
        plans: vec![insert_input_entry(&fixture.declared)],
        prepared_at_unix_ms: now_ms(),
    };
    let request =
        StagedRequest::new(spec, &fixture.declared, &fixture.advertisement).expect("request");
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&reply), "query_remote_policy_rejected");
    let (index, capabilities, types, rows) = blind.plans.lock().expect("plans")[0].clone();
    assert_eq!(index, 0);
    assert!(capabilities.contains(&"query.write.insert".to_owned()));
    assert_eq!(types, ["transport-person"]);
    assert_eq!(rows, None);
    assert_eq!(sighted.plans.lock().expect("plans")[0].3, Some(1));
    // Debug output stays value-free even for the policy that sees rows.
    for policy in [&blind, &sighted] {
        let debug = policy.debug.lock().expect("debug")[0].clone();
        assert!(debug.contains("rows: Some(1)"), "{debug}");
        assert!(debug.contains("query.write.insert"), "{debug}");
        assert!(!debug.contains("grace"), "{debug}");
    }
}

#[tokio::test]
async fn commit_observer_sees_commits_and_stc2_conflicts() {
    let policy = Arc::new(HookPolicy::default());
    let fixture = staged_fixture(hook_pipeline(&[&policy]), false);
    let plans = [insert_plan(&fixture.declared)];
    let request = staged(&fixture, &plans, TEST_NONCE);
    // The observer's own error never changes the committed reply.
    assert!(verify(&fixture, &request, &post(&fixture, &request).await).committed());
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 1);

    fixture.metrics.fail_commit.store(true, Ordering::SeqCst);
    let request = staged(&fixture, &plans, "server-route-nonce-000002");
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), "commit_definitely_aborted");
    // A successfully closed read reports as committed under its own kind.
    fixture.metrics.fail_commit.store(false, Ordering::SeqCst);
    let read = staged(
        &fixture,
        &[count_plan(&fixture.declared)],
        "server-route-nonce-000003",
    );
    assert!(verify(&fixture, &read, &post(&fixture, &read).await).committed());
    let commits = policy.commits.lock().expect("commits").clone();
    assert_eq!(
        commits,
        [
            (type_bridge_orm::session::staged::TransactionKind::Write, true, "ok".to_owned(), None, None),
            (
                type_bridge_orm::session::staged::TransactionKind::Write,
                false,
                "commit_definitely_aborted".to_owned(),
                Some(SdkCommitFailureOutcome::DefinitelyAborted),
                Some("STC2".to_owned()),
            ),
            (type_bridge_orm::session::staged::TransactionKind::Read, true, "ok".to_owned(), None, None),
        ]
    );
}

/// A request at `prepared_at` with `limits`, outside the default helper.
fn staged_with(
    fixture: &StagedFixture,
    plans: &[QueryPlan],
    nonce: &str,
    limits: StagedLimits,
    prepared_at_unix_ms: u64,
) -> StagedRequest {
    let spec = StagedRequestSpec {
        nonce: nonce.into(),
        kind: None,
        limits,
        plans: plans
            .iter()
            .map(|plan| StagedPlan::new(plan, vec![], &fixture.declared).expect("entry"))
            .collect(),
        prepared_at_unix_ms,
    };
    StagedRequest::new(spec, &fixture.declared, &fixture.advertisement).expect("request")
}

fn ceilings(max_items: u64, max_bytes: u64) -> AnswerLimits {
    let mut ceilings = AnswerLimits::default();
    ceilings.answer.max_items = max_items;
    ceilings.answer.max_bytes = max_bytes;
    ceilings
}

#[tokio::test]
async fn staged_reads_enforce_the_advertised_answer_ceilings() {
    let fixture = configured_staged_fixture(default_pipeline(), false, None, ceilings(2, 1 << 20));
    let row = serde_json::json!({"person": {"kind": "entity", "type": "transport-person", "iid": "0x1e"}});
    *fixture.metrics.rows.lock().expect("rows lock") = vec![row; 3];
    // The request allows far more items than the server's ceiling.
    let request = staged(&fixture, &[rows_plan(&fixture.declared)], TEST_NONCE);
    assert!(request.limits().max_items > 2);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(!reply.committed());
    assert_eq!(failure_code(&reply), type_bridge_contract::execution_limits::PROCESSED_ITEM_LIMIT);

    // The request's own tighter budget binds below the ceiling too.
    let fixture = staged_fixture(default_pipeline(), false);
    *fixture.metrics.rows.lock().expect("rows lock") = vec![serde_json::json!({}); 3];
    let limits = StagedLimits {
        max_items: 2,
        ..StagedLimits::default()
    };
    let plans = [rows_plan(&fixture.declared)];
    let request = staged_with(&fixture, &plans, TEST_NONCE, limits, now_ms());
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(failure_code(&reply), type_bridge_contract::execution_limits::PROCESSED_ITEM_LIMIT);
}

/// Poll `done` until it holds, failing after five seconds.
async fn eventually(mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition never held");
}

#[tokio::test]
async fn client_disconnect_mid_commit_still_commits_and_observes_the_outcome() {
    let policy = Arc::new(HookPolicy::default());
    let fixture = staged_fixture(hook_pipeline(&[&policy]), false);
    let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
    let body = request.encode().expect("request bytes");
    fixture.metrics.hold_commit.store(true, Ordering::SeqCst);
    let router = fixture.router.clone();
    let handler = tokio::spawn(async move { call(&router, "POST", "/v3/staged", body).await });
    let metrics = Arc::clone(&fixture.metrics);
    eventually(|| metrics.query_executions.load(Ordering::SeqCst) == 1).await;

    // The commit is in flight and the client goes away.
    handler.abort();
    assert!(handler.await.is_err_and(|error| error.is_cancelled()));
    fixture.metrics.release_commit.notify_one();
    eventually(|| policy.commits.lock().expect("commits").len() == 1).await;
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 1);
    let commits = policy.commits.lock().expect("commits").clone();
    assert_eq!(
        commits,
        [(type_bridge_orm::session::staged::TransactionKind::Write, true, "ok".to_owned(), None, None)]
    );
}

#[tokio::test]
async fn hanging_commit_observer_times_out_without_blocking_the_reply() {
    let policy = Arc::new(HookPolicy {
        hang: true,
        ..HookPolicy::default()
    });
    let fixture = staged_fixture(hook_pipeline(&[&policy]), false);
    let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
    let reply = tokio::time::timeout(Duration::from_secs(5), post(&fixture, &request))
        .await
        .expect("the reply does not wait for the observer");
    assert!(verify(&fixture, &request, &reply).committed());
    assert_eq!(policy.commits.lock().expect("commits").len(), 1);
}

#[tokio::test]
async fn malformed_staged_requests_are_refused_before_anything_opens() {
    let fixture = staged_fixture(default_pipeline(), false);
    // An expired request.
    let plans = [count_plan(&fixture.declared)];
    let stale = staged_with(
        &fixture,
        &plans,
        TEST_NONCE,
        StagedLimits::default(),
        now_ms() - 10 * 60 * 1_000,
    );
    let reply = verify(&fixture, &stale, &post(&fixture, &stale).await);
    assert_eq!(failure_code(&reply), "query_remote_expired");

    // A body over the transport limit, refused before it decodes.
    let oversized = vec![b' '; fixture.query.body_limit_bytes() + 1];
    let reply = call(&fixture.router, "POST", "/v3/staged", oversized).await;
    assert_eq!(
        unbound_code(&fixture, &reply),
        type_bridge_contract::execution_limits::REQUEST_BYTE_LIMIT
    );
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
}

/// The SDK seam offline: a core `Transaction` over the in-process route.
/// `garble_first` corrupts the first reply after the server handled it.
fn sdk_transaction(
    fixture: &StagedFixture,
    garble_first: bool,
) -> (
    type_bridge_orm::session::staged::Transaction,
    Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
) {
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&sent);
    let router = fixture.router.clone();
    let garble = Arc::new(std::sync::atomic::AtomicBool::new(garble_first));
    let exchange: type_bridge_orm::session::StagedExchangeFn = Arc::new(move |bytes: Vec<u8>| {
        let router = router.clone();
        let log = Arc::clone(&log);
        let garble = Arc::clone(&garble);
        Box::pin(async move {
            log.lock().unwrap().push(bytes.clone());
            let reply = call(&router, "POST", "/v3/staged", bytes).await;
            Ok(if garble.swap(false, Ordering::SeqCst) {
                b"{}".to_vec()
            } else {
                reply
            })
        })
    });
    let tx = type_bridge_orm::session::staged::Transaction::over_proxy(
        fixture.declared.clone(),
        &fixture.advertisement.encode().unwrap(),
        exchange,
        type_bridge_orm::session::staged::TransactionOptions::default(),
    )
    .expect("proxy transaction");
    (tx, sent)
}

#[tokio::test]
async fn sdk_proxy_commit_resolves_answers_with_a_fresh_nonce_per_commit() {
    use type_bridge_orm::session::staged::PlanAnswer;
    let fixture = staged_fixture(vouching_pipeline(), false);
    let (mut tx, sent) = sdk_transaction(&fixture, false);
    let inserted = tx.stage_plan(&insert_plan(&fixture.declared)).unwrap();
    let counted = tx.stage_plan(&count_plan(&fixture.declared)).unwrap();
    assert!(inserted.get().is_err(), "nothing resolves before commit");
    tx.commit().await.expect("commit");
    assert_eq!(*inserted.get().unwrap(), PlanAnswer::Matched(1));
    assert_eq!(*counted.get().unwrap(), PlanAnswer::Count(0));
    tx.stage_plan(&insert_plan(&fixture.declared)).unwrap();
    tx.commit().await.expect("second commit");
    let sent = sent.lock().unwrap().clone();
    let nonce =
        |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap()["nonce"].clone();
    assert_eq!(sent.len(), 2);
    assert_ne!(nonce(&sent[0]), nonce(&sent[1]));
    // Raw TypeQL does not stage on a proxy transaction.
    assert!(
        tx.stage(type_bridge_orm::session::staged::StagedQuery::new(
            "match $x isa person;",
            false
        ))
        .is_err()
    );
}

#[tokio::test]
async fn sdk_unverifiable_reply_is_an_unknown_outcome() {
    let fixture = staged_fixture(vouching_pipeline(), false);
    let (mut tx, sent) = sdk_transaction(&fixture, true);
    let inserted = tx.stage_plan(&insert_plan(&fixture.declared)).unwrap();
    let error = tx.commit().await.expect_err("garbled reply");
    assert_eq!(error.diagnostic().code().as_str(), "commit_outcome_unknown");
    assert!(inserted.get().is_err());
    // The write did commit; only the caller's own read can tell.
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 1);
    assert_eq!(sent.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn sdk_refused_write_keeps_its_code_and_applied_nothing() {
    use type_bridge_orm::session::staged::PendingError;
    let fixture = staged_fixture(default_pipeline(), false);
    let (mut tx, sent) = sdk_transaction(&fixture, false);
    let inserted = tx.stage_plan(&insert_plan(&fixture.declared)).unwrap();
    let error = tx.commit().await.expect_err("refused");
    // A signed refusal other than an unknown outcome applied nothing.
    assert_eq!(
        error.error.commit_failure_certainty(),
        Some(type_bridge_orm::error::CommitFailureCertainty::DefinitelyAborted)
    );
    assert_eq!(
        error.diagnostic().code().as_str(),
        STAGED_WRITE_NOT_AUTHORIZED
    );
    let Err(PendingError::Refused { diagnostic, .. }) = inserted.get() else {
        panic!("the handle keeps the refusal");
    };
    assert_eq!(diagnostic.code().as_str(), STAGED_WRITE_NOT_AUTHORIZED);
    // The transaction stays usable: an empty commit is a no-op.
    tx.commit().await.expect("empty commit");
    assert_eq!(sent.lock().unwrap().len(), 1);
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn sdk_cancelled_commit_leaves_its_answers_unknown() {
    let fixture = staged_fixture(vouching_pipeline(), false);
    fixture.metrics.hold_commit.store(true, Ordering::SeqCst);
    let (mut tx, _sent) = sdk_transaction(&fixture, false);
    let inserted = tx.stage_plan(&insert_plan(&fixture.declared)).unwrap();
    let cancelled = tokio::time::timeout(Duration::from_millis(200), tx.commit()).await;
    assert!(cancelled.is_err(), "the commit is cancelled mid-send");
    let Err(error) = inserted.get() else {
        panic!("a cancelled commit resolves nothing");
    };
    assert_eq!(
        error.diagnostic().expect("unknown outcome").code().as_str(),
        "commit_outcome_unknown"
    );

    // The server still commits the detached request.
    fixture.metrics.release_commit.notify_one();
    let metrics = Arc::clone(&fixture.metrics);
    eventually(|| metrics.commits.load(Ordering::SeqCst) == 1).await;
}

#[test]
fn sdk_staged_advertisement_must_match_the_connection_signer() {
    use type_bridge_orm::{AnswerTransport, ProxyQueryConnection, QueryExecutionResourceLimits};
    let fixture = staged_fixture(vouching_pipeline(), false);
    let other = staged_fixture(vouching_pipeline(), false);
    let connection = || {
        let authority = type_bridge_orm::plan_authority::QueryAuthority::from_declared_bytes(
            &type_bridge_contract::schema::encode_declared_schema(&fixture.declared).unwrap(),
            "sdk-scope",
            "typedb-3.13.6/v1",
        )
        .expect("authority");
        ProxyQueryConnection::with_exchange(
            fixture.query.advertisement.encode().unwrap(),
            Arc::new(authority),
            QueryExecutionResourceLimits::default_for(AnswerTransport::Proxy),
        )
        .expect("connection")
    };
    let foreign = other.advertisement.encode().unwrap();
    assert_ne!(
        fixture.advertisement.reply_key(),
        other.advertisement.reply_key(),
        "fixtures sign with distinct keys"
    );
    let refused = connection()
        .with_staged_advertisement(foreign.clone())
        .expect_err("a foreign signer is refused");
    assert_eq!(
        refused.code().as_str(),
        "query_remote_advertisement_mismatch"
    );

    let exchange: type_bridge_orm::session::StagedExchangeFn =
        Arc::new(|_| Box::pin(async { Ok(Vec::new()) }));
    let pinned = connection()
        .with_staged_advertisement(fixture.advertisement.encode().unwrap())
        .expect("the connection's own signer is accepted");
    assert!(pinned.staged_advertisement().is_some());
    let refused = pinned
        .staged_transaction_with_exchange(
            &foreign,
            exchange,
            type_bridge_orm::session::staged::TransactionOptions::default(),
        )
        .expect_err("a fetched foreign advertisement is refused");
    assert_eq!(
        refused.code().as_str(),
        "query_remote_advertisement_mismatch"
    );
}

fn fetch_plan(declared: &DeclaredSchema) -> QueryPlan {
    use type_bridge_contract::query_plan::ThingDocument;
    QueryPlan::new(
        spec(
            Operation::Rows,
            vec![
                Stage::Match {
                    patterns: vec![
                        QueryPattern::Isa {
                            binding: BindingId::new(0).unwrap(),
                            include_subtypes: false,
                            type_id: person(),
                        }
                        .into(),
                    ],
                },
                Stage::Fetch(ThingDocument::new(BindingId::new(0).unwrap(), vec![])),
            ],
            vec![],
        ),
        declared,
    )
    .unwrap()
}

#[tokio::test]
async fn staged_fetch_documents_are_validated_and_metered_before_signing() {
    let document = serde_json::json!({"_iid":"0x01", "_type":"transport-person", "attributes":{"transport-name":"Ada"}});
    for (max_items, max_bytes, expected) in [
        (10, 4096, None),
        (0, 4096, Some(type_bridge_contract::execution_limits::PROCESSED_ITEM_LIMIT)),
        (10, 1, Some(type_bridge_contract::execution_limits::RESPONSE_BYTE_LIMIT)),
    ] {
        let fixture = configured_staged_fixture(
            default_pipeline(),
            false,
            None,
            AnswerLimits {
                answer: BoundedAnswerLimits {
                    max_items,
                    max_bytes,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        fixture.metrics.documents.store(true, Ordering::SeqCst);
        *fixture.metrics.rows.lock().unwrap() = vec![document.clone()];
        let plan = fetch_plan(&fixture.declared);
        let request = staged(&fixture, &[plan], TEST_NONCE);
        let reply = verify(&fixture, &request, &post(&fixture, &request).await);
        match expected {
            Some(code) => assert_eq!(failure_code(&reply), code),
            None => {
                assert!(reply.committed());
                assert!(
                    matches!(&reply.answers()[0], StagedAnswer::Documents { documents } if documents.len() == 1)
                );
            }
        }
    }
}

/// Records the order in which the staged hooks run.
#[derive(Default)]
struct OrderPolicy {
    events: Mutex<Vec<String>>,
}

impl Interceptor for Arc<OrderPolicy> {
    fn name(&self) -> &str {
        "order-policy"
    }

    fn on_transport<'a>(
        &'a self,
        ctx: &'a mut RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        ctx.client_id = VOUCHED_CLIENT.to_owned();
        self.events.lock().expect("events").push("transport".to_owned());
        Box::pin(async { Ok(()) })
    }




    fn on_write_authority<'a>(
        &'a self,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<StagedWriteAuthority, InterceptError>> + Send + 'a>>
    {
        self.events.lock().expect("events").push("authority".to_owned());
        Box::pin(async { Ok(StagedWriteAuthority::Authenticated) })
    }

    fn on_plan<'a>(
        &'a self,
        index: usize,
        _plan: &'a PolicyPlan<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        self.events.lock().expect("events").push(format!("plan:{index}"));
        Box::pin(async { Ok(()) })
    }

    fn on_commit<'a>(
        &'a self,
        outcome: &'a CommitOutcome<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        self.events
            .lock()
            .expect("events")
            .push(format!("commit:{}", outcome.committed()));
        Box::pin(async { Ok(()) })
    }

    fn on_response<'a>(
        &'a self,
        outcome: &'a PolicyOutcome<'a>,
        _ctx: &'a RequestContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), InterceptError>> + Send + 'a>> {
        self.events
            .lock()
            .expect("events")
            .push(format!("response:{}", outcome.code()));
        Box::pin(async { Ok(()) })
    }
}

fn order_pipeline(policy: &Arc<OrderPolicy>) -> QueryPipeline {
    PipelineBuilder::new()
        .with_default_database("server-staged-route")
        .with_interceptor(Arc::clone(policy))
        .build()
        .expect("query pipeline")
}

#[tokio::test]
async fn library_entry_runs_the_hooks_in_order_and_commits() {
    let policy = Arc::new(OrderPolicy::default());
    let fixture = staged_fixture(order_pipeline(&policy), false);
    let plans = [
        insert_plan(&fixture.declared),
        insert_plan(&fixture.declared),
        count_plan(&fixture.declared),
    ];
    let request = staged(&fixture, &plans, TEST_NONCE);
    let outcome = direct(&fixture, &request).await;
    assert_eq!(outcome.kind, StagedOutcomeKind::Committed);
    assert_eq!(outcome.code, "ok");
    let verified = verify(&fixture, &request, &outcome.reply);
    assert!(verified.committed());
    assert_eq!(verified.answers().len(), 3);
    assert_eq!(
        policy.events.lock().expect("events").clone(),
        [
            "transport",
            "authority",
            "plan:0",
            "plan:1",
            "plan:2",
            "commit:true",
            "response:ok"
        ]
    );
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn library_entry_refuses_before_reservation_or_io() {
    let policy = Arc::new(HookPolicy {
        refuse: Some("query.write.delete"),
        ..HookPolicy::default()
    });
    let fixture = staged_fixture(hook_pipeline(&[&policy]), false);
    let plans = [
        insert_plan(&fixture.declared),
        delete_plan(&fixture.declared),
        count_plan(&fixture.declared),
    ];
    let request = staged(&fixture, &plans, TEST_NONCE);
    let outcome = direct(&fixture, &request).await;
    assert_eq!(outcome.kind, StagedOutcomeKind::Failed);
    assert_eq!(outcome.code, "query_remote_policy_rejected");
    let verified = verify(&fixture, &request, &outcome.reply);
    assert_eq!(failure_code(&verified), "query_remote_policy_rejected");
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 0);
    assert!(policy.commits.lock().expect("commits").is_empty());
    // Nothing was reserved: the same nonce still admits an allowed request.
    let admitted = staged(&fixture, &plans[..1], TEST_NONCE);
    assert_eq!(
        direct(&fixture, &admitted).await.kind,
        StagedOutcomeKind::Committed
    );
}

#[tokio::test]
async fn library_entry_reports_a_replayed_write_as_unknown() {
    let fixture = staged_fixture(vouching_pipeline(), false);
    let request = staged(&fixture, &[insert_plan(&fixture.declared)], TEST_NONCE);
    assert_eq!(
        direct(&fixture, &request).await.kind,
        StagedOutcomeKind::Committed
    );
    let replay = direct(&fixture, &request).await;
    assert_eq!(replay.kind, StagedOutcomeKind::Unknown);
    assert_eq!(replay.code, "commit_outcome_unknown");
    assert_eq!(
        failure_code(&verify(&fixture, &request, &replay.reply)),
        "commit_outcome_unknown"
    );
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn library_entry_and_router_answer_the_same_request_alike() {
    let fixture = staged_fixture(vouching_pipeline(), false);
    let plans = [
        insert_returning(
            &fixture.declared,
            WriteReturns::Rows,
            vec![BindingId::new(0).expect("binding")],
        ),
        count_plan(&fixture.declared),
    ];
    let through_router = staged(&fixture, &plans, TEST_NONCE);
    let routed = verify(&fixture, &through_router, &post(&fixture, &through_router).await);
    let through_entry = staged(&fixture, &plans, "server-route-nonce-000002");
    let outcome = direct(&fixture, &through_entry).await;
    let entered = verify(&fixture, &through_entry, &outcome.reply);
    assert!(routed.committed() && entered.committed());
    assert_eq!(routed.answers(), entered.answers());
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 2);
}


#[tokio::test]
async fn staged_io_traces_use_nonce_without_payload_fingerprints() {
    use tracing::instrument::WithSubscriber;
    let records = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&records);
    let dispatch = type_bridge_orm::debug::dispatch(Arc::new(move |event| captured.lock().unwrap().push(event.clone())));
    let fixture = staged_fixture(vouching_pipeline(), false);
    let read = staged(&fixture, &[count_plan(&fixture.declared)], TEST_NONCE);
    let outcome = direct(&fixture, &read).with_subscriber(dispatch.clone()).await;
    assert_eq!(outcome.kind, StagedOutcomeKind::Committed);
    let nonce = "server-trace-given-000001";
    let request = StagedRequest::new(StagedRequestSpec {
        nonce: nonce.into(), kind: None, limits: StagedLimits::default(),
        plans: vec![insert_input_entry(&fixture.declared)], prepared_at_unix_ms: now_ms(),
    }, &fixture.declared, &fixture.advertisement).unwrap();
    // The mock refuses given transport, but the accepted payload must still stay private.
    let _ = direct(&fixture, &request).with_subscriber(dispatch).await;
    let records = records.lock().unwrap();
    assert!(records.iter().any(|record| record.name == "type_bridge.io.request" && record.fields.get("nonce") == Some(&serde_json::json!(nonce))));
    assert!(records.iter().all(|record| !record.fields.contains_key("request_fingerprint")));
    assert!(records.iter().filter(|record| record.name == "type_bridge.io.request").all(|record| !record.fields.contains_key("fingerprint")));
    let encoded = serde_json::to_string(&*records).unwrap();
    assert!(!encoded.contains(&request.fingerprint().unwrap().digest().to_hex()));
    assert!(!encoded.contains(&read.fingerprint().unwrap().digest().to_hex()));
    assert!(records.iter().any(|record| record.name == "type_bridge.io.reply" && record.fields.contains_key("bytes_out")));
}

#[tokio::test]
async fn staged_router_preserves_health_and_names_removed_routes() {
    let fixture = staged_fixture(default_pipeline(), false);
    let health = call(&fixture.router, "GET", "/health", Vec::new()).await;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&health).unwrap(),
        serde_json::json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
            "typedb_connected": true,
        }),
    );
    for path in ["/query", "/query/raw", "/query/validate", "/schema", "/v2/query", "/v2/capabilities", "/v2/unknown"] {
        for method in ["GET", "POST"] {
            let response = fixture.router.clone().oneshot(Request::builder()
                .method(method).uri(path).body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
            assert_eq!(response.into_body().collect().await.unwrap().to_bytes().as_ref(), br#"{"error":"route_removed","use":"/v3/staged"}"#);
        }
    }
}

#[cfg(feature = "typedb")]
mod raw_tests {
    use super::*;
    use crate::transport::raw::RawQueryExecutor;
    use type_bridge_orm::session::staged::TransactionKind;
    use type_bridge_typedb_runtime::raw::RawQueryError;

    #[derive(Default)]
    struct RawHost {
        queries: Mutex<Vec<(String, TransactionKind)>>,
        commits: Mutex<Vec<TransactionKind>>,
        refuse: bool,
        unvouched: bool,
        transport_refuse: bool,
        drop_commit_reply: bool,
        oversized_answer: bool,
        precommit_refusal: Option<&'static str>,
        durable_writes: AtomicUsize,
        raw_authorizations: AtomicUsize,
        gate: Option<Arc<tokio::sync::Semaphore>>,
    }
    impl RawQueryExecutor for Arc<RawHost> {
        fn execute<'a>(&'a self, _database: &'a str, query: &'a str, kind: TransactionKind, options: type_bridge_typedb_runtime::raw::RawExecutionOptions)
            -> Pin<Box<dyn Future<Output=Result<Vec<u8>,RawQueryError>> + Send + 'a>> {
            assert!(options.deadline.is_some());
            assert_eq!(options.max_answer_bytes, Some(type_bridge_contract::limits::MAX_REMOTE_ENVELOPE_BYTES));
            self.queries.lock().unwrap().push((query.to_owned(),kind));
            Box::pin(async move {
                if let Some(gate) = &self.gate { gate.acquire().await.unwrap().forget(); }
                if let Some(code) = self.precommit_refusal {
                    return Err(RawQueryError { details: None, code: code.into(), message: "host bound refused before commit".into(), status: if code == type_bridge_contract::execution_limits::RESPONSE_BYTE_LIMIT { 413 } else { 504 }, commit_outcome: None });
                }
                if self.oversized_answer { return Ok(vec![b' '; type_bridge_contract::limits::MAX_REMOTE_ENVELOPE_BYTES + 1]); }
                if self.drop_commit_reply {
                    self.durable_writes.fetch_add(1, Ordering::SeqCst);
                    return Err(RawQueryError { details: None, code: "CONNECTION_CLOSED".into(), message: "commit connection dropped".into(), status: 503, commit_outcome: Some(type_bridge_typedb_runtime::CommitFailureCertainty::Unknown) });
                }
                Ok(br#"{ "queryType": "write", "answerType": "ok", "answers": null, "query": null, "warning": null }"#.to_vec()) })
        }
    }
    impl Interceptor for Arc<RawHost> {
        fn name(&self) -> &str { "raw-host" }
        fn on_transport<'a>(&'a self, ctx: &'a mut RequestContext)
            -> Pin<Box<dyn Future<Output=Result<(),InterceptError>> + Send + 'a>> {
            assert_eq!(ctx.metadata["query_format"], "raw-typeql");
            Box::pin(async move { if self.transport_refuse { Err(InterceptError::Refused { code: "transport_refused" }) } else { Ok(()) } })
        }
        fn on_write_authority<'a>(&'a self, _ctx: &'a RequestContext)
            -> Pin<Box<dyn Future<Output=Result<StagedWriteAuthority,InterceptError>> + Send + 'a>> {
            Box::pin(async move { Ok(if self.unvouched { StagedWriteAuthority::Abstain } else { StagedWriteAuthority::Authenticated }) })
        }
        fn on_raw<'a>(&'a self, _query: &'a str, _kind: TransactionKind, _ctx: &'a mut RequestContext)
            -> Pin<Box<dyn Future<Output=Result<(),InterceptError>> + Send + 'a>> {
            self.raw_authorizations.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { if self.refuse { Err(InterceptError::Refused { code:"host_raw_refused" }) } else { Ok(()) } })
        }
        fn on_commit<'a>(&'a self, outcome: &'a CommitOutcome<'a>, _ctx: &'a RequestContext)
            -> Pin<Box<dyn Future<Output=Result<(),InterceptError>> + Send + 'a>> {
            if self.drop_commit_reply {
                assert!(!outcome.committed());
                assert_eq!(outcome.certainty(), Some(type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome::Unknown));
                assert_eq!(outcome.code(), "commit_outcome_unknown");
            } else { assert!(outcome.committed()); }
            self.commits.lock().unwrap().push(outcome.kind());
            Box::pin(async { Ok(()) })
        }
    }
    fn fixture(host: Arc<RawHost>, audit: Option<crate::interceptor::audit_log::AuditLogInterceptor>) -> StagedFixture {
        fixture_with_query(host, audit, |query| query)
    }
    fn fixture_with_query(host: Arc<RawHost>, audit: Option<crate::interceptor::audit_log::AuditLogInterceptor>, configure: impl FnOnce(StagedQueryState) -> StagedQueryState) -> StagedFixture {
        let authority = authority_fixture(false);
        let declared = authority.declared.clone();
        let metrics = Arc::new(BackendMetrics::default());
        let database = Database::with_backend(Box::new(CountingBackend::new(Arc::clone(&metrics))),"raw-host");
        let query = Arc::new(configure(StagedQueryState::new_query_only(CapabilitySet::new(),AnswerLimits::default(),database,authority.declared,authority.delta_context,authority.managed).unwrap().with_raw_executor(Arc::clone(&host))));
        let mut pipeline = PipelineBuilder::new();
        if let Some(audit) = audit { pipeline = pipeline.with_interceptor(audit); }
        let pipeline = Arc::new(pipeline.with_interceptor(host).build().unwrap());
        let executor = Arc::new(StagedExecutor::new(Arc::clone(&pipeline),Arc::clone(&query)));
        let advertisement = executor.advertisement().clone();
        StagedFixture { advertisement,declared,metrics,query,router:create_router(pipeline,Arc::clone(&executor.query)),executor }
    }
    fn request(query: &str, kind: &str, nonce: &str) -> serde_json::Value {
        serde_json::json!({"query":query,"kind":kind,"nonce":nonce,"expires_at_unix_ms":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64+30_000})
    }
    async fn raw(fixture: &StagedFixture, body: serde_json::Value) -> (StatusCode,Vec<u8>) {
        let response = fixture.router.clone().oneshot(Request::builder().method("POST").uri("/v3/raw").header("content-type","application/json").body(Body::from(body.to_string())).unwrap()).await.unwrap();
        (response.status(),response.into_body().collect().await.unwrap().to_bytes().to_vec())
    }
    #[test]
    fn raw_and_staged_execution_deadline_overflow_is_unbounded() {
        let fixture = fixture_with_query(Arc::new(RawHost::default()), None, |query| query.with_execution_timeout(Duration::MAX));
        let received = Instant::now();
        assert_eq!(fixture.query.execution_deadline(received), None);
        assert!(fixture.query.admission_deadline(received, None) > received);
    }

    #[tokio::test]
    async fn unbounded_execution_keeps_trickled_transport_bodies_finite() {
        let host = Arc::new(RawHost::default());
        let fixture = fixture_with_query(Arc::clone(&host), None, |query| {
            query.with_execution_timeout(None).with_admission_window(Duration::from_millis(30)).unwrap()
        });
        for path in ["/v3/staged", "/v3/raw"] {
            let stream = futures::stream::unfold((), |()| async {
                tokio::time::sleep(Duration::from_millis(5)).await;
                Some((Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b" ")), ()))
            });
            let request = Request::builder().method("POST").uri(path).body(Body::from_stream(stream)).unwrap();
            let router = if path == "/v3/staged" {
                create_router(Arc::new(default_pipeline()), Arc::clone(&fixture.query))
            } else { fixture.router.clone() };
            let response = tokio::time::timeout(Duration::from_secs(2), router.oneshot(request)).await.expect("admission must end despite trickled bytes").unwrap();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            if path == "/v3/staged" {
                assert_eq!(unbound_code(&fixture, &bytes), "transaction_deadline_exceeded");
            } else {
                let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(value["error"], "transaction_deadline_exceeded");
            }
            assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
        }
        assert!(host.queries.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn unbounded_execution_keeps_a_held_preflight_slot_finite() {
        let host = Arc::new(RawHost::default());
        let fixture = fixture_with_query(host, None, |query| {
            query.with_execution_timeout(None).with_admission_window(Duration::from_millis(10)).unwrap()
        });
        // Use the same bounded acquisition as the route without starving other parallel route tests.
        let slots = crate::transport::staged_state::new_staged_preflight_slots();
        let held = Arc::clone(&slots).acquire_many_owned(4).await.unwrap();
        let admission = fixture.query.admission_deadline(Instant::now(), None);
        let result = crate::transport::staged_state::await_before_deadline(admission, slots.acquire_owned()).await;
        assert!(result.is_none());
        assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
        drop(held);
    }

    #[tokio::test]
    async fn raw_is_disabled_without_collecting_or_dispatching_the_body() {
        let fixture = staged_fixture(default_pipeline(),false);
        assert!(!fixture.advertisement.capabilities().iter().any(|cap|cap.as_str()=="query.remote.raw"));
        assert_eq!(raw(&fixture,serde_json::Value::Null).await,(StatusCode::FORBIDDEN,br#"{"error":"raw_disabled"}"#.to_vec()));
        assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst),0);
    }
    #[tokio::test]
    async fn raw_preserves_query_and_answer_bytes_audits_text_and_observes_commits() {
        let host = Arc::new(RawHost::default());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("raw.jsonl");
        let audit = crate::interceptor::audit_log::AuditLogInterceptor::new(&crate::config::AuditLogConfig { output:"file".into(),file_path:path.to_str().unwrap().into() }).unwrap();
        let fixture = fixture(Arc::clone(&host),Some(audit));
        assert!(fixture.advertisement.capabilities().iter().any(|cap|cap.as_str()=="query.remote.raw"));
        let query = "define entity unchecked-model-breaking;\n";
        for (index,kind) in ["read","write","schema"].into_iter().enumerate() {
            let (status,answer) = raw(&fixture,request(query,kind,&format!("raw-request-{index:016}"))).await;
            assert_eq!(status,StatusCode::OK);
            assert_eq!(answer,br#"{ "queryType": "write", "answerType": "ok", "answers": null, "query": null, "warning": null }"#);
        }
        assert_eq!(*host.queries.lock().unwrap(),[(query.into(),TransactionKind::Read),(query.into(),TransactionKind::Write),(query.into(),TransactionKind::Schema)]);
        assert_eq!(*host.commits.lock().unwrap(),[TransactionKind::Write,TransactionKind::Schema]);
        let records = std::fs::read_to_string(path).unwrap();
        let records = records.lines().map(|line|serde_json::from_str::<serde_json::Value>(line).unwrap()).collect::<Vec<_>>();
        assert_eq!(records.len(),3);
        assert!(records.iter().all(|record|record["compiled_typeql"]==query));
    }
    #[tokio::test]
    async fn one_admission_window_caps_staged_and_raw_requests() {
        let host = Arc::new(RawHost::default());
        let fixture = fixture_with_query(Arc::clone(&host), None, |query| {
            query.with_admission_window(Duration::from_secs(5)).unwrap()
        });
        assert_eq!(fixture.query.admission_window, Duration::from_secs(5));
        assert_eq!(fixture.advertisement.admission_window_milliseconds(), 5_000);
        let plan = count_plan(&fixture.declared);
        let staged = staged(&fixture, &[plan], "shared-admission-window");
        assert_eq!(staged.limits().admission_window_milliseconds, 5_000);
        let mut too_far = request("read", "read", "raw-window-too-far");
        too_far["expires_at_unix_ms"] = serde_json::json!(now_ms() + 66_000);
        assert_eq!(raw(&fixture, too_far).await.0, StatusCode::BAD_REQUEST);
        assert!(host.queries.lock().unwrap().is_empty());
        let mut request = request("read", "read", "raw-window-admitted");
        request["expires_at_unix_ms"] = serde_json::json!(now_ms() + 2_000);
        assert_eq!(raw(&fixture, request).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn raw_client_thirty_seconds_ahead_is_admitted() {
        let fixture = fixture(Arc::new(RawHost::default()), None);
        let mut ahead = request("read", "read", "raw-clock-skew-ahead");
        ahead["expires_at_unix_ms"] = serde_json::json!(now_ms() + 90_000);
        assert_eq!(raw(&fixture, ahead).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn raw_policy_and_admission_refusals_never_dispatch() {
        let host = Arc::new(RawHost { refuse:true,..Default::default() });
        let fixture = fixture(Arc::clone(&host),None);
        assert_eq!(raw(&fixture,request("insert anything;","write","raw-request-refused")).await,(StatusCode::FORBIDDEN,br#"{"error":"host_raw_refused"}"#.to_vec()));
        assert!(host.queries.lock().unwrap().is_empty());
        for invalid in [serde_json::json!({}),request("anything","invalid","raw-request-invalid"),request("anything","read","short"),{
            let mut request=request("anything","read","raw-request-expired");request["expires_at_unix_ms"]=serde_json::json!(1);request
        },{
            let mut request=request("anything","read","raw-request-too-far");request["expires_at_unix_ms"]=serde_json::json!(u64::MAX);request
        }] {
            assert_eq!(raw(&fixture,invalid).await.0,StatusCode::BAD_REQUEST);
        }
        assert!(host.queries.lock().unwrap().is_empty());
    }
    #[tokio::test]
    async fn raw_disconnect_preserves_commit_and_observation() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let host = Arc::new(RawHost { gate: Some(Arc::clone(&gate)), ..Default::default() });
        let fixture = fixture(Arc::clone(&host), None);
        let handler = tokio::spawn(async move {
            raw(&fixture, request("insert unchecked;", "write", "raw-disconnect-0001")).await
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while host.queries.lock().unwrap().is_empty() { tokio::task::yield_now().await; }
        }).await.unwrap();
        handler.abort();
        assert!(handler.await.unwrap_err().is_cancelled());
        gate.add_permits(1);
        tokio::time::timeout(Duration::from_secs(2), async {
            while host.commits.lock().unwrap().is_empty() { tokio::task::yield_now().await; }
        }).await.unwrap();
        assert_eq!(*host.commits.lock().unwrap(), [TransactionKind::Write]);
    }
    #[tokio::test]
    async fn raw_unvouched_writes_and_schema_never_dispatch() {
        let host = Arc::new(RawHost { unvouched: true, ..Default::default() });
        let fixture = fixture(Arc::clone(&host), None);
        for kind in ["write", "schema"] {
            let (status, body) = raw(&fixture, request("unchecked", kind, &format!("raw-unvouched-{kind}"))).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), serde_json::json!({"error": STAGED_WRITE_NOT_AUTHORIZED}));
        }
        assert!(host.queries.lock().unwrap().is_empty());
        assert!(host.commits.lock().unwrap().is_empty());
        assert_eq!(host.raw_authorizations.load(Ordering::SeqCst), 0);
        assert_eq!(raw(&fixture, request("read", "read", "raw-unvouched-read")).await.0, StatusCode::OK);
    }
    #[tokio::test]
    async fn every_raw_refusal_reaches_response_auditing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("refusals.jsonl");
        let audit = || crate::interceptor::audit_log::AuditLogInterceptor::new(&crate::config::AuditLogConfig { output: "file".into(), file_path: path.to_str().unwrap().into() }).unwrap();
        let host = Arc::new(RawHost::default());
        let fixture = fixture_with_query(Arc::clone(&host), Some(audit()), |query| query.with_replay_store(Arc::new(InMemoryReplayStore::new(1))));
        assert_eq!(raw(&fixture, serde_json::Value::Null).await.0, StatusCode::BAD_REQUEST);
        let mut expired = request("expired text", "read", "raw-audit-expired");
        expired["expires_at_unix_ms"] = serde_json::json!(1);
        assert_eq!(raw(&fixture, expired).await.0, StatusCode::BAD_REQUEST);
        let admitted = request("read", "read", "raw-audit-reserved");
        assert_eq!(raw(&fixture, admitted.clone()).await.0, StatusCode::OK);
        assert_eq!(raw(&fixture, admitted).await.0, StatusCode::CONFLICT);
        assert_eq!(raw(&fixture, request("capacity text", "read", "raw-audit-capacity")).await.0, StatusCode::SERVICE_UNAVAILABLE);
        let blocked = fixture_with_query(Arc::new(RawHost { transport_refuse: true, ..Default::default() }), Some(audit()), |query| query);
        assert_eq!(raw(&blocked, serde_json::Value::Null).await.0, StatusCode::FORBIDDEN);
        let disabled = fixture_with_query(host, Some(audit()), |mut query| { query.raw_executor = None; query });
        assert_eq!(raw(&disabled, serde_json::Value::Null).await.0, StatusCode::FORBIDDEN);
        let records = std::fs::read_to_string(path).unwrap();
        let records: Vec<serde_json::Value> = records.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(records.iter().map(|r|r["diagnostic_code"].as_str().unwrap()).collect::<Vec<_>>(), ["raw_request_invalid", "raw_request_expired", "ok", "query_remote_replay", "query_remote_replay_capacity", "query_remote_policy_rejected", "raw_disabled"]);
        assert_eq!(records[1]["compiled_typeql"], "expired text");
    }
    #[tokio::test]
    async fn dropped_commit_reply_reports_and_observes_unknown_outcome() {
        let host = Arc::new(RawHost { drop_commit_reply: true, ..Default::default() });
        let fixture = fixture(Arc::clone(&host), None);
        let (status, body) = raw(&fixture, request("insert committed;", "write", "raw-commit-lost-reply")).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body, br#"{"error":"commit_outcome_unknown"}"#);
        assert_eq!(host.durable_writes.load(Ordering::SeqCst), 1);
        assert_eq!(*host.commits.lock().unwrap(), [TransactionKind::Write]);
    }
    #[tokio::test]
    async fn oversized_raw_answers_are_refused_without_publishing_partial_bytes() {
        let host = Arc::new(RawHost { oversized_answer: true, ..Default::default() });
        let fixture = fixture(host, None);
        let (status, body) = raw(&fixture, request("read huge", "read", "raw-answer-too-large")).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], type_bridge_contract::execution_limits::RESPONSE_BYTE_LIMIT);
        assert_eq!(body["details"]["scope"], "raw_reply");
    }
    #[tokio::test]
    async fn raw_deadline_does_not_interrupt_a_commit_already_sent() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let host = Arc::new(RawHost { gate: Some(Arc::clone(&gate)), ..Default::default() });
        let fixture = fixture_with_query(Arc::clone(&host), None, |query| query.with_execution_timeout(Duration::from_millis(20)));
        let handler = tokio::spawn(async move { raw(&fixture, request("insert commit sent;", "write", "raw-commit-past-deadline")).await });
        tokio::time::timeout(Duration::from_secs(2), async { while host.queries.lock().unwrap().is_empty() { tokio::task::yield_now().await; } }).await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(!handler.is_finished());
        gate.add_permits(1);
        assert_eq!(handler.await.unwrap().0, StatusCode::OK);
        assert_eq!(*host.commits.lock().unwrap(), [TransactionKind::Write]);
    }
    #[tokio::test]
    async fn raw_execution_bounds_have_typed_refusals_without_commit_observation() {
        for (code, status) in [(type_bridge_contract::execution_limits::RESPONSE_BYTE_LIMIT, StatusCode::PAYLOAD_TOO_LARGE), ("transaction_deadline_exceeded", StatusCode::GATEWAY_TIMEOUT)] {
            let host = Arc::new(RawHost { precommit_refusal: Some(code), ..Default::default() });
            let fixture = fixture(Arc::clone(&host), None);
            let (actual, body) = raw(&fixture, request("write rolled back", "write", "raw-bounded-precommit")).await;
            assert_eq!(actual, status);
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"], code);
            if code == type_bridge_contract::execution_limits::RESPONSE_BYTE_LIMIT {
                assert_eq!(body["details"]["actual_is_lower_bound"], true);
            } else { assert_eq!(body, serde_json::json!({"error": code})); }
            assert!(host.commits.lock().unwrap().is_empty());
            assert_eq!(host.durable_writes.load(Ordering::SeqCst), 0);
        }
    }
    #[tokio::test]
    async fn raw_replay_is_refused_before_a_second_transaction() {
        let host = Arc::new(RawHost::default());
        let fixture = fixture(Arc::clone(&host),None);
        let body=request("arbitrary unchecked text","write","raw-request-duplicate");
        assert_eq!(raw(&fixture,body.clone()).await.0,StatusCode::OK);
        assert_eq!(raw(&fixture,body).await,(StatusCode::CONFLICT,br#"{"error":"query_remote_replay"}"#.to_vec()));
        assert_eq!(host.queries.lock().unwrap().len(),1);
    }
}

#[tokio::test]
async fn empty_hydration_signs_an_empty_document_answer_without_charging_a_read() {
    use type_bridge_contract::query_plan::ThingDocument;
    use type_bridge_contract::query_remote::StagedHydration;
    let fixture = staged_fixture(default_pipeline(), false);
    let root = BindingId::new(0).unwrap();
    let selection = Stage::Match {
        patterns: vec![QueryPattern::Isa { binding: root, type_id: person(), include_subtypes: false }.into()],
    };
    let source = QueryPlan::new(spec(Operation::Rows, vec![selection.clone()], vec![root]), &fixture.declared).unwrap();
    let fetch = QueryPlan::new(spec(Operation::Rows, vec![selection, Stage::Fetch(ThingDocument::new(root, vec![]))], vec![]), &fixture.declared).unwrap();
    let request = StagedRequest::new(StagedRequestSpec {
        nonce: "server-hydration-empty-0001".into(), kind: None,
        limits: StagedLimits { max_read_statements: 1, ..Default::default() },
        plans: vec![StagedPlan::new(&source, vec![], &fixture.declared).unwrap(),
            StagedPlan::new_with_hydration(&fetch, StagedHydration { source_plan: 0, source_column: 0, provider_bytes: Some(0) }, &fixture.declared).unwrap()],
        prepared_at_unix_ms: now_ms(),
    }, &fixture.declared, &fixture.advertisement).unwrap();
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert!(reply.committed(), "{:?}", reply.diagnostic());
    assert_eq!(reply.answers()[1], StagedAnswer::Documents { documents: vec![] });
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 1);
}

fn iid_reference_request(fixture: &StagedFixture) -> StagedRequest {
    use type_bridge_contract::query_remote::StagedResultRef;
    let root = BindingId::new(0).unwrap();
    let source = insert_returning(&fixture.declared, WriteReturns::Rows, vec![root]);
    let mut target = spec(Operation::Write { returns: WriteReturns::Matched }, vec![
        Stage::Match { patterns: vec![
            QueryPattern::Isa { binding: root, type_id: person(), include_subtypes: false }.into(),
            QueryPattern::Iid { binding: root, iid: QueryOperand::Input { column: InputColumnId::new(0) } }.into(),
        ] },
        Stage::Delete { items: vec![DeleteItem::Thing { binding: root }] },
    ], vec![]);
    target.inputs = vec![InputColumn::new(InputColumnId::new(0), QueryVariable::new("target").unwrap(), type_bridge_contract::value::ValueTypeTag::String, false)];
    let target = QueryPlan::new(target, &fixture.declared).unwrap();
    StagedRequest::new(StagedRequestSpec {
        nonce: "server-iid-reference-0001".into(), kind: None, limits: StagedLimits::default(),
        plans: vec![
            StagedPlan::new(&source, vec![], &fixture.declared).unwrap(),
            StagedPlan::new_with_result_refs(&target, vec![InputRow::new(vec![None])], vec![StagedResultRef { input: InputColumnId::new(0), source_plan: 0, source_column: 0, expected_types: vec![person()] }], &fixture.declared).unwrap(),
        ], prepared_at_unix_ms: now_ms(),
    }, &fixture.declared, &fixture.advertisement).unwrap()
}

#[tokio::test]
async fn staged_iid_refs_bind_inside_one_provider_transaction() {
    let fixture = staged_fixture(default_pipeline(), true);
    let request = iid_reference_request(&fixture);
    let bytes = post(&fixture, &request).await;
    let reply = verify(&fixture, &request, &bytes);
    assert!(reply.diagnostic().is_none(), "{:?}", reply.diagnostic());
    assert_eq!(reply.answers().len(), 2);
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.metrics.rollbacks.load(Ordering::SeqCst), 0);
    let queries = fixture.metrics.queries.lock().unwrap();
    assert!(queries[1].contains("0x1e"));
    assert!(!String::from_utf8(request.encode().unwrap()).unwrap().contains("0x1e"));
}

#[tokio::test]
async fn staged_iid_ref_missing_and_last_piece_failures_commit_nothing() {
    for missing in [false, true] {
        let fixture = staged_fixture(default_pipeline(), true);
        if !missing { fixture.metrics.fail_query_at.store(2, Ordering::SeqCst); }
        let mut request = iid_reference_request(&fixture);
        if missing {
            let mut source = spec(Operation::Rows, vec![Stage::Match { patterns: vec![
                QueryPattern::Isa { binding: BindingId::new(0).unwrap(), type_id: person(), include_subtypes: false }.into(),
                QueryPattern::Has { owner: BindingId::new(0).unwrap(), attribute: BindingId::new(1).unwrap(), attribute_id: AttributeId::new("transport-name").unwrap() }.into(),
                QueryPattern::Value { comparator: type_bridge_contract::migration_assertion::ValueComparator::Equal, left: QueryOperand::Binding { binding: BindingId::new(1).unwrap() }, right: QueryOperand::Literal { value: CanonicalValue::String(CanonicalString::new("missing-player").unwrap()) } }.into(),
            ] }], vec![BindingId::new(0).unwrap()]);
            source.bindings.push(AssertionBinding::new(BindingId::new(1).unwrap(), QueryVariable::new("selected_name").unwrap()));
            let source = QueryPlan::new(source, &fixture.declared).unwrap();
            let entries = vec![request.plans()[0].clone(), StagedPlan::new(&source, vec![], &fixture.declared).unwrap(), request.plans()[1].clone().rebase_result_refs(1).unwrap()];
            request = StagedRequest::new(StagedRequestSpec { nonce: request.nonce().to_owned(), kind: None, limits: request.limits(), plans: entries, prepared_at_unix_ms: now_ms() }, &fixture.declared, &fixture.advertisement).unwrap();
        }
        let bytes = post(&fixture, &request).await;
        let reply = verify(&fixture, &request, &bytes);
        assert_eq!(failure_code(&reply), if missing {"query_stage_result_ref_missing"} else {"provider_operation_failed"});
        assert!(reply.answers().is_empty());
        assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 2);
        assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.metrics.rollbacks.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.metrics.transaction_closes.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn staged_iid_ref_policy_sees_metadata_and_templates_before_provider_io() {
    use type_bridge_contract::query_remote::CAP_QUERY_STAGE_RESULT_REF;
    for wants_rows in [false, true] {
        for refuse in [false, true] {
            let policy = Arc::new(HookPolicy { wants_rows, refuse: refuse.then_some(CAP_QUERY_STAGE_RESULT_REF), ..Default::default() });
            let fixture = staged_fixture(hook_pipeline(&[&policy]), false);
            let request = iid_reference_request(&fixture);
            let bytes = post(&fixture, &request).await;
            let reply = verify(&fixture, &request, &bytes);
            if refuse {
                assert_eq!(failure_code(&reply), "query_remote_policy_rejected");
                assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
                assert_eq!(fixture.metrics.query_executions.load(Ordering::SeqCst), 0);
                assert_eq!(fixture.metrics.commits.load(Ordering::SeqCst), 0);
            } else { assert!(reply.diagnostic().is_none()); }
            let seen = policy.references.lock().unwrap();
            assert_eq!(seen.len(), 2);
            assert!(seen[0].1.is_empty());
            assert_eq!(seen[1].1, request.plans()[1].result_refs());
            assert_eq!(seen[1].2, wants_rows.then(|| vec![InputRow::new(vec![None])]));
            assert!(policy.plans.lock().unwrap()[1].1.iter().any(|cap| cap == CAP_QUERY_STAGE_RESULT_REF));
            assert!(policy.debug.lock().unwrap().iter().all(|line| !line.contains("0x1e")));
        }
    }
}

#[test]
fn advertised_answer_dimensions_reach_execution_ceilings() {
    for value in [17, 1_000_000] {
        let authority = authority_fixture(false);
        let database = Database::with_backend(
            Box::new(CountingBackend::new(Arc::new(BackendMetrics::default()))),
            "server-answer-limits",
        );
        let query = StagedQueryState::new_query_only(
            CapabilitySet::new(), AnswerLimits::default(), database,
            authority.declared, authority.delta_context, authority.managed,
        ).unwrap().with_answer_limits(type_bridge_orm::QueryExecutionResourceLimits {
            graph_nodes: value, attribute_values: value + 1, role_players: value + 2,
            ..Default::default()
        }).unwrap();
        assert_eq!(query.ceilings.max_graph_nodes, value);
        assert_eq!(query.ceilings.max_attribute_values, value + 1);
        assert_eq!(query.ceilings.max_role_players, value + 2);
    }
}

#[tokio::test]
async fn unmarked_client_literals_stay_out_of_server_traces_and_signed_provider_errors() {
    use std::io::Write;
    use tracing::instrument::WithSubscriber;

    #[derive(Clone, Default)]
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);
    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let dispatch = tracing::Dispatch::new(subscriber);
    let fixture = staged_fixture(vouching_pipeline(), false);
    fixture.metrics.fail_query.store(true, Ordering::SeqCst);
    let mut shapes = Vec::new();
    let mut exact = Vec::new();
    for (marker, nonce) in [
        ("first-private-value", "remote-inspection-000001"),
        ("second-private-value", "remote-inspection-000002"),
    ] {
        let plan = insert_named(&fixture.declared, WriteReturns::Matched, vec![], marker);
        let mut local = plan.clone();
        local.mark_write_fields();
        local.seal_manager_parameters();
        let mut tx = fixture.query.database.transaction(Default::default());
        let pending = tx.stage_plan(&local).unwrap();
        let error = tx.commit().with_subscriber(dispatch.clone()).await.unwrap_err();
        let pending_error = pending.get().unwrap_err();
        assert!(!format!("{error:?} {error} {pending_error:?} {pending_error}").contains(marker));
        let mut request = staged(&fixture, &[plan], nonce);
        let original = request.encode().unwrap();
        let outcome = direct(&fixture, &request)
            .with_subscriber(dispatch.clone())
            .await;
        let reply = verify(&fixture, &request, &outcome.reply);
        assert!(reply.diagnostic().is_some());
        assert!(!String::from_utf8_lossy(&outcome.reply).contains(marker));
        assert!(
            fixture
                .metrics
                .queries
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .contains(marker)
        );
        request.enable_remote_inspection();
        assert_eq!(original, request.encode().unwrap());
        let bound = request.plans()[0].bound_plan(&fixture.declared).unwrap();
        shapes.push(bound.shape_fingerprint().unwrap());
        exact.push(bound.fingerprint().unwrap());
        assert!(!format!("{request:#?}").contains(marker));
    }
    assert_eq!(shapes[0], shapes[1]);
    assert_ne!(exact[0], exact[1]);
    fixture.metrics.fail_query.store(false, Ordering::SeqCst);
    let (mut transaction, _) = sdk_transaction(&fixture, false);
    let write = insert_named(&fixture.declared, WriteReturns::Matched, vec![], "staged-write-private");
    let mut builder = type_bridge_contract::query_plan::PlanBuilder::new();
    let root = builder.exact(person());
    let field = builder.field(root, AttributeId::new("transport-name").unwrap());
    builder.compare(QueryOperand::Binding { binding: field }, type_bridge_contract::migration_assertion::ValueComparator::Equal,
        QueryOperand::Literal { value: CanonicalValue::String(CanonicalString::new("staged-filter-private").unwrap()) });
    let filter = builder.build_matched(&fixture.declared, write.managed_semantics().clone()).unwrap();
    transaction.stage_plan(&write).unwrap();
    transaction.stage_plan(&filter).unwrap();
    let before = capture.0.lock().unwrap().len();
    transaction.commit().with_subscriber(dispatch.clone()).await.unwrap();
    let public_trace = String::from_utf8(capture.0.lock().unwrap()[before..].to_vec()).unwrap();
    let statements: Vec<_> = public_trace.lines().filter(|line| line.contains("type_bridge.io.provider.statement")).collect();
    assert_eq!(statements.len(), 2, "{public_trace}");
    assert!(statements[0].contains("insert") && statements[0].contains("{value_"));
    assert!(statements[1].contains("match") && statements[1].contains("{value_"));
    for marker in ["staged-write-private", "staged-filter-private"] {
        assert!(!public_trace.contains(marker));
        assert!(fixture.metrics.queries.lock().unwrap().iter().any(|q| q.contains(marker)));
    }
    let events = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(
        events.contains("type_bridge.io.provider.statement"),
        "{events}"
    );
    assert!(events.contains("{value_0}"), "{events}");
    assert!(events.contains("{write_value_0}"), "{events}");
    assert!(!events.contains("first-private-value") && !events.contains("second-private-value"));
}

/// The executor trusts its configured authority: no execute or discovery
/// request exports, re-parses or compares the live schema.
#[tokio::test]
async fn execute_and_discovery_requests_never_export_the_schema() {
    let fixture = staged_fixture(default_pipeline(), true);
    for round in 0..3 {
        call(&fixture.router, "GET", "/v3/capabilities", Vec::new()).await;
        let read = staged(
            &fixture,
            &[count_plan(&fixture.declared)],
            &format!("server-export-read-{round:06}"),
        );
        assert!(verify(&fixture, &read, &post(&fixture, &read).await).committed());
        let write = staged(
            &fixture,
            &[insert_plan(&fixture.declared)],
            &format!("server-export-write-{round:06}"),
        );
        assert!(direct(&fixture, &write).await.kind == StagedOutcomeKind::Committed);
    }
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 6);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn staged_requests_refuse_a_semantic_profile_mismatch() {
    let fixture = staged_fixture_on_server(
        default_pipeline(),
        false,
        None,
        AnswerLimits::default(),
        type_bridge_core_lib::version::Version::new(3, 14, 0),
    );
    let request = staged(&fixture, &[count_plan(&fixture.declared)], TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(
        failure_code(&reply),
        "query_remote_semantic_profile_mismatch"
    );
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
}

/// A plan authored under another schema carries other managed semantics and
/// is refused at decode, in memory, before any provider work.
#[tokio::test]
async fn plans_from_another_schema_are_refused_without_provider_io() {
    let fixture = staged_fixture(default_pipeline(), false);
    let binding = BindingId::new(0).expect("binding");
    let pipeline = vec![Stage::Match {
        patterns: vec![
            QueryPattern::Isa {
                binding,
                include_subtypes: false,
                type_id: person(),
            }
            .into(),
        ],
    }];
    let mut foreign = spec(Operation::Rows, pipeline, vec![binding]);
    foreign.managed_semantics = authority_fixture(true)
        .managed
        .managed_semantic_schema()
        .clone();
    assert_ne!(foreign.managed_semantics, executor_semantics());
    let plans = [
        count_plan(&fixture.declared),
        QueryPlan::new(foreign, &fixture.declared).expect("foreign plan"),
    ];
    let request = staged(&fixture, &plans, TEST_NONCE);
    let reply = verify(&fixture, &request, &post(&fixture, &request).await);
    assert_eq!(
        failure_code(&reply),
        "query_plan_managed_semantic_mismatch"
    );
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn authority_routes_serve_the_published_bytes_and_their_fingerprint() {
    let fixture = staged_fixture(default_pipeline(), false);
    let published = verified_fixture_authority(false);
    let bytes = call(&fixture.router, "GET", "/v3/authority", Vec::new()).await;
    assert_eq!(bytes, type_bridge_schema::encode_schema_authority(&published));
    let fingerprint = call(&fixture.router, "GET", "/v3/authority/fingerprint", Vec::new()).await;
    let expected = published.authority_fingerprint().digest().to_hex();
    assert_eq!(
        fingerprint,
        format!("{{\"fingerprint\":\"{expected}\"}}").into_bytes()
    );
    // The downloaded bytes verify against the fingerprint, without a package.
    let downloaded =
        type_bridge_orm::plan_authority::QueryAuthority::from_schema_authority(&bytes, &expected)
            .expect("downloaded authority verifies");
    assert_eq!(downloaded.authority_fingerprint(), Some(expected.as_str()));
    assert_eq!(
        downloaded.declared().declared_identity_fingerprint(),
        fixture.declared.declared_identity_fingerprint()
    );
    // Serving the authority is not provider work.
    assert_eq!(fixture.metrics.transaction_opens.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_unpublished_or_foreign_authority_is_refused() {
    let authority = authority_fixture(false);
    let state = StagedQueryState::new_query_only(
        CapabilitySet::new(),
        AnswerLimits::default(),
        Database::with_backend(
            Box::new(CountingBackend::new(Arc::new(BackendMetrics::default()))),
            "server-staged-route",
        ),
        authority.declared,
        authority.delta_context,
        authority.managed,
    )
    .expect("executor advertisement");
    let foreign = verified_fixture_authority(true);
    let refused = match state.with_published_authority(&foreign) {
        Err(diagnostic) => diagnostic,
        Ok(_) => panic!("another schema's authority is refused"),
    };
    assert_eq!(refused.code().as_str(), "query_remote_authority_mismatch");

    let authority = authority_fixture(false);
    let state = Arc::new(
        StagedQueryState::new_query_only(
            CapabilitySet::new(),
            AnswerLimits::default(),
            Database::with_backend(
                Box::new(CountingBackend::new(Arc::new(BackendMetrics::default()))),
                "server-staged-route",
            ),
            authority.declared,
            authority.delta_context,
            authority.managed,
        )
        .expect("executor advertisement"),
    );
    let executor = StagedExecutor::new(Arc::new(default_pipeline()), Arc::clone(&state));
    let router = create_router(Arc::new(default_pipeline()), state);
    for route in ["/v3/authority", "/v3/authority/fingerprint"] {
        let reply = call(&router, "GET", route, Vec::new()).await;
        let failure = decode_signed_staged_failure(
            &reply,
            &executor.advertisement().fingerprint().expect("fingerprint"),
            executor.advertisement().reply_key(),
            u64::try_from(type_bridge_contract::limits::MAX_REMOTE_ENVELOPE_BYTES)
                .expect("wire ceiling"),
            &Ed25519RemoteReplyVerifier,
        )
        .expect("signed refusal");
        assert_eq!(
            failure.diagnostic().expect("failure diagnostic").code().as_str(),
            "query_remote_authority_unpublished",
            "{route}"
        );
    }
}

/// A route-forwarding transport recording which server routes a client hit.
struct CountingRoutes {
    router: Router,
    routes: std::sync::Mutex<Vec<&'static str>>,
}

impl CountingRoutes {
    async fn forward(&self, method: &str, route: &'static str, body: Vec<u8>) -> Vec<u8> {
        self.routes.lock().unwrap().push(route);
        call(&self.router, method, route, body).await
    }
    fn count(&self, route: &str) -> usize {
        self.routes
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| **seen == route)
            .count()
    }
}

impl type_bridge_orm::session::StagedTransport for CountingRoutes {
    fn staged_capabilities(
        &self,
    ) -> BoxFuture<'_, Result<Vec<u8>, type_bridge_orm::QueryTargetError>> {
        Box::pin(async { Ok(self.forward("GET", "/v3/capabilities", Vec::new()).await) })
    }
    fn exchange_staged<'a>(
        &'a self,
        request: &'a [u8],
    ) -> BoxFuture<'a, Result<Vec<u8>, type_bridge_orm::QueryTargetError>> {
        Box::pin(async { Ok(self.forward("POST", "/v3/staged", request.to_vec()).await) })
    }
    fn authority_fingerprint(
        &self,
    ) -> BoxFuture<'_, Result<Vec<u8>, type_bridge_orm::QueryTargetError>> {
        Box::pin(async {
            Ok(self
                .forward("GET", "/v3/authority/fingerprint", Vec::new())
                .await)
        })
    }
    fn schema_authority(
        &self,
    ) -> BoxFuture<'_, Result<Vec<u8>, type_bridge_orm::QueryTargetError>> {
        Box::pin(async { Ok(self.forward("GET", "/v3/authority", Vec::new()).await) })
    }
}

/// No query path fetches or compares the authority: staged reads and writes
/// through a proxy connection reach only the capability and staged routes.
/// The authority is fetched only when the caller asks, and a plan built
/// under the downloaded bytes is byte-identical to one built under the
/// package's embedded bytes.
#[tokio::test]
async fn no_query_path_fetches_the_authority_and_downloaded_plans_are_identical() {
    use type_bridge_orm::plan_authority::QueryAuthority;
    let fixture = staged_fixture(default_pipeline(), true);
    let routes = Arc::new(CountingRoutes {
        router: fixture.router.clone(),
        routes: std::sync::Mutex::new(Vec::new()),
    });
    let embedded = verified_fixture_authority(false);
    let package_authority = Arc::new(
        QueryAuthority::from_verified_schema_authority(&embedded).expect("package authority"),
    );
    let limits = type_bridge_orm::QueryExecutionResourceLimits::default();
    let connection = type_bridge_orm::ProxyQueryConnection::with_exchange(
        fixture.advertisement.encode().unwrap(),
        Arc::clone(&package_authority),
        limits,
    )
    .expect("connection")
    .with_staged_transport(routes.clone());
    let cancellation = type_bridge_orm::AnswerCancellation::default();
    let semantics = |authority: &QueryAuthority| {
        authority
            .context()
            .managed_state()
            .managed_semantic_schema()
            .clone()
    };
    let count_under = |authority: &QueryAuthority| {
        let mut builder = type_bridge_contract::query_plan::PlanBuilder::new();
        builder.exact(person());
        builder.count();
        builder
            .build(authority.declared(), semantics(authority))
            .expect("count plan")
    };
    let run = |plan: QueryPlan| {
        let connection = &connection;
        let cancellation = &cancellation;
        async move {
            let mut transaction = connection
                .staged_transaction(
                    type_bridge_orm::session::staged::TransactionOptions::default()
                        .with_kind(if plan.writes() {
                            type_bridge_orm::session::staged::TransactionKind::Write
                        } else {
                            type_bridge_orm::session::staged::TransactionKind::Read
                        }),
                    cancellation,
                )
                .await
                .expect("staged transaction");
            let pending = transaction.stage_plan(&plan).expect("staged");
            transaction.commit().await.expect("committed");
            pending.get().expect("answer").to_staged(&plan).expect("answer")
        }
    };
    let packaged = count_under(&package_authority);
    run(packaged.clone()).await;
    run(insert_plan(&fixture.declared)).await;
    run(packaged.clone()).await;
    assert!(routes.count("/v3/staged") >= 3);
    assert_eq!(routes.count("/v3/authority"), 0);
    assert_eq!(routes.count("/v3/authority/fingerprint"), 0);

    // On demand only: the caller asks, verifies, and builds without a package.
    let fingerprint = connection
        .authority_fingerprint(&cancellation)
        .await
        .expect("fingerprint");
    assert_eq!(Some(fingerprint.as_str()), package_authority.authority_fingerprint());
    let bytes = connection
        .schema_authority(&cancellation)
        .await
        .expect("authority bytes");
    assert_eq!(routes.count("/v3/authority"), 1);
    assert_eq!(routes.count("/v3/authority/fingerprint"), 1);
    let downloaded =
        QueryAuthority::from_schema_authority(&bytes, &fingerprint).expect("verified download");
    let rebuilt = count_under(&downloaded);
    // Byte-identical plans are the same request: the claim is the bytes.
    assert_eq!(
        rebuilt.canonical_bytes().unwrap(),
        packaged.canonical_bytes().unwrap()
    );
    let wrong = format!("{}0", &fingerprint[..63]);
    let wrong = if wrong == fingerprint { "0".repeat(64) } else { wrong };
    assert_eq!(
        QueryAuthority::from_schema_authority(&bytes, &wrong)
            .err()
            .expect("a wrong fingerprint is refused")
            .code()
            .as_str(),
        "schema_authority_fingerprint_mismatch"
    );
    assert_eq!(fixture.metrics.schema_exports.load(Ordering::SeqCst), 0);
}
