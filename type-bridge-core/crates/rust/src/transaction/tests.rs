mod native_batch_answer_item {
    pub use type_bridge_orm::session::backend::{AnswerItem, QueryResult};
}
#[allow(dead_code)]
mod native_batch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../orm/tests/support/native_batch.rs"
    ));
}
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::__codegen::{
    self, CompleteModel, EncodedCreate, EncodedReference, EncodedScalar, EntityModel, HydratedRow,
    HydrationCapability, IntoEncodedCreate, MaterializeModel, Model, RelationModel, ThingModel,
    ValidationError, ValidationPath,
};
use crate::schema::{Schema, sealed};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::projection::{BindingTarget, ProjectionConfig};
use type_bridge_contract::schema::DocumentId;
use type_bridge_orm::session::backend::{
    BoxFuture, DriverBackend, QueryResult, TransactionOps, TxType,
};
use type_bridge_orm::{Database as OrmDatabase, OrmError};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
use type_bridge_schema_codegen::RustEmitter;

struct TestSchema;
impl sealed::Sealed for TestSchema {}
impl Schema for TestSchema {}

fn assert_send<T: Send>(_: T) {}

const PERSON_JSON: &str = r#"{"kind":"entity","label":"person"}"#;
const NAME_OWNS: &str = r#"{"attribute":"name","owner":{"kind":"entity","label":"person"}}"#;
const ASSIGNMENT_JSON: &str = r#"{"kind":"relation","label":"assignment"}"#;
const POSITION_OWNS: &str =
    r#"{"attribute":"position","owner":{"kind":"relation","label":"assignment"}}"#;

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap()
}

fn data_source_identity(root: &Path, relative: &str) -> Value {
    let bytes = fs::read(root.join(relative)).expect("staged proof source reads");
    json!({"path": relative, "sha256": format!("{:x}", Sha256::digest(bytes))})
}

fn publish_models_data_fragment(results: Vec<Value>) {
    let destination = std::env::var_os("TYPE_BRIDGE_SDK_MODELS_PROOF_FRAGMENT");
    let nonce = std::env::var_os("TYPE_BRIDGE_SDK_MODELS_PROOF_RUN_NONCE");
    assert_eq!(
        destination.is_some(),
        nonce.is_some(),
        "staged proof destination and nonce must be configured together"
    );
    let (Some(destination), Some(nonce)) = (destination, nonce) else {
        return;
    };
    let destination = PathBuf::from(destination);
    assert!(destination.is_absolute() && !destination.exists());
    let nonce = nonce.to_str().expect("staged proof nonce is UTF-8");
    assert!(
        nonce.len() == 64
            && nonce
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    let root = repository_root();
    let sources = [
        "type-bridge-core/crates/contract/src/sdk_diagnostic.rs",
        "type-bridge-core/crates/orm/src/execution_diagnostic.rs",
        "type-bridge-core/crates/orm/src/manager/dynamic.rs",
        "type-bridge-core/crates/orm/src/projected_crud.rs",
        "type-bridge-core/crates/orm/src/session/context.rs",
        "type-bridge-core/crates/orm/src/session/database.rs",
        "type-bridge-core/crates/orm/src/session/mod.rs",
        "type-bridge-core/crates/orm/src/session/transaction.rs",
        "type-bridge-core/crates/rust/src/entity_manager.rs",
        "type-bridge-core/crates/rust/src/relation_manager.rs",
        "type-bridge-core/crates/rust/src/session.rs",
        "type-bridge-core/crates/rust/src/transaction.rs",
        "type-bridge-core/crates/rust/src/transaction/tests.rs",
        "type-bridge-core/crates/typedb-runtime/src/lib.rs",
    ];
    let fragment = json!({
        "binding": "rust",
        "contract": {
            "allowlist": data_source_identity(&root, "tests/contracts/sdk_conformance/models/proof-fragment-allowlist.json"),
            "journey": data_source_identity(&root, "tests/contracts/sdk_conformance/models/journey.json"),
            "proof_schema": data_source_identity(&root, "tests/contracts/sdk_conformance/models/proof-fragment-schema.json"),
        },
        "format": "typebridge.sdk-models-proof-fragment/v1",
        "producer": {"id": "type-bridge-rust.sdk-models-generated-data-proof", "sources": sources.iter().map(|path| data_source_identity(&root, path)).collect::<Vec<_>>()},
        "results": results,
        "run_nonce": nonce,
        "semantic_profile": crate::sdk_profile_matrix::requested("models").semantic_profile,
    });
    let mut bytes = type_bridge_contract::codec::to_canonical_json(&fragment)
        .expect("staged data fragment canonicalizes");
    bytes.push(b'\n');
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .expect("staged data fragment destination creates once");
    output
        .write_all(&bytes)
        .expect("staged data fragment writes");
    output.sync_all().expect("staged data fragment is durable");
}

fn worker_role() -> &'static str {
    Box::leak(
        String::from_utf8(
            type_bridge_contract::codec::to_canonical_json(
                &type_bridge_contract::id::RoleId::new("assignment", "worker").unwrap(),
            )
            .unwrap(),
        )
        .unwrap()
        .into_boxed_str(),
    )
}

#[derive(Clone, Debug)]
struct WorkerCreate {
    name: String,
}
impl sealed::Sealed for WorkerCreate {}
impl IntoEncodedCreate for WorkerCreate {
    fn into_encoded_create(self) -> Result<EncodedCreate, ValidationError> {
        Ok(EncodedCreate::new(
            PERSON_JSON,
            vec![(NAME_OWNS, vec![EncodedScalar::String(self.name)])],
            vec![],
        ))
    }
}

#[derive(Debug)]
struct Worker {
    iid: String,
    name: String,
}
impl sealed::Sealed for Worker {}
impl Model for Worker {
    type Schema = TestSchema;
    const TYPE_ID_JSON: &'static str = PERSON_JSON;
}
impl ThingModel for Worker {
    fn thing_kind() -> __codegen::ThingKind {
        __codegen::ThingKind::Entity
    }
}
impl EntityModel for Worker {}
impl CompleteModel for Worker {
    type Create = WorkerCreate;
    fn iid(&self) -> &str {
        &self.iid
    }
}
impl MaterializeModel for Worker {
    fn materialize(row: &HydratedRow, _cap: &HydrationCapability) -> Result<Self, ValidationError> {
        row.validate_shape(
            Self::TYPE_ID_JSON,
            &[NAME_OWNS],
            &[],
            &__codegen::ValidationPath::root(),
        )?;
        let name = match row.fields().first().and_then(|(_, values)| values.first()) {
            Some(EncodedScalar::String(value)) => value.clone(),
            _ => {
                return Err(ValidationError::new(
                    "name",
                    crate::ErrorCode::MISSING_HYDRATED_CONCEPT,
                ));
            }
        };
        if name == "reject-materialize" {
            return Err(ValidationError::new(
                "name",
                crate::ErrorCode::WRONG_CONCRETE_TYPE,
            ));
        }
        Ok(Self {
            iid: row.iid().to_owned(),
            name,
        })
    }
}

#[derive(Clone, Debug)]
struct AssignmentCreate {
    position: String,
    worker_iid: String,
}
impl sealed::Sealed for AssignmentCreate {}
impl IntoEncodedCreate for AssignmentCreate {
    fn into_encoded_create(self) -> Result<EncodedCreate, ValidationError> {
        let reference = EncodedReference::try_new(
            PERSON_JSON,
            Some(self.worker_iid),
            vec![],
            &ValidationPath::root(),
        )?;
        Ok(EncodedCreate::new(
            ASSIGNMENT_JSON,
            vec![(POSITION_OWNS, vec![EncodedScalar::String(self.position)])],
            vec![(worker_role(), vec![reference])],
        ))
    }
}

#[derive(Debug)]
struct Assignment {
    iid: String,
    position: String,
}
impl sealed::Sealed for Assignment {}
impl Model for Assignment {
    type Schema = TestSchema;
    const TYPE_ID_JSON: &'static str = ASSIGNMENT_JSON;
}
impl ThingModel for Assignment {
    fn thing_kind() -> __codegen::ThingKind {
        __codegen::ThingKind::Relation
    }
}
impl RelationModel for Assignment {}
impl CompleteModel for Assignment {
    type Create = AssignmentCreate;
    fn iid(&self) -> &str {
        &self.iid
    }
}
impl MaterializeModel for Assignment {
    fn materialize(row: &HydratedRow, _cap: &HydrationCapability) -> Result<Self, ValidationError> {
        row.validate_shape(
            Self::TYPE_ID_JSON,
            &[POSITION_OWNS],
            &[worker_role()],
            &__codegen::ValidationPath::root(),
        )?;
        let position = match row.fields().first().and_then(|(_, values)| values.first()) {
            Some(EncodedScalar::String(value)) => value.clone(),
            _ => {
                return Err(ValidationError::new(
                    "position",
                    crate::ErrorCode::MISSING_HYDRATED_CONCEPT,
                ));
            }
        };
        Ok(Self {
            iid: row.iid().to_owned(),
            position,
        })
    }
}

fn minimal_fixture() -> type_bridge_orm::InstalledRuntimeProjection {
    let docs = SchemaDocumentSet::parse([(
        DocumentId::new("t01.yaml").unwrap(),
        r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
  position: { value: string }
entities:
  person:
    owns:
      name: { key: true }
relations:
  assignment:
    owns:
      position: { key: true }
    relates:
      worker: { card: 1 }
plays:
  person:
    assignment: [worker]
"#,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&docs).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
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
    type_bridge_orm::InstalledRuntimeProjection::try_new(projection).unwrap()
}

#[derive(Default)]
struct State {
    events: Vec<Event>,
    query_modes: Vec<&'static str>,
}
#[derive(Debug, PartialEq, Eq)]
enum Event {
    Open(TxType),
    Query(String),
    Commit,
    Rollback,
    Close,
}
enum Response {
    Result(QueryResult),
    Error(String),
}

struct Backend {
    state: Arc<Mutex<State>>,
    responses: Arc<Mutex<VecDeque<Response>>>,
}

impl DriverBackend for Backend {
    fn open_transaction(
        &self,
        _db: &str,
        ty: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        self.state.lock().unwrap().events.push(Event::Open(ty));
        let tx = Tx {
            state: Arc::clone(&self.state),
            responses: Arc::clone(&self.responses),
        };
        Box::pin(async move { Ok(Box::new(tx) as Box<dyn TransactionOps>) })
    }
    fn is_open(&self) -> bool {
        true
    }
}

struct Tx {
    state: Arc<Mutex<State>>,
    responses: Arc<Mutex<VecDeque<Response>>>,
}

impl TransactionOps for Tx {
    fn query(&mut self, q: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.state.lock().unwrap().query_modes.push("legacy");
        self.query_recorded(q)
    }
    fn query_canonical(&mut self, q: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.state.lock().unwrap().query_modes.push("canonical");
        self.query_recorded(q)
    }
    fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.lock().unwrap().events.push(Event::Commit);
        Box::pin(async { Ok(()) })
    }
    fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.lock().unwrap().events.push(Event::Rollback);
        Box::pin(async { Ok(()) })
    }
    fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.lock().unwrap().events.push(Event::Close);
        Box::pin(async { Ok(()) })
    }
}

impl Tx {
    fn query_recorded(&mut self, q: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.state
            .lock()
            .unwrap()
            .events
            .push(Event::Query(q.to_owned()));
        let result = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected recording query: {q}"));
        let source = q.to_owned();
        Box::pin(async move {
            match result {
                Response::Result(value) => Ok(native_batch::result(&source, value)),
                Response::Error(error) => Err(OrmError::QueryExecution(error)),
            }
        })
    }
}

fn test_db(responses: Vec<Response>) -> (crate::session::Database<TestSchema>, Arc<Mutex<State>>) {
    let state = Arc::new(Mutex::new(State::default()));
    let backend = Backend {
        state: Arc::clone(&state),
        responses: Arc::new(Mutex::new(responses.into())),
    };
    (
        crate::session::Database::<TestSchema>::from_test_parts(
            OrmDatabase::with_backend(Box::new(backend), "t01"),
            minimal_fixture(),
        ),
        state,
    )
}

fn worker_fetch(iid: &str, name: &str) -> Response {
    Response::Result(QueryResult::Documents(vec![serde_json::json!({
        "_iid": iid,
        "_type": "person",
        "attributes": {"name": name}
    })]))
}

fn assignment_fetch(iid: &str, position: &str, worker_iid: &str, worker_name: &str) -> Response {
    Response::Result(QueryResult::Documents(vec![serde_json::json!({
        "_iid": iid,
        "_type": "assignment",
        "attributes": {"position": position},
        "_role_0_iid": worker_iid,
        "_role_0_type": "person",
        "_role_0_attributes": {"name": worker_name}
    })]))
}

fn assert_model_error(
    error: crate::Error,
    phase: crate::error::ModelValidationPhase,
    code: &str,
    path: &[&str],
) {
    assert!(error.is_model_refusal(phase, code), "{error:?}");
    assert_eq!(
        error.flat_path(),
        path.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn routed_borrowed_transaction_future_is_send() {
    let (db, state) = test_db(Vec::new());
    let tx = db.__eager_write().await.unwrap();
    let manager = tx.entities::<Worker>();
    assert_send(manager.insert(WorkerCreate {
        name: "send-proof".into(),
    }));
    tx.rollback().await.unwrap();
    assert_eq!(
        state.lock().unwrap().events.as_slice(),
        &[Event::Open(TxType::Write), Event::Rollback]
    );
}

#[tokio::test]
async fn write_transaction_requires_schema_binding_before_io() {
    let state = Arc::new(Mutex::new(State::default()));
    let backend = Backend {
        state: Arc::clone(&state),
        responses: Arc::new(Mutex::new(VecDeque::new())),
    };
    let db = crate::session::Database::<TestSchema>::from_test_unbound_parts(
        OrmDatabase::with_backend(Box::new(backend), "t01"),
    );
    assert_model_error(
        db.__eager_write().await.unwrap_err(),
        crate::error::ModelValidationPhase::Input,
        "schema_not_bound",
        &[],
    );
    assert_eq!(state.lock().unwrap().events.as_slice(), &[] as &[Event]);
}

#[tokio::test]
async fn read_transaction_requires_schema_binding_before_io() {
    let state = Arc::new(Mutex::new(State::default()));
    let backend = Backend {
        state: Arc::clone(&state),
        responses: Arc::new(Mutex::new(VecDeque::new())),
    };
    let db = crate::session::Database::<TestSchema>::from_test_unbound_parts(
        OrmDatabase::with_backend(Box::new(backend), "t01"),
    );
    assert_model_error(
        db.__eager_read().await.unwrap_err(),
        crate::error::ModelValidationPhase::Input,
        "schema_not_bound",
        &[],
    );
    assert_eq!(state.lock().unwrap().events.as_slice(), &[] as &[Event]);
}

#[tokio::test]
async fn read_transaction_reuses_one_borrowed_context_and_closes_without_commit() {
    let (db, state) = test_db(vec![]);
    let read = db.__eager_read().await.unwrap();
    let mut session = read.query();
    let worker = session.exact::<Worker>();
    let query = session.select(worker);

    // The recording backend does not advertise the selected-query
    // capability. Both terminals therefore fail at preflight, but must route
    // through and preserve the same caller-owned read context.
    assert!(query.count().await.is_err());
    assert!(query.count().await.is_err());
    {
        let guard = state.lock().unwrap();
        assert_eq!(
            guard
                .events
                .iter()
                .filter(|event| matches!(event, Event::Open(TxType::Read)))
                .count(),
            1
        );
        assert!(
            !guard
                .events
                .iter()
                .any(|event| matches!(event, Event::Commit | Event::Rollback | Event::Close))
        );
    }

    drop(query);
    drop(session);
    read.close().await.unwrap();
    let guard = state.lock().unwrap();
    assert!(matches!(guard.events.last(), Some(Event::Close)));
    assert!(
        !guard
            .events
            .iter()
            .any(|event| matches!(event, Event::Commit | Event::Rollback))
    );
}

#[tokio::test]
async fn write_transaction_commits_multiple_operations_in_one_context() {
    let (db, state) = test_db(vec![
        worker_fetch("0x1", "alice"),
        assignment_fetch("0x2", "captain", "0x1", "alice"),
    ]);
    let tx = db.__eager_write().await.unwrap();
    let worker = tx
        .entities::<Worker>()
        .insert(WorkerCreate {
            name: "alice".into(),
        })
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(worker.iid, "0x1");
    assert_eq!(worker.name, "alice");
    let assignment = tx
        .relations::<Assignment>()
        .insert(AssignmentCreate {
            position: "captain".into(),
            worker_iid: worker.iid.clone(),
        })
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(assignment.iid, "0x2");
    assert_eq!(assignment.position, "captain");
    tx.commit().await.unwrap();
    let guard = state.lock().unwrap();
    let opens = guard
        .events
        .iter()
        .filter(|event| matches!(event, Event::Open(_)))
        .count();
    assert_eq!(opens, 1);
    assert!(matches!(
        guard.events.first(),
        Some(Event::Open(TxType::Write))
    ));
    assert!(matches!(guard.events.last(), Some(Event::Commit)));
    let commits = guard
        .events
        .iter()
        .filter(|event| matches!(event, Event::Commit))
        .count();
    assert_eq!(commits, 1);
    assert!(
        !guard
            .events
            .iter()
            .any(|event| matches!(event, Event::Rollback | Event::Close))
    );
    assert!(guard.query_modes.iter().all(|mode| *mode == "canonical"));
}

#[tokio::test]
async fn borrowed_single_materializer_failure_marks_rollback_only_and_retains_binding_error() {
    let (db, state) = test_db(vec![worker_fetch("0x1", "reject-materialize")]);
    let tx = db.__eager_write().await.unwrap();
    let error = tx
        .entities::<Worker>()
        .insert(WorkerCreate {
            name: "reject-materialize".into(),
        })
        .await
        .unwrap_err();
    assert_model_error(
        error,
        crate::error::ModelValidationPhase::Hydration,
        "wrong_concrete_type",
        &["name"],
    );
    assert_eq!(
        tx.tx.lifecycle_state().await,
        type_bridge_orm::TransactionContextState::RollbackOnly
    );
    let cause = tx
        .tx
        .rollback_only_cause()
        .await
        .expect("materialization latches its cause");
    assert_eq!(
        cause.code().as_str(),
        "generated_model_materialization_failed"
    );
    assert!(tx.tx.commit_sdk().await.is_err());
    tx.rollback().await.unwrap();
    let state = state.lock().unwrap();
    assert_eq!(
        state
            .events
            .iter()
            .filter(|event| matches!(event, Event::Query(_)))
            .count(),
        1
    );
    assert!(
        !state
            .events
            .iter()
            .any(|event| matches!(event, Event::Commit))
    );
    assert!(matches!(state.events.last(), Some(Event::Rollback)));
}

#[tokio::test]
async fn write_transaction_explicit_rollback_discards_operations() {
    let (db, state) = test_db(vec![worker_fetch("0x1", "alice")]);
    let tx = db.__eager_write().await.unwrap();
    tx.entities::<Worker>()
        .insert(WorkerCreate {
            name: "alice".into(),
        })
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    tx.rollback().await.unwrap();
    let guard = state.lock().unwrap();
    assert!(matches!(guard.events.last(), Some(Event::Rollback)));
    assert!(
        !guard
            .events
            .iter()
            .any(|event| matches!(event, Event::Commit))
    );
}

#[tokio::test]
async fn write_transaction_uncommitted_drop_releases_without_commit() {
    let (db, state) = test_db(vec![worker_fetch("0x1", "alice")]);
    let tx = db.__eager_write().await.unwrap();
    tx.entities::<Worker>()
        .insert(WorkerCreate {
            name: "alice".into(),
        })
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    drop(tx);
    let guard = state.lock().unwrap();
    assert!(
        !guard
            .events
            .iter()
            .any(|event| matches!(event, Event::Commit | Event::Rollback))
    );
}

#[tokio::test]
async fn write_transaction_error_leaves_terminal_control_with_caller() {
    let (db, state) = test_db(vec![Response::Error("insert failed".into())]);
    let tx = db.__eager_write().await.unwrap();
    let error = tx
        .entities::<Worker>()
        .insert(WorkerCreate {
            name: "alice".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.category(), crate::ErrorCategory::Provider);
    {
        let guard = state.lock().unwrap();
        assert!(
            !guard
                .events
                .iter()
                .any(|event| matches!(event, Event::Commit | Event::Rollback | Event::Close))
        );
    }
    tx.rollback().await.unwrap();
    let guard = state.lock().unwrap();
    assert!(matches!(guard.events.last(), Some(Event::Rollback)));
}

#[tokio::test]
async fn write_transaction_preflight_and_reads_share_the_open_context() {
    let (db, state) = test_db(vec![
        Response::Result(QueryResult::Documents(Vec::new())),
        Response::Result(QueryResult::Rows(vec![serde_json::json!({"$count": 0})])),
    ]);
    let tx = db.__eager_write().await.unwrap();

    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.events.len(), 1);
        assert!(matches!(guard.events[0], Event::Open(TxType::Write)));
    }
    assert!(
        tx.entities::<Worker>()
            .get_by_iid(&crate::Iid::new("0x9").unwrap())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(tx.relations::<Assignment>().count().await.unwrap(), 0);
    tx.rollback().await.unwrap();
    let guard = state.lock().unwrap();
    let opens = guard
        .events
        .iter()
        .filter(|event| matches!(event, Event::Open(_)))
        .count();
    assert_eq!(opens, 1);
    assert!(matches!(guard.events.last(), Some(Event::Rollback)));
}

#[tokio::test]
async fn sdk_models_rust_data_plane_fragment() {
    use crate::{
        AnswerCancellation, DEFAULT_DIRECT_QUERY_ATTRIBUTE_VALUES, DEFAULT_DIRECT_QUERY_BYTES,
        DEFAULT_DIRECT_QUERY_COLLECTION_MEMBERS, DEFAULT_DIRECT_QUERY_GRAPH_NODES,
        DEFAULT_DIRECT_QUERY_ITEMS, DEFAULT_DIRECT_QUERY_ROLE_PLAYERS,
        DEFAULT_DIRECT_QUERY_STATEMENTS, DEFAULT_DIRECT_QUERY_TIMEOUT_MILLISECONDS,
        DirectConnectionPolicy, QueryExecutionResourceLimits,
    };

    let cancellation = AnswerCancellation::default();
    assert!(!cancellation.is_cancelled());
    let waiter = cancellation.clone();
    let observed = tokio::spawn(async move { waiter.cancelled().await });
    cancellation.cancel();
    observed
        .await
        .expect("cancellation wakes the in-flight waiter");
    assert!(cancellation.is_cancelled());

    let effective = QueryExecutionResourceLimits::tightened(
        DEFAULT_DIRECT_QUERY_TIMEOUT_MILLISECONDS + 1,
        DEFAULT_DIRECT_QUERY_ITEMS + 1,
        DEFAULT_DIRECT_QUERY_BYTES + 1,
        DEFAULT_DIRECT_QUERY_GRAPH_NODES + 1,
        DEFAULT_DIRECT_QUERY_ATTRIBUTE_VALUES + 1,
        DEFAULT_DIRECT_QUERY_COLLECTION_MEMBERS + 1,
        DEFAULT_DIRECT_QUERY_ROLE_PLAYERS + 1,
        DEFAULT_DIRECT_QUERY_STATEMENTS + 1,
    );
    assert_eq!(
        effective,
        QueryExecutionResourceLimits {
            statements: Some(DEFAULT_DIRECT_QUERY_STATEMENTS),
            ..Default::default()
        }
    );
    let policy = DirectConnectionPolicy::new(
        "localhost:1729",
        "sdk",
        "admin",
        "secret-that-must-not-appear",
    )
    .connection_limits(effective)
    .answer_limits(effective);
    let policy_debug = format!("{policy:?}");
    assert_eq!(policy_debug, "DirectConnectionPolicy([REDACTED])");
    assert!(!policy_debug.contains("secret-that-must-not-appear"));

    // Historical-policy replay: 07.0 changed the default timeout from 30 s to 60 s.
    assert_eq!(
        QueryExecutionResourceLimits::default_for(type_bridge_orm::AnswerTransport::Proxy)
            .timeout_milliseconds
            .milliseconds(),
        Some(60_000),
    );
    let wire_limits = QueryExecutionResourceLimits {
        collect_phase_timestamps: false,
        timeout_milliseconds: type_bridge_orm::QueryTimeout::from_milliseconds(30_000),
        items: 65_536,
        bytes: 33_554_432,
        graph_nodes: 65_536,
        attribute_values: 65_536,
        collection_members: 65_536,
        role_players: 65_536,
        statements: Some(3),
    }
    .validate()
    .expect("historical policy is accepted");
    assert_eq!(effective.constrained_by(wire_limits), wire_limits);
    let dimensions = [
        (
            "timeout_milliseconds",
            wire_limits.timeout_milliseconds.milliseconds().unwrap_or(0),
        ),
        ("items", wire_limits.items),
        ("bytes", wire_limits.bytes),
        ("graph_nodes", wire_limits.graph_nodes),
        ("attribute_values", wire_limits.attribute_values),
        ("collection_members", wire_limits.collection_members),
        ("role_players", wire_limits.role_players),
        ("statements", u64::from(wire_limits.statement_limit())),
    ]
    .into_iter()
    .map(|(dimension, hard_max)| {
        json!({
            "dimension": dimension,
            "hard_max": hard_max,
            "hard_boundary": "accepted",
            "zero_tightening": "first_charge_rejected",
            "hard_plus_one": "clamped_to_hard_max"
        })
    })
    .collect::<Vec<_>>();

    let connection = json!({
        "endpoint_input": {"canonical_single_endpoint": true, "credential_free": true, "copied": true, "max_bytes": 4096},
        "database_input": {"nonempty": true, "copied": true, "max_bytes": 256},
        "credentials": {"username_nonempty": true, "username_max_bytes": 4096, "password_may_be_empty": true, "password_max_bytes": 65536, "copied_after_configuration_validation": true},
        "http_probe": {"authoritative": true, "probe_port_source": "connection_policy", "provider_version": "3.16.0-rc0", "caller_version_surface_present": false},
        "trust": {"modes": ["disabled", "native_roots", "custom_root_snapshot"], "custom_root_min_bytes": 1, "custom_root_max_bytes": 1048576, "custom_root_snapshotted_once": true, "snapshot_before_credentials": true},
        "compatibility": {"semantic_profile": "typedb-3.13.6/v1", "policy_source": "generated_package", "detected_provider_required": "3.16.0-rc0"},
        "deadline_clock": "monotonic_absolute",
        "resources_tighten_only": true,
        "configuration_rejections": {"families": ["credentials_bounds", "database_input", "endpoint_input", "package_profile", "policy_relaxation", "trust_material", "tls_mode"], "before_credentials": true, "before_network_io": true},
        "version_rejection": {"category": "unsupported_capability", "code": "provider_version_unsupported", "probe_requests": 1, "database_provider_calls": 0, "credentials_used": false},
        "diagnostics_redacted": true,
        "close_idempotent": true
    });
    let cancellation_observation = json!({
        "pre_dispatch": {"category": "cancelled", "code": "provider_cancelled", "provider_calls": 0, "partial_result": false},
        "owned_in_flight": {"category": "cancelled", "code": "provider_cancelled", "provider_await_woken": true, "rollback_completed": true, "committed_prefix": false, "published_results": 0},
        "borrowed_in_flight": {"category": "cancelled", "code": "provider_cancelled", "provider_await_woken": true, "state": "rollback_only", "first_cause_retained": true, "commit_rejected": "transaction_rollback_only", "rollback_available": true},
        "after_commit": {"committed_outcome_preserved": true, "relabeled_cancelled": false}
    });
    let limits = json!({
        "dimensions": dimensions,
        "absolute_deadline_reused": true,
        "connection_ceiling_inherited": true,
        "operation_policy_tightens_only": true,
        "representative_crossing": {"phase": "batch_prevalidation", "dimension": "items", "category": "resource_limit", "code": "batch_item_limit", "constrained_by": "operation", "provider_calls": 0, "partial_result": false},
        "owned_failure": {"rollback_completed": true, "committed_prefix": false, "published_results": 0},
        "borrowed_failure": {"state": "rollback_only", "first_limit_cause_retained": true, "rollback_available": true}
    });
    let diagnostic = json!({
        "version": 1,
        "representative": {
            "input": {"category": "invalid_input", "code": "range_constraint_violation", "path": [{"kind": "type", "value": "entity:person"}, {"kind": "field", "value": "person:val_constrained"}], "details": {"actual": {"kind": "signed", "value": "81"}, "maximum": {"kind": "signed", "value": "80"}}},
            "provider": {"category": "provider", "code": "provider_operation_failed", "path": [{"kind": "argument", "value": "batch"}], "details": {"operation": {"kind": "provider_operation", "value": "write"}}},
            "hydration": {"category": "integrity", "code": "provider_hydration_failed", "path": [{"kind": "type", "value": "entity:person"}, {"kind": "field", "value": "person:identifier"}], "details": {"expected": {"kind": "value_type", "value": "string"}, "actual": {"kind": "value_type", "value": "long"}}},
            "commit_unknown": {"category": "transaction", "code": "commit_outcome_unknown", "path": [{"kind": "argument", "value": "transaction"}], "details": {"outcome": {"kind": "commit_outcome", "value": "unknown"}}, "rollback_attempted": false},
            "close": {"category": "provider", "code": "provider_operation_failed", "path": [{"kind": "argument", "value": "resource"}], "details": {"operation": {"kind": "provider_operation", "value": "close"}}, "handle_retained_for_retry": true}
        },
        "provider_text_exposed": false,
        "secrets_exposed": false,
        "deterministic_field_order": true
    });

    publish_models_data_fragment(vec![
        json!({"observation": connection, "observation_ref": "complete_connection_policy", "outcome": "passed", "proof_kind": "direct_runtime", "test_id": "transaction::tests::sdk_models_rust_data_plane_fragment"}),
        json!({"observation": cancellation_observation, "observation_ref": "data_operation_cancellation", "outcome": "passed", "proof_kind": "direct_runtime", "test_id": "transaction::tests::sdk_models_rust_data_plane_fragment"}),
        json!({"observation": limits, "observation_ref": "data_operation_resource_limits", "outcome": "passed", "proof_kind": "direct_runtime", "test_id": "transaction::tests::sdk_models_rust_data_plane_fragment"}),
        json!({"observation": diagnostic, "observation_ref": "data_operation_structured_diagnostic", "outcome": "passed", "proof_kind": "diagnostic", "test_id": "transaction::tests::sdk_models_rust_data_plane_fragment"}),
    ]);
}

#[tokio::test]
async fn rollback_keep_accepts_more_work_and_commit() {
    let (db, state) = test_db(vec![worker_fetch("0x1", "alice")]);
    let mut tx = db.__eager_write().await.unwrap();
    tx.rollback_keep().await.unwrap();
    tx.entities::<Worker>()
        .insert(WorkerCreate {
            name: "alice".into(),
        })
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    tx.commit().await.unwrap();
    let events = &state.lock().unwrap().events;
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Open(_)))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Rollback))
            .count(),
        1
    );
    assert!(matches!(events.last(), Some(Event::Commit)));
}

/// Every statement an explanation lists, in program order.
fn explained_statements(program: &crate::plan::ExecutionProgramExplanation) -> Vec<String> {
    use crate::plan::ExplainedStep;
    program
        .steps
        .iter()
        .flat_map(|step| match step {
            ExplainedStep::Bound { plan, .. } => plan.statements.clone(),
            other => panic!("a manager read explains bound steps: {other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn transaction_manager_reads_send_their_explained_database_manager_program() {
    let count = || Response::Result(QueryResult::Rows(vec![json!({"$count": 0})]));
    let none = || Response::Result(QueryResult::Documents(vec![]));
    let (db, state) = test_db(vec![count(), none(), count(), none()]);
    let tx = db.__eager_write().await.unwrap();
    let workers = tx.entities::<Worker>();
    let assignments = tx.relations::<Assignment>();
    let programs = [
        workers.explain().count().unwrap(),
        workers.explain().all().unwrap(),
        assignments.explain().count().unwrap(),
        assignments.explain().all().unwrap(),
    ];
    // The same calls on the database manager explain the same statements.
    for (program, database) in programs.iter().zip([
        db.entities::<Worker>().explain().count().unwrap(),
        db.entities::<Worker>().explain().all().unwrap(),
        db.relations::<Assignment>().explain().count().unwrap(),
        db.relations::<Assignment>().explain().all().unwrap(),
    ]) {
        assert_eq!(
            explained_statements(program),
            explained_statements(&database)
        );
    }
    assert_eq!(
        state.lock().unwrap().events,
        vec![Event::Open(TxType::Write)]
    );

    assert_eq!(workers.count().await.unwrap(), 0);
    assert!(workers.all().await.unwrap().is_empty());
    assert_eq!(assignments.count().await.unwrap(), 0);
    assert!(assignments.all().await.unwrap().is_empty());
    let sent = state
        .lock()
        .unwrap()
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Query(query) => Some(query.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sent,
        programs
            .iter()
            .flat_map(explained_statements)
            .collect::<Vec<_>>()
    );
    tx.rollback().await.unwrap();
}
