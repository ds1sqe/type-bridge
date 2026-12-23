#[path = "support/allocations.rs"]
mod allocations;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use type_bridge_contract::error_code::ErrorCategory;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::projection::{
    BindingTarget, ProjectedModelForm, ProjectionConfig, ProjectionHandler,
};
use type_bridge_contract::schema::{DocumentId, OwnsFactId};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, QueryResult, TransactionOps};
use type_bridge_orm::{
    ClassifiedCommitError, CommitFailureCertainty, Database, DatabaseConnectionAuthority,
    GivenRowsSpec, InstalledRuntimeProjection, OrmError, ProjectedAttributeValue, ProjectedCreate,
    ProjectedCrudExecutor, ProjectedReference, ProjectedThing, TxType,
};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

const SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  email: { value: string }
  nickname: { value: string }
entities:
  actor:
    abstract: true
  person:
    sub: actor
    owns:
      identifier: { key: true }
      email: { card: 1 }
      nickname: { card: { min: 0 } }
relations:
  membership:
    relates:
      member: { card: 1 }
  event:
    owns:
      identifier: { key: true }
      email: { card: 1 }
plays:
  actor:
    membership: [member]
  event:
    membership: [member]
"#;

const ORDERED_SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  tag: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
      tag:
        ordered: true
        distinct: true
        card: { min: 0 }
relations:
  collaboration:
    relates:
      participant:
        ordered: true
        distinct: true
        card: { min: 0 }
plays:
  person:
    collaboration: [participant]
"#;

#[derive(Debug, Default)]
struct RecordingState {
    opens: Vec<TxType>,
    queries: Vec<String>,
    query_modes: Vec<&'static str>,
    given_rows: Vec<GivenRowsSpec>,
    commits: usize,
    rollbacks: usize,
    closes: usize,
}

enum RecordingResponse {
    Deferred(tokio::sync::oneshot::Receiver<Result<QueryResult, OrmError>>),
    Result(QueryResult),
    Error(&'static str),
    Cancel(
        type_bridge_orm::session::backend::AnswerCancellation,
        QueryResult,
    ),
}

#[derive(Clone, Copy)]
enum CommitBehavior {
    Success,
    Failure(CommitFailureCertainty, &'static str),
}

struct RecordingBackend {
    given_enabled: bool,
    given_transport_enabled: bool,
    responses: Arc<Mutex<VecDeque<RecordingResponse>>>,
    state: Arc<Mutex<RecordingState>>,
    commit: CommitBehavior,
}

impl RecordingBackend {
    fn new(
        responses: Vec<RecordingResponse>,
        commit: CommitBehavior,
    ) -> (Self, Arc<Mutex<RecordingState>>) {
        let state = Arc::new(Mutex::new(RecordingState::default()));
        (
            Self {
                given_enabled: false,
                given_transport_enabled: true,
                responses: Arc::new(Mutex::new(responses.into())),
                state: Arc::clone(&state),
                commit,
            },
            state,
        )
    }
}

impl DriverBackend for RecordingBackend {
    fn server_version(&self) -> Option<type_bridge_core_lib::version::Version> {
        self.given_enabled
            .then(|| type_bridge_core_lib::version::Version::new(3, 13, 6))
    }

    fn supports_given_rows(&self) -> bool {
        self.given_enabled
    }

    fn open_transaction(
        &self,
        _database: &str,
        tx_type: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        self.state.lock().unwrap().opens.push(tx_type);
        let transaction = RecordingTransaction {
            responses: Arc::clone(&self.responses),
            state: Arc::clone(&self.state),
            commit: self.commit,
            given_transport_enabled: self.given_transport_enabled,
        };
        Box::pin(async move { Ok(Box::new(transaction) as Box<dyn TransactionOps>) })
    }

    fn is_open(&self) -> bool {
        true
    }
}

struct RecordingTransaction {
    given_transport_enabled: bool,
    responses: Arc<Mutex<VecDeque<RecordingResponse>>>,
    state: Arc<Mutex<RecordingState>>,
    commit: CommitBehavior,
}

impl RecordingTransaction {
    fn next_response(&self) -> RecordingResponse {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("the projected CRUD test issued an unexpected provider query")
    }
}

impl TransactionOps for RecordingTransaction {
    fn supports_given_rows(&self) -> bool {
        self.given_transport_enabled
    }

    fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.state.lock().unwrap().query_modes.push("legacy");
        self.state.lock().unwrap().queries.push(typeql.to_owned());
        let response = self.next_response();
        Box::pin(response_result(response))
    }

    fn query_canonical(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.state.lock().unwrap().query_modes.push("canonical");
        self.state.lock().unwrap().queries.push(typeql.to_owned());
        let response = self.next_response();
        Box::pin(response_result(response))
    }

    fn query_with_rows(
        &mut self,
        typeql: &str,
        rows: GivenRowsSpec,
    ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        let mut state = self.state.lock().unwrap();
        state.query_modes.push("given");
        state.queries.push(typeql.to_owned());
        state.given_rows.push(rows);
        drop(state);
        let response = self.next_response();
        Box::pin(response_result(response))
    }

    fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { panic!("projected CRUD used the lossy commit path") })
    }

    fn commit_classified(&mut self) -> BoxFuture<'_, Result<(), ClassifiedCommitError>> {
        self.state.lock().unwrap().commits += 1;
        let behavior = self.commit;
        Box::pin(async move {
            match behavior {
                CommitBehavior::Success => Ok(()),
                CommitBehavior::Failure(certainty, message) => Err(ClassifiedCommitError::Driver {
                    certainty,
                    message: message.to_owned(),
                }),
            }
        })
    }

    fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.lock().unwrap().rollbacks += 1;
        Box::pin(async { Ok(()) })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.lock().unwrap().closes += 1;
        Box::pin(async { Ok(()) })
    }
}

async fn response_result(response: RecordingResponse) -> Result<QueryResult, OrmError> {
    match response {
        RecordingResponse::Deferred(reply) => reply.await.expect("provider reply"),
        RecordingResponse::Cancel(cancellation, result) => {
            cancellation.cancel();
            Ok(result)
        }
        RecordingResponse::Result(result) => Ok(result),
        RecordingResponse::Error(message) => Err(OrmError::QueryExecution(message.to_owned())),
    }
}

fn installed() -> InstalledRuntimeProjection {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("projected-crud.yaml").unwrap(), SCHEMA)])
            .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let projection = project(
        &resolved,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &[ProjectionHandler::python_v1()],
        &[],
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(projection).unwrap()
}

fn installed_ordered() -> InstalledRuntimeProjection {
    installed_ordered_with_schema(ORDERED_SCHEMA)
}

fn installed_ordered_with_schema(schema: &str) -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("projected-crud-ordered.yaml").unwrap(),
        schema,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let projection = project(
        &resolved,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &[ProjectionHandler::python_v2()],
        &[],
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(projection).unwrap()
}

fn type_id(kind: TypeKind, label: &str) -> TypeId {
    TypeId::new(kind, label).unwrap()
}

fn field(owner: &TypeId, attribute: &str) -> OwnsFactId {
    OwnsFactId::new(owner.clone(), AttributeId::new(attribute).unwrap()).unwrap()
}

fn string_value(
    installed: &InstalledRuntimeProjection,
    attribute: &str,
    value: &str,
) -> ProjectedAttributeValue {
    ProjectedAttributeValue::try_new(
        installed,
        type_id(TypeKind::Attribute, attribute),
        CanonicalValue::String(CanonicalString::new(value).unwrap()),
    )
    .unwrap()
}

fn person_create(installed: &InstalledRuntimeProjection) -> ProjectedCreate {
    let person = type_id(TypeKind::Entity, "person");
    ProjectedCreate::try_new(
        installed,
        person.clone(),
        vec![
            (
                field(&person, "identifier"),
                vec![string_value(installed, "identifier", "ada")],
            ),
            (
                field(&person, "email"),
                vec![string_value(installed, "email", "ada@example.test")],
            ),
        ],
        vec![],
    )
    .unwrap()
}

fn ordered_person_create(
    installed: &InstalledRuntimeProjection,
    tags: &[&str],
) -> Result<ProjectedCreate, type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic> {
    let person = type_id(TypeKind::Entity, "person");
    ProjectedCreate::try_new(
        installed,
        person.clone(),
        vec![
            (
                field(&person, "identifier"),
                vec![string_value(installed, "identifier", "data-ada")],
            ),
            (
                field(&person, "tag"),
                tags.iter()
                    .map(|tag| string_value(installed, "tag", tag))
                    .collect(),
            ),
        ],
        vec![],
    )
}

fn ordered_collaboration_create(
    installed: &InstalledRuntimeProjection,
) -> Result<ProjectedCreate, type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic> {
    let collaboration = type_id(TypeKind::Relation, "collaboration");
    let person = type_id(TypeKind::Entity, "person");
    ProjectedCreate::try_new(
        installed,
        collaboration,
        vec![],
        vec![(
            RoleId::new("collaboration", "participant").unwrap(),
            ["0x10", "0x11"]
                .into_iter()
                .map(|iid| {
                    ProjectedReference::try_new(
                        installed,
                        person.clone(),
                        Some(iid.to_owned()),
                        vec![],
                    )
                    .unwrap()
                })
                .collect(),
        )],
    )
}

fn membership_create(installed: &InstalledRuntimeProjection) -> ProjectedCreate {
    membership_create_for_player(installed, "person")
}

fn membership_create_for_player(
    installed: &InstalledRuntimeProjection,
    player_type: &str,
) -> ProjectedCreate {
    let membership = type_id(TypeKind::Relation, "membership");
    let player = type_id(TypeKind::Entity, player_type);
    let reference =
        ProjectedReference::try_new(installed, player, Some("0x10".into()), vec![]).unwrap();
    ProjectedCreate::try_new(
        installed,
        membership,
        vec![],
        vec![(
            RoleId::new("membership", "member").unwrap(),
            vec![reference],
        )],
    )
    .unwrap()
}

fn membership_create_for_relation_player(
    installed: &InstalledRuntimeProjection,
) -> ProjectedCreate {
    let membership = type_id(TypeKind::Relation, "membership");
    let player = type_id(TypeKind::Relation, "event");
    let reference =
        ProjectedReference::try_new(installed, player, Some("0x11".into()), vec![]).unwrap();
    ProjectedCreate::try_new(
        installed,
        membership,
        vec![],
        vec![(
            RoleId::new("membership", "member").unwrap(),
            vec![reference],
        )],
    )
    .unwrap()
}

fn membership_create_with_reference(
    installed: &InstalledRuntimeProjection,
    reference: ProjectedReference,
) -> ProjectedCreate {
    ProjectedCreate::try_new(
        installed,
        type_id(TypeKind::Relation, "membership"),
        vec![],
        vec![(
            RoleId::new("membership", "member").unwrap(),
            vec![reference],
        )],
    )
    .unwrap()
}

fn retained_complete_reference(
    installed: &InstalledRuntimeProjection,
    thing: &ProjectedThing,
) -> ProjectedReference {
    let visible = thing.try_to_reference(installed).unwrap();
    ProjectedReference::try_new_with_origin_carrier(
        installed,
        visible.type_id().clone(),
        visible.iid().map(str::to_owned),
        visible
            .keys()
            .iter()
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect(),
        thing.origin_carrier(),
    )
    .unwrap()
}

fn retained_reference_facade(
    installed: &InstalledRuntimeProjection,
    visible: &ProjectedReference,
) -> ProjectedReference {
    ProjectedReference::try_new_with_origin_carrier(
        installed,
        visible.type_id().clone(),
        visible.iid().map(str::to_owned),
        visible
            .keys()
            .iter()
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect(),
        visible.origin_carrier(),
    )
    .unwrap()
}

fn person_document(iid: &str) -> serde_json::Value {
    serde_json::json!({
        "_iid": iid,
        "_type": "person",
        "attributes": {
            "identifier": "ada",
            "email": "ada@example.test"
        }
    })
}

fn membership_document(iid: &str) -> serde_json::Value {
    serde_json::json!({
        "_iid": iid,
        "_type": "membership",
        "attributes": {},
        "_role_0_players":[{"_iid":"0x10", "_type":"person", "attributes":{
            "identifier": "ada",
            "email": "ada@example.test"
        }}]
    })
}

fn membership_with_relation_player_document(iid: &str) -> serde_json::Value {
    serde_json::json!({
        "_iid": iid,
        "_type": "membership",
        "attributes": {},
        "_role_0_players":[{"_iid":"0x11", "_type":"event", "attributes":{
            "identifier": "event-key",
            "email": "event@example.test"
        }}]
    })
}

fn event_document(iid: &str) -> serde_json::Value {
    serde_json::json!({
        "_iid": iid,
        "_type": "event",
        "attributes": {
            "identifier": "event-key",
            "email": "event@example.test"
        }
    })
}

fn documents(values: Vec<serde_json::Value>) -> RecordingResponse {
    RecordingResponse::Result(QueryResult::Documents(values))
}

fn ordered_collaboration_document(iids: &[&str]) -> serde_json::Value {
    serde_json::json!({
        "_iid": "0x20", "_type": "collaboration", "attributes": {},
        "_role_0_players":[{"_iid":iids[0], "_type":"person", "attributes":{"identifier": "person-key"}}]
    })
}

#[tokio::test]
async fn ordered_distinct_duplicates_fail_before_provider_io() {
    let installed = installed_ordered();
    let (backend, state) = RecordingBackend::new(vec![], CommitBehavior::Success);
    let database = Database::with_backend(Box::new(backend), "test");

    let diagnostic = async {
        let create = ordered_person_create(&installed, &["analyst", "analyst"])?;
        ProjectedCrudExecutor::new(&installed)
            .insert_entity(&database, &create)
            .await
    }
    .await
    .unwrap_err();

    assert_eq!(diagnostic.category(), ErrorCategory::InvalidInput);
    assert_eq!(diagnostic.code().as_str(), "ordered_distinct_duplicate");

    let person = type_id(TypeKind::Entity, "person");
    let duplicate_player =
        ProjectedReference::try_new(&installed, person.clone(), Some("0x10".into()), vec![])
            .unwrap();
    let diagnostic = async {
        let create = ProjectedCreate::try_new(
            &installed,
            type_id(TypeKind::Relation, "collaboration"),
            vec![],
            vec![(
                RoleId::new("collaboration", "participant").unwrap(),
                vec![duplicate_player.clone(), duplicate_player],
            )],
        )?;
        ProjectedCrudExecutor::new(&installed)
            .insert_relation(&database, &create)
            .await
    }
    .await
    .unwrap_err();

    assert_eq!(diagnostic.category(), ErrorCategory::InvalidInput);
    assert_eq!(diagnostic.code().as_str(), "ordered_distinct_duplicate");
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.queries.is_empty());
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
    assert_eq!(state.closes, 0);
}

#[tokio::test]
async fn nonempty_ordered_collections_are_refused_before_provider_io() {
    let installed = installed_ordered();
    for create in [
        ordered_person_create(&installed, &["analyst", "mathematician"]).unwrap(),
        ordered_collaboration_create(&installed).unwrap(),
    ] {
        let (backend, state) = RecordingBackend::new(vec![], CommitBehavior::Success);
        let database = Database::with_backend(Box::new(backend), "test");
        let executor = ProjectedCrudExecutor::new(&installed);
        let error = if create.type_id().kind() == TypeKind::Entity {
            executor
                .insert_entity(&database, &create)
                .await
                .unwrap_err()
        } else {
            executor
                .insert_relation(&database, &create)
                .await
                .unwrap_err()
        };
        assert_eq!(error.category(), ErrorCategory::UnsupportedCapability);
        assert_eq!(
            error.code().as_str(),
            "query_plan_ordered_collection_unsupported"
        );
        let state = state.lock().unwrap();
        assert!(state.opens.is_empty());
        assert!(state.queries.is_empty());
        assert_eq!(state.commits, 0);
    }
}

#[tokio::test]
async fn empty_ordered_ownership_insert_and_update_use_one_native_plan() {
    let installed = installed_ordered();
    let create = ordered_person_create(&installed, &[]).unwrap();
    let document = serde_json::json!({
        "_iid": "0x10", "_type": "person",
        "attributes": {"identifier": "data-ada"}
    });
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![document.clone()]), documents(vec![document])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let executor = ProjectedCrudExecutor::new(&installed);
    let inserted = executor
        .insert_entity(&database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert!(inserted.fields()[&field(create.type_id(), "tag")].is_empty());
    let updated = executor
        .update_entity(&database, "0x10", &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert!(updated.fields()[&field(create.type_id(), "tag")].is_empty());
    let state = state.lock().unwrap();
    assert_eq!(state.opens, [TxType::Write, TxType::Write]);
    assert_eq!(state.queries.len(), 2);
    assert!(
        state
            .queries
            .iter()
            .all(|query| query.contains("fetch") && !query.contains("has tag"))
    );
    assert_eq!(state.commits, 2);
}

#[tokio::test]
async fn empty_ordered_role_insert_update_and_read_use_native_plans() {
    let schema = ORDERED_SCHEMA
        .replace(
            "      participant:\n",
            "      anchor: { card: { min: 0, max: 1 } }\n      participant:\n",
        )
        .replace(
            "collaboration: [participant]",
            "collaboration: [anchor, participant]",
        );
    let installed = installed_ordered_with_schema(&schema);
    let player = ProjectedReference::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        Some("0x10".into()),
        vec![],
    )
    .unwrap();
    let relation = type_id(TypeKind::Relation, "collaboration");
    let role = RoleId::new("collaboration", "participant").unwrap();
    let create = ProjectedCreate::try_new(
        &installed,
        relation.clone(),
        vec![],
        vec![
            (
                RoleId::new("collaboration", "anchor").unwrap(),
                vec![player],
            ),
            (role.clone(), vec![]),
        ],
    )
    .unwrap();
    let document = serde_json::json!({"_iid": "0x20", "_type": "collaboration", "attributes": {},
        "_role_0_players":[{"_iid":"0x10", "_type":"person", "attributes":{"identifier": "ada"}}],
        "_role_1_players":[]});
    let (backend, state) = RecordingBackend::new(
        vec![
            documents(vec![document.clone()]),
            documents(vec![document.clone()]),
            documents(vec![document]),
        ],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let executor = ProjectedCrudExecutor::new(&installed);
    let inserted = executor
        .insert_relation(&database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert!(inserted.roles()[&role].is_empty());
    let updated = executor
        .update_relation(&database, "0x20", &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert!(updated.roles()[&role].is_empty());
    let fetched = executor
        .get_relation_by_iid(&database, &relation, "0x20")
        .await
        .unwrap()
        .unwrap();
    assert!(fetched.roles()[&role].is_empty());
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 3);
    assert_eq!(state.query_modes, ["canonical"; 3]);
    assert_eq!(state.commits, 2);
}

#[tokio::test]
async fn single_relation_writes_refuse_stale_ordered_players_and_preserve_transaction_failure() {
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::session::backend::AnswerCancellation;
    let schema = ORDERED_SCHEMA
        .replace(
            "  collaboration:\n    relates:\n",
            "  collaboration:\n    owns:\n      identifier: { key: true }\n    relates:\n      anchor: { card: { min: 0, max: 1 } }\n",
        )
        .replace("collaboration: [participant]", "collaboration: [anchor, participant]");
    let installed = installed_ordered_with_schema(&schema);
    let relation = type_id(TypeKind::Relation, "collaboration");
    let player = ProjectedReference::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        Some("0x10".into()),
        vec![],
    )
    .unwrap();
    let create = ProjectedCreate::try_new(
        &installed,
        relation.clone(),
        vec![(
            field(&relation, "identifier"),
            vec![string_value(&installed, "identifier", "team")],
        )],
        vec![
            (
                RoleId::new("collaboration", "anchor").unwrap(),
                vec![player],
            ),
            (RoleId::new("collaboration", "participant").unwrap(), vec![]),
        ],
    )
    .unwrap();
    let document = serde_json::json!({
        "_iid": "0x20", "_type": "collaboration", "attributes": {"identifier": "team"},
        "_role_0_players":[{"_iid":"0x10", "_type":"person", "attributes":{"identifier": "ada"}}],
        "_role_1_players":[{"_iid":"0x11", "_type":"person", "attributes":{"identifier": "bob"}}]
    });
    for operation in [
        "update",
        "controlled_update",
        "put",
        "controlled_put",
        "delete_returning",
    ] {
        for borrowed in [false, true] {
            let mut responses = Vec::new();
            responses.push(documents(vec![document.clone()]));
            if operation == "delete_returning" {
                responses.push(RecordingResponse::Result(QueryResult::Ok));
            }
            let (mut backend, state) = RecordingBackend::new(responses, CommitBehavior::Success);
            backend.given_enabled = true;
            let database = Database::with_backend(Box::new(backend), "stale-ordered-role");
            let executor = ProjectedCrudExecutor::new(&installed);
            let failure = if borrowed {
                let transaction = database.transaction_context(TxType::Write).await.unwrap();
                let failure = match operation {
                    "update" => executor
                        .update_relation_in_transaction(&transaction, "0x20", &create)
                        .await
                        .map(|_| ()),
                    "controlled_update" => executor
                        .update_relation_in_transaction_controlled(
                            &transaction,
                            "0x20",
                            &create,
                            QueryExecutionResourceLimits::default(),
                            AnswerCancellation::default(),
                        )
                        .await
                        .map(|_| ()),
                    "controlled_put" => executor
                        .put_relation_in_transaction_controlled(
                            &transaction,
                            &create,
                            QueryExecutionResourceLimits::default(),
                            AnswerCancellation::default(),
                        )
                        .await
                        .map(|_| ()),
                    "put" => executor
                        .put_relation_in_transaction(&transaction, &create)
                        .await
                        .map(|_| ()),
                    _ => executor
                        .delete_relation_by_iid_returning_in_transaction(
                            &transaction,
                            &relation,
                            "0x20",
                        )
                        .await
                        .map(|_| ()),
                }
                .unwrap_err();
                assert_eq!(
                    transaction.lifecycle_state().await,
                    type_bridge_orm::session::TransactionContextState::RollbackOnly
                );
                {
                    let state = state.lock().unwrap();
                    assert_eq!((state.commits, state.rollbacks), (0, 0));
                }
                let next_read = executor
                    .count_relations_in_transaction(&transaction, &relation)
                    .await
                    .unwrap_err();
                assert_eq!(next_read, failure);
                let next_write = executor
                    .put_relation_in_transaction(&transaction, &create)
                    .await
                    .unwrap_err();
                assert_eq!(next_write, failure);
                let next_delete = executor
                    .delete_relation_by_iid_in_transaction_controlled(
                        &transaction,
                        &relation,
                        "0x20",
                        QueryExecutionResourceLimits::default(),
                        AnswerCancellation::default(),
                    )
                    .await
                    .unwrap_err();
                assert_eq!(next_delete, failure);
                assert_eq!(transaction.commit_sdk().await.unwrap_err(), failure);
                transaction.rollback().await.unwrap();
                failure
            } else {
                match operation {
                    "update" => executor
                        .update_relation(&database, "0x20", &create)
                        .await
                        .map(|_| ()),
                    "controlled_update" => executor
                        .update_relation_controlled(
                            &database,
                            "0x20",
                            &create,
                            QueryExecutionResourceLimits::default(),
                            AnswerCancellation::default(),
                        )
                        .await
                        .map(|_| ()),
                    "controlled_put" => executor
                        .put_relation_controlled(
                            &database,
                            &create,
                            QueryExecutionResourceLimits::default(),
                            AnswerCancellation::default(),
                        )
                        .await
                        .map(|_| ()),
                    "put" => executor.put_relation(&database, &create).await.map(|_| ()),
                    _ => executor
                        .delete_relation_by_iid_returning(&database, &relation, "0x20")
                        .await
                        .map(|_| ()),
                }
                .unwrap_err()
            };
            assert_eq!(failure.category(), ErrorCategory::ResultDecode);
            assert_eq!(
                failure.code().as_str(),
                "query_plan_hydration_ordered_role",
                "{operation} borrowed={borrowed}"
            );
            let state = state.lock().unwrap();
            let calls = if operation == "delete_returning" {
                2
            } else {
                1
            };
            assert_eq!(
                state.queries.len(),
                calls,
                "{operation} borrowed={borrowed}"
            );
            let modes = match operation {
                "put" | "controlled_put" | "update" | "controlled_update" => vec!["given"],
                "delete_returning" => vec!["canonical", "canonical"],
                _ => vec!["canonical"],
            };
            assert_eq!(state.query_modes, modes, "{operation} borrowed={borrowed}");
            assert_eq!((state.commits, state.rollbacks), (0, 1));
        }
    }
}

#[tokio::test]
async fn populated_ordered_provider_role_is_refused_during_native_hydration() {
    let installed = installed_ordered();
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![ordered_collaboration_document(&[
            "0x10", "0x10",
        ])])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let diagnostic = ProjectedCrudExecutor::new(&installed)
        .get_relation_by_iid(
            &database,
            &type_id(TypeKind::Relation, "collaboration"),
            "0x20",
        )
        .await
        .unwrap_err();

    assert_eq!(diagnostic.category(), ErrorCategory::ResultDecode);
    assert_eq!(
        diagnostic.code().as_str(),
        "query_plan_hydration_ordered_role"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.opens, [TxType::Read]);
    assert_eq!(state.queries.len(), 1);
    assert_eq!(state.closes, 1);
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn stale_entity_update_returns_an_empty_write_result() {
    let installed = installed();
    let create = person_create(&installed);
    let (backend, state) = RecordingBackend::new(
        // The update plan matched no IID.
        vec![documents(vec![])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let result = ProjectedCrudExecutor::new(&installed)
        .update_entity(&database, "0x10", &create)
        .await
        .unwrap();

    assert_eq!(result.count(), 0);
    assert!(result.items().is_empty());
    assert!(result.item().is_none());
    let state = state.lock().unwrap();
    assert_eq!(state.opens, [TxType::Write]);
    assert_eq!(state.queries.len(), 1);
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
    assert_eq!(state.closes, 0);
}

#[tokio::test]
async fn hydration_failure_after_insert_rolls_back_and_redacts_provider_shape() {
    let installed = installed();
    let create = person_create(&installed);
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![serde_json::json!({
            "_iid": "0x10",
            "_type": "person",
            "attributes": {"identifier": "ada"}
        })])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let diagnostic = ProjectedCrudExecutor::new(&installed)
        .insert_entity(&database, &create)
        .await
        .unwrap_err();

    assert_eq!(diagnostic.category(), ErrorCategory::Integrity);
    assert_eq!(diagnostic.code().as_str(), "query_remote_document_value");
    let rendered = format!("{diagnostic:?} {diagnostic}");
    assert!(!rendered.contains("email"));
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 1);
}

#[tokio::test]
async fn relation_insert_hydrates_every_answered_root_before_commit() {
    let installed = installed();
    let create = membership_create(&installed);
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![
            membership_document("0x20"),
            membership_document("0x21"),
        ])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let result = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&database, &create)
        .await
        .unwrap();

    assert_eq!(result.count(), 2);
    assert!(result.item().is_none());
    assert_eq!(
        result
            .items()
            .iter()
            .map(|item| item.iid())
            .collect::<Vec<_>>(),
        ["0x20", "0x21"]
    );
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
    assert!(state.queries[0].contains("insert") && state.queries[0].contains("membership"));
    // The relation's own fetch is the hydration read; nothing follows it.
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("isa! $PlanFetchType"));
}

#[tokio::test]
async fn abstract_nominal_role_reference_resolves_one_exact_concrete_player() {
    let installed = installed();
    let create = membership_create_for_player(&installed, "actor");
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![membership_document("0x20")])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let relation = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");

    assert_eq!(relation.iid(), "0x20");
    let member = RoleId::new("membership", "member").unwrap();
    let player = &relation.roles()[&member][0];
    assert_eq!(player.exact_form(), Some(ProjectedModelForm::Complete));
    assert_eq!(player.keys().len(), 1);
    assert_eq!(player.fields().len(), 3);
    assert_eq!(
        player.fields()[&field(&type_id(TypeKind::Entity, "person"), "email")][0].value(),
        &CanonicalValue::String(CanonicalString::new("ada@example.test").unwrap())
    );
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("isa! person"));
    assert!(!state.queries[0].contains("isa! actor"));
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn relation_role_player_resolves_inside_the_write_by_strict_identity() {
    let installed = installed();
    let create = membership_create_for_relation_player(&installed);
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![membership_with_relation_player_document(
            "0x20",
        )])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let relation = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");

    assert_eq!(relation.iid(), "0x20");
    let member = RoleId::new("membership", "member").unwrap();
    let player = &relation.roles()[&member][0];
    assert_eq!(player.exact_form(), Some(ProjectedModelForm::Reference));
    assert!(player.fields().is_empty());
    assert_eq!(player.keys().len(), 1);
    assert_eq!(
        player.keys()[&field(&type_id(TypeKind::Relation, "event"), "identifier")].value(),
        &CanonicalValue::String(CanonicalString::new("event-key").unwrap())
    );
    assert!(player.reference().origin_carrier().is_some());
    let state = state.lock().unwrap();
    // The reference resolves inside the write: no lookup precedes it.
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("$player1 isa! event"));
    assert!(state.queries[0].contains("$player1 iid 0x11"));
    assert!(!state.queries[0].contains("$player1 isa event"));
    assert!(state.queries[0].contains("insert"));
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn provider_origin_reference_is_rejected_for_another_database_before_io() {
    let installed = installed();
    let membership = type_id(TypeKind::Relation, "membership");
    let role = RoleId::new("membership", "member").unwrap();
    let (source_backend, _source_state) = RecordingBackend::new(
        vec![documents(vec![membership_document("0x20")])],
        CommitBehavior::Success,
    );
    let source_database = Database::with_backend(Box::new(source_backend), "source");
    let hydrated = ProjectedCrudExecutor::new(&installed)
        .get_relation_by_iid(&source_database, &membership, "0x20")
        .await
        .unwrap()
        .unwrap();
    let reference = hydrated.roles().get(&role).unwrap()[0].reference().clone();
    let create = ProjectedCreate::try_new(
        &installed,
        membership,
        vec![],
        vec![(role, vec![reference])],
    )
    .unwrap();

    let (target_backend, target_state) = RecordingBackend::new(vec![], CommitBehavior::Success);
    let target_database = Database::with_backend(Box::new(target_backend), "target");
    let diagnostic = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&target_database, &create)
        .await
        .unwrap_err();

    assert_eq!(diagnostic.category(), ErrorCategory::InvalidInput);
    assert_eq!(diagnostic.code().as_str(), "reference_database_mismatch");
    let state = target_state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.queries.is_empty());
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn retained_complete_entity_origin_accepts_same_database_and_fences_foreign_before_io() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let authority = DatabaseConnectionAuthority::isolated();
    let (source_backend, source_state) = RecordingBackend::new(
        vec![documents(vec![person_document("0x10")])],
        CommitBehavior::Success,
    );
    let source_database =
        Database::with_backend_authority(Box::new(source_backend), "shared", authority.clone());
    let hydrated = ProjectedCrudExecutor::new(&installed)
        .get_entity_by_iid(&source_database, &person, "0x10")
        .await
        .unwrap()
        .unwrap();
    let reference = retained_complete_reference(&installed, &hydrated);
    assert_eq!(
        format!("{:?}", reference.origin_carrier().unwrap()),
        "ProjectedReferenceOrigin([REDACTED])"
    );
    let create = membership_create_with_reference(&installed, reference);

    let (same_backend, same_state) = RecordingBackend::new(
        vec![documents(vec![membership_document("0x20")])],
        CommitBehavior::Success,
    );
    let same_database =
        Database::with_backend_authority(Box::new(same_backend), "shared", authority);
    let created = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&same_database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(created.iid(), "0x20");
    {
        let state = same_state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Write]);
        assert_eq!(state.queries.len(), 1);
        assert_eq!(state.commits, 1);
        assert_eq!(state.rollbacks, 0);
    }

    let (foreign_backend, foreign_state) = RecordingBackend::new(vec![], CommitBehavior::Success);
    let foreign_database = Database::with_backend(Box::new(foreign_backend), "shared");
    let diagnostic = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&foreign_database, &create)
        .await
        .unwrap_err();
    assert_eq!(diagnostic.category(), ErrorCategory::InvalidInput);
    assert_eq!(diagnostic.code().as_str(), "reference_database_mismatch");
    let state = foreign_state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.queries.is_empty());
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
    assert_eq!(source_state.lock().unwrap().closes, 1);
}

#[tokio::test]
async fn retained_relation_reference_facade_fences_foreign_database_before_io() {
    let installed = installed();
    let event = type_id(TypeKind::Relation, "event");
    let (source_backend, _source_state) = RecordingBackend::new(
        vec![documents(vec![event_document("0x11")])],
        CommitBehavior::Success,
    );
    let source_database = Database::with_backend(Box::new(source_backend), "source");
    let hydrated = ProjectedCrudExecutor::new(&installed)
        .get_relation_by_iid(&source_database, &event, "0x11")
        .await
        .unwrap()
        .unwrap();
    let projected = hydrated.try_to_reference(&installed).unwrap();
    let retained = retained_reference_facade(&installed, &projected);
    let create = membership_create_with_reference(&installed, retained);

    let (target_backend, target_state) = RecordingBackend::new(vec![], CommitBehavior::Success);
    let target_database = Database::with_backend(Box::new(target_backend), "target");
    let diagnostic = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&target_database, &create)
        .await
        .unwrap_err();

    assert_eq!(diagnostic.category(), ErrorCategory::InvalidInput);
    assert_eq!(diagnostic.code().as_str(), "reference_database_mismatch");
    let state = target_state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.queries.is_empty());
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn borrowed_origin_is_preserved_and_a_value_equal_lookalike_remains_unbound() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let authority = DatabaseConnectionAuthority::isolated();
    let (source_backend, source_state) = RecordingBackend::new(
        vec![documents(vec![person_document("0x10")])],
        CommitBehavior::Success,
    );
    let source_database =
        Database::with_backend_authority(Box::new(source_backend), "shared", authority.clone());
    let transaction = source_database
        .transaction_context(TxType::Read)
        .await
        .unwrap();
    let hydrated = ProjectedCrudExecutor::new(&installed)
        .get_by_iid_on_target(
            type_bridge_orm::QueryTarget::Transaction(&transaction),
            &person,
            "0x10",
            None,
        )
        .await
        .unwrap()
        .unwrap();
    let retained = retained_complete_reference(&installed, &hydrated);
    let visible_lookalike = ProjectedReference::try_new(
        &installed,
        retained.type_id().clone(),
        retained.iid().map(str::to_owned),
        retained
            .keys()
            .iter()
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect(),
    )
    .unwrap();
    assert_eq!(retained, visible_lookalike);
    assert!(retained.origin_carrier().is_some());
    assert!(visible_lookalike.origin_carrier().is_none());

    let retained_create = membership_create_with_reference(&installed, retained);
    let (same_backend, same_state) = RecordingBackend::new(vec![], CommitBehavior::Success);
    let same_database =
        Database::with_backend_authority(Box::new(same_backend), "shared", authority);
    ProjectedCrudExecutor::new(&installed)
        .preflight_relation_create_for_database_with_compatibility(&same_database, &retained_create)
        .unwrap();
    assert!(same_state.lock().unwrap().opens.is_empty());

    let lookalike_create = membership_create_with_reference(&installed, visible_lookalike);
    let (foreign_backend, foreign_state) = RecordingBackend::new(
        vec![documents(vec![membership_document("0x20")])],
        CommitBehavior::Success,
    );
    let foreign_database = Database::with_backend(Box::new(foreign_backend), "foreign");
    let created = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&foreign_database, &lookalike_create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(created.iid(), "0x20");
    {
        let state = foreign_state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Write]);
        assert_eq!(state.queries.len(), 1);
        assert_eq!(state.commits, 1);
    }
    transaction.close().await.unwrap();
    assert_eq!(source_state.lock().unwrap().closes, 1);
}

#[tokio::test]
async fn borrowed_write_transaction_is_never_implicitly_finished() {
    let installed = installed();
    let create = person_create(&installed);
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![person_document("0x10")])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let transaction = database.transaction_context(TxType::Write).await.unwrap();

    let thing = ProjectedCrudExecutor::new(&installed)
        .insert_entity_in_transaction(&transaction, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(thing.iid(), "0x10");
    {
        let state = state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Write]);
        assert_eq!(state.commits, 0);
        assert_eq!(state.rollbacks, 0);
        assert_eq!(state.closes, 0);
    }

    transaction.commit_classified().await.unwrap();
    assert_eq!(state.lock().unwrap().commits, 1);
}

#[tokio::test]
async fn owned_entity_put_rehydrates_before_one_classified_commit() {
    let installed = installed();
    let create = person_create(&installed);
    let (backend, state) = RecordingBackend::new(
        vec![
            // The put answers its own hydration document.
            documents(vec![person_document("0x30")]),
        ],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let thing = ProjectedCrudExecutor::new(&installed)
        .put_entity(&database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");

    assert_eq!(thing.iid(), "0x30");
    let state = state.lock().unwrap();
    assert_eq!(state.opens, [TxType::Write]);
    // One put plan, no key lookup and no read-back: put the key, clear the
    // omitted nickname, update the given email, fetch the document.
    assert_eq!(state.queries.len(), 1);
    let put = &state.queries[0];
    assert!(
        put.starts_with("put $thing0 isa! person, has identifier \"ada\""),
        "{put}"
    );
    assert!(
        put.contains("has nickname") && put.contains("delete"),
        "{put}"
    );
    assert!(
        put.contains("update $thing0 has email \"ada@example.test\""),
        "{put}"
    );
    assert!(put.contains("fetch"), "{put}");
    assert_eq!(state.query_modes, ["canonical"]);
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
    assert_eq!(state.closes, 0);
}

#[tokio::test]
async fn owned_keyless_put_matching_two_instances_answers_both_and_commits() {
    let installed = installed();
    let create = membership_create(&installed);
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![
            membership_document("0x20"),
            membership_document("0x21"),
        ])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let written = ProjectedCrudExecutor::new(&installed)
        .put_relation(&database, &create)
        .await
        .unwrap();
    let iids = written
        .items()
        .iter()
        .map(|thing| thing.iid())
        .collect::<Vec<_>>();
    assert_eq!(iids, ["0x20", "0x21"]);
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("put $root0 isa! membership"));
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn owned_relation_put_and_update_rehydrate_before_commit() {
    let installed = installed();
    let create = membership_create(&installed);

    let (put_backend, put_state) = RecordingBackend::new(
        vec![documents(vec![membership_document("0x20")])],
        CommitBehavior::Success,
    );
    let put_database = Database::with_backend(Box::new(put_backend), "test");
    let executor = ProjectedCrudExecutor::new(&installed);

    let inserted = executor
        .put_relation(&put_database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(inserted.iid(), "0x20");
    let member = RoleId::new("membership", "member").unwrap();
    assert_eq!(inserted.roles().get(&member).unwrap().len(), 1);
    let player = &inserted.roles()[&member][0];
    assert_eq!(player.exact_form(), Some(ProjectedModelForm::Complete));
    assert_eq!(player.keys().len(), 1);
    assert_eq!(player.fields().len(), 3);
    assert_eq!(
        player.fields()[&field(&type_id(TypeKind::Entity, "person"), "email")][0].value(),
        &CanonicalValue::String(CanonicalString::new("ada@example.test").unwrap())
    );
    assert!(player.fields()[&field(&type_id(TypeKind::Entity, "person"), "nickname")].is_empty());
    assert!(player.reference().origin_carrier().is_some());
    {
        let state = put_state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Write]);
        assert_eq!(state.queries.len(), 1);
        assert!(state.queries[0].contains("isa! person"));
        // Keyless: TypeQL put of the whole pattern on exactly the model type.
        assert!(
            state.queries[0].contains("put $root0 isa! membership"),
            "{}",
            state.queries[0]
        );
        assert!(!state.queries[0].contains("insert"));
        assert!(state.queries[0].contains("fetch"));
        assert_eq!(state.query_modes, ["canonical"]);
        assert_eq!(state.commits, 1);
        assert_eq!(state.rollbacks, 0);
    }

    let (update_backend, update_state) = RecordingBackend::new(
        vec![documents(vec![membership_document("0x20")])],
        CommitBehavior::Success,
    );
    let update_database = Database::with_backend(Box::new(update_backend), "test");

    let updated = executor
        .update_relation(&update_database, "0x20", &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(updated.iid(), "0x20");
    let state = update_state.lock().unwrap();
    assert_eq!(state.opens, [TxType::Write]);
    // One plan: match the relation and the player, clear, attach, fetch.
    assert_eq!(state.queries.len(), 1);
    let update = &state.queries[0];
    assert!(update.contains("isa! membership") && update.contains("isa! person"));
    assert!(update.contains("delete") && update.contains("insert") && update.contains("fetch"));
    assert_eq!(state.query_modes, ["canonical"]);
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn relation_get_count_and_blind_delete_preserve_exact_behavior() {
    for target_route in [false, true] {
        let installed = installed();
        let membership = type_id(TypeKind::Relation, "membership");
        let (backend, state) = RecordingBackend::new(
            vec![
                documents(vec![membership_document("0x20")]),
                RecordingResponse::Result(QueryResult::Rows(vec![
                    serde_json::json!({"PlanCount": {"kind":"value", "value":CanonicalValue::Long(2)}}),
                ])),
                RecordingResponse::Result(QueryResult::Rows(vec![])),
            ],
            CommitBehavior::Success,
        );
        let database = Database::with_backend(Box::new(backend), "test");
        let executor = ProjectedCrudExecutor::new(&installed);

        assert_eq!(
            if target_route {
                executor
                    .get_by_iid_on_target(
                        type_bridge_orm::QueryTarget::Database(&database),
                        &membership,
                        "0x20",
                        None,
                    )
                    .await
                    .unwrap()
                    .unwrap()
            } else {
                executor
                    .get_relation_by_iid(&database, &membership, "0x20")
                    .await
                    .unwrap()
                    .unwrap()
            }
            .iid(),
            "0x20"
        );
        assert_eq!(
            executor
                .count_relations(&database, &membership)
                .await
                .unwrap(),
            2
        );
        executor
            .delete_relation_by_iid(&database, &membership, "0x20")
            .await
            .unwrap();

        let state = state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Read, TxType::Read, TxType::Write]);
        assert_eq!(state.queries.len(), 3);
        assert!(
            state
                .queries
                .iter()
                .all(|query| query.contains("isa! membership"))
        );
        assert_eq!(state.query_modes, ["canonical"; 3]);
        assert_eq!(state.closes, 2);
        assert_eq!(state.commits, 1);
        assert_eq!(state.rollbacks, 0);
    }
}

#[tokio::test]
async fn dynamic_returning_delete_captures_all_roots_before_mutation() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .entity_descriptor(&type_id(TypeKind::Entity, "person"))
            .unwrap()
            .clone(),
    );
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![person_document("0x12"), person_document("0x10")]),
            RecordingResponse::Result(QueryResult::Ok),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let snapshots = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
        &database,
        installed.manager_registry().unwrap(),
        descriptor,
    )
    .delete_many_by_iid_exact_returning(&["0x10".into(), "0x11".into(), "0x12".into()])
    .await
    .unwrap();
    assert_eq!(
        snapshots,
        vec![person_document("0x10"), person_document("0x12")]
    );
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 1);
    assert_eq!(state.queries.len(), 2);
    assert!(state.given_rows.is_empty());
    for query in &state.queries {
        for iid in ["0x10", "0x11", "0x12"] {
            assert!(query.contains(&format!("$root0 iid {iid}")));
        }
    }
    assert!(state.queries[0].contains("fetch") && !state.queries[0].contains("delete"));
    assert!(state.queries[1].contains("delete"));
}

#[tokio::test]
async fn public_returning_delete_charges_rendered_requests_and_structural_splits() {
    use type_bridge_contract::limits::QueryLimits;
    use type_bridge_orm::QueryExecutionResourceLimits;

    async fn run(
        ids: &[String],
        nodes: usize,
        depth: usize,
        statements: u32,
        bytes: u64,
    ) -> (Result<Vec<serde_json::Value>, OrmError>, Vec<String>) {
        let installed = installed();
        let descriptor = Arc::new(
            installed
                .entity_descriptor(&type_id(TypeKind::Entity, "person"))
                .unwrap()
                .clone(),
        );
        let chunks = if depth == 1 {
            ids.len()
        } else if nodes == 64 {
            2
        } else {
            1
        };
        let responses = (0..chunks)
            .map(|_| documents(vec![]))
            .chain((0..chunks).map(|_| RecordingResponse::Result(QueryResult::Ok)))
            .collect();
        let (mut backend, state) = RecordingBackend::new(responses, CommitBehavior::Success);
        backend.given_enabled = true;
        let policy = QueryExecutionResourceLimits {
            statements: Some(statements),
            bytes,
            ..Default::default()
        };
        let mut limits = QueryLimits::PLAN;
        limits.structural.predicate_nodes = nodes;
        limits.structural.predicate_depth = depth;
        let db = Database::with_backend_answer_limits(Box::new(backend), "test", policy)
            .with_query_limits(limits)
            .unwrap();
        use std::io::Write;
        use tracing::instrument::WithSubscriber;
        #[derive(Clone)]
        struct Sink(Arc<std::sync::Mutex<Vec<u8>>>);
        impl Write for Sink {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().write(buf)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let output = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Sink(Arc::clone(&output));
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || sink.clone())
            .finish();
        let result = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
            &db,
            installed.manager_registry().unwrap(),
            descriptor,
        )
        .delete_many_by_iid_exact_returning(ids)
        .with_subscriber(type_bridge_orm::debug::scoped(subscriber))
        .await;
        let trace = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        for iid in ids {
            assert!(!trace.contains(iid));
        }
        if let Err(error) = &result {
            let message = format!("{error} {error:?}");
            for iid in ids {
                assert!(!message.contains(iid));
            }
        }
        let queries = state.lock().unwrap().queries.clone();
        (result, queries)
    }
    let ids = (0..64).map(|i| format!("0x1e{i:020x}")).collect::<Vec<_>>();
    let limits = QueryLimits::PLAN.structural;
    let (result, queries) = run(
        &ids,
        limits.predicate_nodes,
        limits.predicate_depth,
        2,
        1_000_000,
    )
    .await;
    result.unwrap();
    assert_eq!(queries.len(), 2);
    let charge = queries.iter().map(|q| q.len() as u64).sum::<u64>();
    let (err, sent) = run(
        &ids,
        limits.predicate_nodes,
        limits.predicate_depth,
        2,
        charge - 1,
    )
    .await;
    let Err(OrmError::Match(err)) = err else {
        panic!("expected request byte refusal")
    };
    assert_eq!(err.code().as_str(), "request_byte_limit");
    assert!(sent.is_empty());
    let (at, sent) = run(
        &ids,
        limits.predicate_nodes,
        limits.predicate_depth,
        2,
        charge,
    )
    .await;
    assert!(!matches!(at, Err(OrmError::Match(ref e)) if e.code().as_str()=="request_byte_limit"));
    assert!(!sent.is_empty());
    for (nodes, depth) in [(64, limits.predicate_depth), (limits.predicate_nodes, 1)] {
        let (err, sent) = run(&ids, nodes, depth, 2, 1_000_000).await;
        let Err(OrmError::Match(err)) = err else {
            panic!("expected statement count refusal")
        };
        assert_eq!(err.code().as_str(), "statement_count_limit");
        assert!(sent.is_empty());
        let expected_count = if depth == 1 { 128 } else { 4 };
        let (ok, sent) = run(&ids, nodes, depth, expected_count, 1_000_000).await;
        ok.unwrap();
        assert_eq!(sent.len(), expected_count as usize);
    }
    eprintln!(
        "64-IID returning deletion: capture={}, mutation={}, total={charge}",
        queries[0].len(),
        queries[1].len()
    );
}

#[tokio::test]
async fn dynamic_returning_delete_normalizes_iid_case_in_given_rows() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .entity_descriptor(&type_id(TypeKind::Entity, "person"))
            .unwrap()
            .clone(),
    );
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![person_document("0xab")]),
            RecordingResponse::Result(QueryResult::Ok),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let snapshots = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
        &database,
        installed.manager_registry().unwrap(),
        descriptor,
    )
    .delete_many_by_iid_exact_returning(&["0xAB".into()])
    .await
    .unwrap();
    assert_eq!(snapshots, vec![person_document("0xab")]);
    let state = state.lock().unwrap();
    assert!(state.given_rows.is_empty());
    assert!(state.queries.iter().all(|q| q.contains("$root0 iid 0xab")));
}

#[tokio::test]
async fn dynamic_returning_delete_refuses_duplicate_iids_before_opening() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .entity_descriptor(&type_id(TypeKind::Entity, "person"))
            .unwrap()
            .clone(),
    );
    let (mut backend, state) = RecordingBackend::new(vec![], CommitBehavior::Success);
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let error = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
        &database,
        installed.manager_registry().unwrap(),
        descriptor,
    )
    .delete_many_by_iid_exact_returning(&["0x10".into(), "0x10".into()])
    .await
    .unwrap_err();
    assert!(matches!(error, OrmError::Match(_)));
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.queries.is_empty());
}

#[tokio::test]
async fn dynamic_returning_delete_validates_the_entire_batch_before_mutation() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .entity_descriptor(&type_id(TypeKind::Entity, "person"))
            .unwrap()
            .clone(),
    );
    let (mut backend, state) = RecordingBackend::new(
        vec![
            // A provider result for a different root must invalidate the batch.
            documents(vec![person_document("0x10"), person_document("0x12")]),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let result = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
        &database,
        installed.manager_registry().unwrap(),
        descriptor,
    )
    .delete_many_by_iid_exact_returning(&["0x10".into(), "0x11".into()])
    .await;
    assert!(result.is_err());
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries.iter().all(|query| !query.contains("delete")));
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 1);
}

#[tokio::test]
async fn dynamic_returning_delete_enforces_batch_answer_and_statement_limits() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .entity_descriptor(&type_id(TypeKind::Entity, "person"))
            .unwrap()
            .clone(),
    );
    for (dimension, ceiling, expected_queries) in [
        ("statements", 1, 0),
        ("items", 1, 1),
        ("graph_nodes", 1, 1),
        ("attribute_values", 3, 1),
        ("collection_members", 3, 1),
    ] {
        let (mut backend, state) = RecordingBackend::new(
            vec![documents(vec![
                person_document("0x10"),
                person_document("0x11"),
            ])],
            CommitBehavior::Success,
        );
        let mut limits = type_bridge_orm::QueryExecutionResourceLimits::default_for(
            type_bridge_orm::AnswerTransport::Direct,
        );
        match dimension {
            "statements" => limits.statements = Some(ceiling as u32),
            "items" => limits.items = ceiling,
            "graph_nodes" => limits.graph_nodes = ceiling,
            "attribute_values" => limits.attribute_values = ceiling,
            "collection_members" => limits.collection_members = ceiling,
            _ => unreachable!(),
        }
        backend.given_enabled = true;
        let database = Database::with_backend_answer_limits(Box::new(backend), "test", limits);
        let error = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
            &database,
            installed.manager_registry().unwrap(),
            Arc::clone(&descriptor),
        )
        .delete_many_by_iid_exact_returning(&["0x10".into(), "0x11".into()])
        .await
        .unwrap_err();
        assert!(matches!(error, OrmError::Match(_)));
        let state = state.lock().unwrap();
        assert_eq!(state.queries.len(), expected_queries);
        assert!(state.queries.iter().all(|query| !query.contains("delete")));
        assert_eq!(state.commits, 0);
        assert_eq!(state.rollbacks, 1);
    }
}

#[tokio::test]
async fn dynamic_returning_relation_enforces_cumulative_snapshot_limits() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .relation_descriptor(&type_id(TypeKind::Relation, "membership"))
            .unwrap()
            .clone(),
    );
    for dimension in [
        "graph_nodes",
        "attribute_values",
        "collection_members",
        "role_players",
    ] {
        // Two roots with different players. Each snapshot fits, their union exceeds the limit.
        let mut second = membership_document("0x21");
        second["_role_0_players"][0] = serde_json::json!({
            "_iid":"0x11", "_type":"person",
            "attributes":{"identifier":"bob","email":"bob@example.test"}
        });
        let (mut backend, state) = RecordingBackend::new(
            vec![documents(vec![membership_document("0x20"), second])],
            CommitBehavior::Success,
        );
        let mut limits = type_bridge_orm::QueryExecutionResourceLimits::default();
        match dimension {
            "graph_nodes" => limits.graph_nodes = 3,
            "attribute_values" => limits.attribute_values = 3,
            "collection_members" => limits.collection_members = 5,
            "role_players" => limits.role_players = 1,
            _ => unreachable!(),
        }
        backend.given_enabled = true;
        let database = Database::with_backend_answer_limits(Box::new(backend), "test", limits);
        let error = type_bridge_orm::_manager::DynamicRelationManager::from_registry(
            &database,
            installed.manager_registry().unwrap(),
            Arc::clone(&descriptor),
        )
        .delete_many_by_iid_exact_returning(&["0x20".into(), "0x21".into()])
        .await
        .unwrap_err();
        assert!(matches!(error, OrmError::Match(_)), "{dimension}: {error}");
        let state = state.lock().unwrap();
        assert_eq!(state.queries.len(), 1, "{dimension}");
        assert!(state.queries.iter().all(|query| !query.contains("delete")));
        assert_eq!(state.commits, 0);
        assert_eq!(state.rollbacks, 1);
    }
}

#[tokio::test]
async fn dynamic_returning_delete_does_not_publish_on_commit_failure() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .entity_descriptor(&type_id(TypeKind::Entity, "person"))
            .unwrap()
            .clone(),
    );
    for certainty in [
        CommitFailureCertainty::DefinitelyAborted,
        CommitFailureCertainty::Unknown,
    ] {
        let (mut backend, state) = RecordingBackend::new(
            vec![
                documents(vec![person_document("0x10")]),
                RecordingResponse::Result(QueryResult::Ok),
            ],
            CommitBehavior::Failure(certainty, "commit failed"),
        );
        backend.given_enabled = true;
        let database = Database::with_backend(Box::new(backend), "test");
        let result = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
            &database,
            installed.manager_registry().unwrap(),
            Arc::clone(&descriptor),
        )
        .delete_many_by_iid_exact_returning(&["0x10".into()])
        .await;
        assert!(result.is_err());
        let state = state.lock().unwrap();
        assert_eq!(state.queries.len(), 2);
        assert_eq!(state.commits, 1);
    }
}

fn membership_with_two_players() -> serde_json::Value {
    serde_json::json!({
        "_iid":"0x20", "_type":"membership", "attributes":{},
        "_role_0_players":[
            {"_iid":"0x10","_type":"person","attributes":{"identifier":"ada"}},
            {"_iid":"0x11","_type":"company","attributes":{"identifier":"acme"}}
        ]
    })
}

#[tokio::test]
async fn dynamic_returning_relation_snapshots_all_players() {
    let installed = installed_polymorphic();
    let descriptor = Arc::new(
        installed
            .relation_descriptor(&type_id(TypeKind::Relation, "membership"))
            .unwrap()
            .clone(),
    );
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![membership_with_two_players()]),
            RecordingResponse::Result(QueryResult::Ok),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let snapshots = type_bridge_orm::_manager::DynamicRelationManager::from_registry(
        &database,
        installed.manager_registry().unwrap(),
        descriptor,
    )
    .delete_many_by_iid_exact_returning(&["0x20".into()])
    .await
    .unwrap();
    assert_eq!(snapshots.len(), 1);
    let players = snapshots[0]["role_players"].as_array().unwrap();
    assert_eq!(players.len(), 2);
    for (iid, identifier) in [("0x10", "ada"), ("0x11", "acme")] {
        let player = players.iter().find(|player| player["iid"] == iid).unwrap();
        assert_eq!(player["attributes"]["identifier"], identifier);
    }
    assert!(snapshots[0].get("_role_0_iid").is_none());
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 1);
    assert!(state.given_rows.is_empty());
    assert!(state.queries.iter().all(|q| q.contains("$root0 iid 0x20")));
}

#[tokio::test]
async fn dynamic_returning_relation_refuses_missing_required_role_before_deletion() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .relation_descriptor(&type_id(TypeKind::Relation, "membership"))
            .unwrap()
            .clone(),
    );
    let (mut backend, state) = RecordingBackend::new(
        vec![documents(vec![serde_json::json!({
            "_iid":"0x20", "_type":"membership", "attributes":{}
        })])],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    assert!(
        type_bridge_orm::_manager::DynamicRelationManager::from_registry(
            &database,
            installed.manager_registry().unwrap(),
            descriptor
        )
        .delete_many_by_iid_exact_returning(&["0x20".into()])
        .await
        .is_err()
    );
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("\"_role_0_players\""));
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 1);
}

#[tokio::test]
async fn dynamic_returning_delete_failure_poison_latches_borrowed_context() {
    let installed = installed();
    let descriptor = Arc::new(
        installed
            .entity_descriptor(&type_id(TypeKind::Entity, "person"))
            .unwrap()
            .clone(),
    );
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![person_document("0x10")]),
            RecordingResponse::Error("delete failed"),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let tx = database.transaction_context(TxType::Write).await.unwrap();
    assert!(
        type_bridge_orm::_manager::DynamicEntityManager::with_registry_transaction(
            tx.clone(),
            installed.manager_registry().unwrap(),
            descriptor
        )
        .delete_many_by_iid_exact_returning(&["0x10".into()])
        .await
        .is_err()
    );
    assert!(tx.commit().await.is_err());
    tx.rollback().await.unwrap();
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 1);
}

#[tokio::test]
async fn projected_returning_delete_retains_the_exact_diagnostic_after_dispatch() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![person_document("0x10")]),
            RecordingResponse::Error("private delete error"),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let executor = ProjectedCrudExecutor::new(&installed);
    let first = executor
        .delete_entity_by_iid_returning_in_transaction(&transaction, &person, "0x10")
        .await
        .unwrap_err();
    assert_eq!(first.code().as_str(), "provider_operation_failed");
    assert_eq!(
        first.path(),
        &[type_bridge_contract::sdk_diagnostic::SdkDiagnosticPathSegment::Type(person)]
    );
    assert!(!format!("{first:?}").contains("private delete error"));
    assert_eq!(transaction.commit_sdk().await.unwrap_err(), first);
    assert_eq!(state.lock().unwrap().queries.len(), 2);
    assert_eq!(state.lock().unwrap().commits, 0);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn returning_delete_hydrates_entity_and_relation_snapshots_and_absence() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let membership = type_id(TypeKind::Relation, "membership");
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![person_document("0x10")]),
            RecordingResponse::Result(QueryResult::Ok),
            documents(vec![
                serde_json::json!({"_iid":"0x20", "_type":"membership", "attributes":{}, "_role_0_players":[person_document("0x10")]}),
            ]),
            RecordingResponse::Result(QueryResult::Ok),
            documents(vec![]),
            RecordingResponse::Result(QueryResult::Ok),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let executor = ProjectedCrudExecutor::new(&installed);
    let deleted = executor
        .delete_entity_by_iid_returning(&database, &person, "0x10")
        .await
        .unwrap()
        .into_items()
        .pop()
        .unwrap();
    assert_eq!(deleted.iid(), "0x10");
    assert!(deleted.is_deleted());
    assert_eq!(
        deleted
            .try_to_reference(&installed)
            .unwrap_err()
            .code()
            .as_str(),
        "thing_deleted"
    );
    let deleted = executor
        .delete_relation_by_iid_returning(&database, &membership, "0x20")
        .await
        .unwrap()
        .into_items()
        .pop()
        .unwrap();
    assert!(deleted.is_deleted());
    let player = &deleted.roles()[&RoleId::new("membership", "member").unwrap()][0];
    assert_eq!(player.iid(), "0x10");
    assert!(
        executor
            .delete_entity_by_iid_returning(&database, &person, "0x10")
            .await
            .unwrap()
            .into_items()
            .pop()
            .is_none()
    );
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 3);
    assert_eq!(state.rollbacks, 0);
    assert_eq!(state.queries.len(), 6);
    for pair in state.queries.as_chunks::<2>().0 {
        assert!(pair[0].contains("fetch"));
        assert!(!pair[0].contains("delete "));
        assert!(pair[1].contains("delete "));
    }
}

#[tokio::test]
async fn returning_delete_rolls_back_when_snapshot_hydration_fails() {
    let installed = installed();
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![
                serde_json::json!({"_iid":"0x10", "_type":"person", "attributes":{}}),
            ]),
            RecordingResponse::Result(QueryResult::Ok),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    assert!(
        ProjectedCrudExecutor::new(&installed)
            .delete_entity_by_iid_returning(&database, &type_id(TypeKind::Entity, "person"), "0x10")
            .await
            .is_err()
    );
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("fetch"));
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 1);
}

#[tokio::test]
async fn delete_is_one_blind_exact_mutation_and_absent_is_success() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let (backend, state) = RecordingBackend::new(
        // A bare acknowledgement is success, like the released blind delete.
        vec![RecordingResponse::Result(QueryResult::Ok)],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    ProjectedCrudExecutor::new(&installed)
        .delete_entity_by_iid(&database, &person, "0x10")
        .await
        .unwrap();

    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("isa! person"));
    assert!(state.queries[0].contains("delete"));
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn owned_reads_close_and_preserve_exact_get_and_count_behavior() {
    for target_route in [false, true] {
        let installed = installed();
        let person = type_id(TypeKind::Entity, "person");
        let (backend, state) = RecordingBackend::new(
            vec![
                documents(vec![person_document("0x10")]),
                RecordingResponse::Result(QueryResult::Rows(vec![
                    serde_json::json!({"PlanCount": {"kind":"value", "value":CanonicalValue::Long(3)}}),
                ])),
            ],
            CommitBehavior::Success,
        );
        let database = Database::with_backend(Box::new(backend), "test");
        let executor = ProjectedCrudExecutor::new(&installed);

        let thing = if target_route {
            executor
                .get_by_iid_on_target(
                    type_bridge_orm::QueryTarget::Database(&database),
                    &person,
                    "0x10",
                    None,
                )
                .await
                .unwrap()
                .unwrap()
        } else {
            executor
                .get_entity_by_iid(&database, &person, "0x10")
                .await
                .unwrap()
                .unwrap()
        };
        assert_eq!(thing.iid(), "0x10");
        assert_eq!(
            executor.count_entities(&database, &person).await.unwrap(),
            3
        );

        let state = state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Read, TxType::Read]);
        assert_eq!(state.closes, 2);
        assert_eq!(state.commits, 0);
        assert_eq!(state.rollbacks, 0);
        assert_eq!(state.query_modes, ["canonical", "canonical"]);
        assert!(
            state
                .queries
                .iter()
                .all(|query| query.contains("isa! person"))
        );
    }
}

#[tokio::test]
async fn classified_commit_outcomes_are_exact_and_provider_text_is_redacted() {
    const SECRET: &str = "provider-secret-endpoint-password";
    for (certainty, expected_code) in [
        (
            CommitFailureCertainty::DefinitelyAborted,
            "commit_definitely_aborted",
        ),
        (CommitFailureCertainty::Unknown, "commit_outcome_unknown"),
    ] {
        let installed = installed();
        let create = person_create(&installed);
        let (backend, state) = RecordingBackend::new(
            vec![documents(vec![person_document("0x10")])],
            CommitBehavior::Failure(certainty, SECRET),
        );
        let database = Database::with_backend(Box::new(backend), "test");

        let diagnostic = ProjectedCrudExecutor::new(&installed)
            .insert_entity(&database, &create)
            .await
            .unwrap_err();

        assert_eq!(diagnostic.category(), ErrorCategory::Transaction);
        assert_eq!(diagnostic.code().as_str(), expected_code);
        assert!(!format!("{diagnostic:?} {diagnostic}").contains(SECRET));
        let state = state.lock().unwrap();
        assert_eq!(state.commits, 1);
        assert_eq!(state.rollbacks, 0);
        assert_eq!(state.closes, 0);
    }
}

#[tokio::test]
async fn provider_query_text_is_never_copied_into_execution_diagnostics() {
    const SECRET: &str = "query-provider-secret-and-path";
    let installed = installed();
    let create = person_create(&installed);
    let (backend, state) = RecordingBackend::new(
        vec![RecordingResponse::Error(SECRET)],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let diagnostic = ProjectedCrudExecutor::new(&installed)
        .insert_entity(&database, &create)
        .await
        .unwrap_err();

    assert_eq!(diagnostic.category(), ErrorCategory::Provider);
    assert!(!format!("{diagnostic:?} {diagnostic}").contains(SECRET));
    assert_eq!(state.lock().unwrap().rollbacks, 1);
}

const POLYMORPHIC_SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
entities:
  party:
    abstract: true
    owns:
      identifier: { key: true }
  person:
    sub: party
  company:
    sub: party
relations:
  membership:
    relates:
      member: { card: { min: 1 } }
plays:
  party:
    membership: [member]
"#;

fn installed_polymorphic() -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("projected-crud-polymorphic.yaml").unwrap(),
        POLYMORPHIC_SCHEMA,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let projection = project(
        &resolved,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &[ProjectionHandler::python_v1()],
        &[],
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(projection).unwrap()
}

/// A membership whose member is the abstract `party` named by its key.
fn party_key_membership(installed: &InstalledRuntimeProjection, key: &str) -> ProjectedCreate {
    let party = type_id(TypeKind::Entity, "party");
    let reference = ProjectedReference::try_new(
        installed,
        party.clone(),
        None,
        vec![(
            field(&party, "identifier"),
            string_value(installed, "identifier", key),
        )],
    )
    .unwrap();
    membership_create_with_reference(installed, reference)
}

#[tokio::test]
async fn polymorphic_key_reference_is_one_disjunctive_write_without_a_lookup() {
    let installed = installed_polymorphic();
    let create = party_key_membership(&installed, "acme");
    let (backend, state) = RecordingBackend::new(
        vec![RecordingResponse::Error("stop after the write")],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let _ = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&database, &create)
        .await;

    let state = state.lock().unwrap();
    // One query: the write resolves the reference and fetches the result.
    let write = &state.queries[0];
    assert_eq!(state.queries.len(), 1, "{:?}", state.queries);
    assert!(write.starts_with("match"), "{write}");
    assert!(write.contains("$player1 isa! company") && write.contains("$player1 isa! person"));
    assert!(write.contains(" or "), "{write}");
    assert!(write.contains("insert $relation0 isa membership, links (member: $player1)"));
    assert!(write.contains("fetch"), "{write}");
}

#[tokio::test]
async fn missing_reference_single_insert_returns_an_empty_result_without_an_extra_query() {
    let installed = installed_polymorphic();
    let create = party_key_membership(&installed, "absent");
    let (backend, state) = RecordingBackend::new(vec![documents(vec![])], CommitBehavior::Success);
    let database = Database::with_backend(Box::new(backend), "test");
    let result = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&database, &create)
        .await
        .unwrap();
    assert_eq!(result.count(), 0);
    assert!(result.items().is_empty());
    assert!(result.item().is_none());
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert!(state.queries[0].contains("insert"));
    assert_eq!((state.commits, state.rollbacks), (1, 0));
}

#[tokio::test]
async fn a_reference_matching_several_things_returns_every_root_in_answer_order() {
    let installed = installed_polymorphic();
    let create = party_key_membership(&installed, "shared");
    let (backend, state) = RecordingBackend::new(
        vec![documents(
            ["0x20", "0x21"]
                .map(|iid| {
                    let mut document = membership_document(iid);
                    document["_role_0_players"][0]["attributes"]
                        .as_object_mut()
                        .unwrap()
                        .remove("email");
                    document
                })
                .to_vec(),
        )],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let transaction = database.transaction_context(TxType::Write).await.unwrap();

    let result = ProjectedCrudExecutor::new(&installed)
        .insert_relation_in_transaction(&transaction, &create)
        .await
        .unwrap();

    assert_eq!(result.count(), 2);
    assert!(result.item().is_none());
    assert_eq!(
        result
            .items()
            .iter()
            .map(|item| item.iid())
            .collect::<Vec<_>>(),
        ["0x20", "0x21"]
    );
    assert_eq!(
        transaction.lifecycle_state().await,
        type_bridge_orm::session::TransactionContextState::Active
    );
    assert_eq!(state.lock().unwrap().queries.len(), 1);
    transaction.commit_classified().await.unwrap();
    assert_eq!(state.lock().unwrap().commits, 1);
    assert_eq!(state.lock().unwrap().rollbacks, 0);
}

#[tokio::test]
async fn two_references_resolving_to_one_player_follow_typeql_semantics() {
    let installed = installed_polymorphic();
    let party = type_id(TypeKind::Entity, "party");
    let by_iid =
        ProjectedReference::try_new(&installed, party.clone(), Some("0x10".into()), vec![])
            .unwrap();
    let by_key = ProjectedReference::try_new(
        &installed,
        party.clone(),
        None,
        vec![(
            field(&party, "identifier"),
            string_value(&installed, "identifier", "acme"),
        )],
    )
    .unwrap();
    let create = ProjectedCreate::try_new(
        &installed,
        type_id(TypeKind::Relation, "membership"),
        vec![],
        vec![(
            RoleId::new("membership", "member").unwrap(),
            vec![by_iid, by_key],
        )],
    )
    .unwrap();
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![serde_json::json!({
            "_iid": "0x20",
            "_type": "membership",
            "attributes": {},
            "_role_0_players":[{"_iid":"0x10", "_type":"person", "attributes":{"identifier": "ada"}}]
        })])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let transaction = database.transaction_context(TxType::Write).await.unwrap();

    let result = ProjectedCrudExecutor::new(&installed)
        .insert_relation_in_transaction(&transaction, &create)
        .await
        .unwrap();

    assert_eq!(result.count(), 1);
    let item = result.item().expect("one returned relation");
    let players = &item.roles()[&RoleId::new("membership", "member").unwrap()];
    assert_eq!(players.len(), 1);
    assert_eq!(players[0].iid(), "0x10");
    assert_eq!(
        transaction.lifecycle_state().await,
        type_bridge_orm::session::TransactionContextState::Active
    );
    let queries = state.lock().unwrap().queries.clone();
    assert_eq!(queries.len(), 1);
    assert!(queries[0].contains("_role_0_players"), "{}", queries[0]);
    transaction.commit_classified().await.unwrap();
    assert_eq!(state.lock().unwrap().commits, 1);
    assert_eq!(state.lock().unwrap().rollbacks, 0);
}

#[tokio::test]
async fn a_queued_commit_waits_for_the_projected_write_result() {
    use std::task::{Context, Waker};

    let installed = installed();
    let create = person_create(&installed);
    let executor = ProjectedCrudExecutor::new(&installed);
    for (reply, expected_error) in [
        (
            Err(OrmError::QueryExecution("private write error".into())),
            Some("provider_operation_failed"),
        ),
        (
            Ok(QueryResult::Documents(vec![serde_json::json!({
                "_iid": "0x30",
                "_type": "actor",
                "attributes": {}
            })])),
            Some("query_remote_document_type"),
        ),
        (
            Ok(QueryResult::Documents(vec![person_document("0x30")])),
            None,
        ),
    ] {
        let (send, receive) = tokio::sync::oneshot::channel();
        let (backend, state) = RecordingBackend::new(
            vec![RecordingResponse::Deferred(receive)],
            CommitBehavior::Success,
        );
        let database = Database::with_backend(Box::new(backend), "test");
        let transaction = database.transaction_context(TxType::Write).await.unwrap();
        let clone = transaction.clone();
        let mut write = Box::pin(executor.put_entity_in_transaction(&transaction, &create));
        let mut commit = Box::pin(clone.commit_sdk());
        let mut retry = Box::pin(executor.put_entity_in_transaction(&clone, &create));

        // Queue a commit and another write while the first owns the mutex.
        let mut cx = Context::from_waker(Waker::noop());
        assert!(write.as_mut().poll(&mut cx).is_pending());
        assert_eq!(state.lock().unwrap().queries.len(), 1);
        assert!(commit.as_mut().poll(&mut cx).is_pending());
        assert!(retry.as_mut().poll(&mut cx).is_pending());
        send.send(reply).unwrap();
        let (written, committed, retried) = tokio::join!(write, commit, retry);
        assert_eq!(state.lock().unwrap().queries.len(), 1);
        assert_eq!(
            written.as_ref().err().map(|error| error.code().as_str()),
            expected_error
        );
        assert_eq!(committed, written.map(|_| ()));
        assert_eq!(
            state.lock().unwrap().commits,
            usize::from(committed.is_ok())
        );
        if let Err(first) = committed {
            assert_eq!(retried.unwrap_err(), first);
            transaction.rollback().await.unwrap();
        } else {
            assert_eq!(
                retried.unwrap_err().code().as_str(),
                "transaction_state_invalid"
            );
        }
    }
}

#[tokio::test]
async fn dropping_an_in_flight_projected_write_prevents_commit() {
    use std::task::{Context, Waker};

    let installed = installed();
    let create = person_create(&installed);
    let executor = ProjectedCrudExecutor::new(&installed);
    let (_send, receive) = tokio::sync::oneshot::channel();
    let (backend, state) = RecordingBackend::new(
        vec![RecordingResponse::Deferred(receive)],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let mut write = Box::pin(executor.put_entity_in_transaction(&transaction, &create));
    assert!(
        write
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(state.lock().unwrap().queries.len(), 1);
    drop(write);
    let cause = transaction
        .rollback_only_cause()
        .await
        .expect("interrupted write");
    assert_eq!(transaction.commit_sdk().await.unwrap_err(), cause);
    assert_eq!(state.lock().unwrap().commits, 0);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_failed_hydration_after_a_put_poisons_the_borrowed_transaction() {
    let installed = installed();
    let create = person_create(&installed);
    let (backend, _state) = RecordingBackend::new(
        vec![documents(vec![serde_json::json!({
            "_iid": "0x30",
            "_type": "actor",
            "attributes": {}
        })])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");
    let transaction = database.transaction_context(TxType::Write).await.unwrap();

    let diagnostic = ProjectedCrudExecutor::new(&installed)
        .put_entity_in_transaction(&transaction, &create)
        .await
        .unwrap_err();

    assert_eq!(diagnostic.code().as_str(), "query_remote_document_type");
    assert_eq!(
        transaction.lifecycle_state().await,
        type_bridge_orm::session::TransactionContextState::RollbackOnly
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn two_distinct_players_in_one_role_hydrate_from_one_document() {
    let installed = installed_polymorphic();
    let party = type_id(TypeKind::Entity, "party");
    let by_iid =
        ProjectedReference::try_new(&installed, party.clone(), Some("0x10".into()), vec![])
            .unwrap();
    let by_key = ProjectedReference::try_new(
        &installed,
        party.clone(),
        None,
        vec![(
            field(&party, "identifier"),
            string_value(&installed, "identifier", "acme"),
        )],
    )
    .unwrap();
    let member = RoleId::new("membership", "member").unwrap();
    let create = ProjectedCreate::try_new(
        &installed,
        type_id(TypeKind::Relation, "membership"),
        vec![],
        vec![(member.clone(), vec![by_iid, by_key])],
    )
    .unwrap();
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![membership_with_two_players()])],
        CommitBehavior::Success,
    );
    let database = Database::with_backend(Box::new(backend), "test");

    let relation = ProjectedCrudExecutor::new(&installed)
        .insert_relation(&database, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");

    let mut players: Vec<_> = relation.roles()[&member]
        .iter()
        .map(|player| player.iid().to_owned())
        .collect();
    players.sort();
    assert_eq!(players, ["0x10", "0x11"]);
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert_eq!(state.commits, 1);
}

/// A tagging with no player is a create value: TypeDB runs `insert $t isa
/// tagging;`, answers its row and drops the relation at commit, so the
/// model holds no refusal of its own. Fails if building it is refused.
#[test]
fn a_tagging_with_no_player_is_a_create_value() {
    let documents_set = SchemaDocumentSet::parse([(
        DocumentId::new("projected-crud-optional-role.yaml").unwrap(),
        r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
relations:
  tagging:
    relates:
      target: { card: { min: 0, max: 2 } }
plays:
  person:
    tagging: [target]
"#,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents_set).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let installed = InstalledRuntimeProjection::try_new(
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
    let tagging = ProjectedCreate::try_new(
        &installed,
        type_id(TypeKind::Relation, "tagging"),
        vec![],
        vec![],
    )
    .unwrap();
    assert!(tagging.roles().values().all(Vec::is_empty));
}

#[tokio::test]
async fn empty_relation_updates_do_not_probe_root_presence() {
    let installed = installed();
    let create = membership_create(&installed);
    for probe in [
        documents(vec![]),
        documents(vec![membership_document("0x20")]),
    ] {
        let (backend, state) =
            RecordingBackend::new(vec![documents(vec![]), probe], CommitBehavior::Success);
        let database = Database::with_backend(Box::new(backend), "test");
        let result = ProjectedCrudExecutor::new(&installed)
            .update_relation(&database, "0x20", &create)
            .await
            .unwrap();
        assert_eq!(result.count(), 0);
        assert!(result.items().is_empty());
        assert!(result.item().is_none());
        let state = state.lock().unwrap();
        assert_eq!(state.queries.len(), 1);
        assert_eq!((state.commits, state.rollbacks), (1, 0));
    }
}

fn installed_with_authority() -> InstalledRuntimeProjection {
    let declared = normalize_documents(
        &SchemaDocumentSet::parse([(DocumentId::new("manager-authority.yaml").unwrap(), SCHEMA)])
            .unwrap(),
    )
    .unwrap();
    let context = type_bridge_schema::ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new("manager-test").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        type_bridge_schema::schema_authority_capability_vocabulary(),
    );
    let authority = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &context,
    )
    .unwrap();
    installed().with_schema_authority(&authority)
}

#[derive(Debug, PartialEq)]
struct NativePerson {
    iid: Option<String>,
    identifier: String,
    email: String,
}
impl type_bridge_orm::_entity::TypeBridgeEntity for NativePerson {
    const TYPE_NAME: &'static str = "person";
    fn owned_attributes() -> &'static [type_bridge_orm::_entity::OwnedAttributeInfo] {
        &[]
    }
    fn iid(&self) -> Option<&str> {
        self.iid.as_deref()
    }
    fn set_iid(&mut self, iid: String) {
        self.iid = Some(iid);
    }
    fn to_attribute_values(&self) -> Vec<(&'static str, type_bridge_orm::AttributeValue)> {
        vec![
            (
                "identifier",
                type_bridge_orm::AttributeValue::String(self.identifier.clone()),
            ),
            (
                "email",
                type_bridge_orm::AttributeValue::String(self.email.clone()),
            ),
        ]
    }
    fn from_document(doc: &serde_json::Map<String, serde_json::Value>) -> Result<Self, OrmError> {
        let identifier = doc["identifier"].as_str().unwrap().to_owned();
        let email = doc["email"].as_str().unwrap().to_owned();
        if email == "reject@example.test" {
            return Err(OrmError::Hydration {
                type_name: "person".into(),
                message: "handwritten materializer rejected input".into(),
            });
        }
        Ok(Self {
            iid: None,
            identifier,
            email,
        })
    }
}

#[tokio::test]
async fn handwritten_and_projected_returning_delete_share_queries_and_snapshots() {
    let installed = installed_with_authority();
    let registry = Arc::new(installed.match_registry().unwrap());
    let make_backend = || {
        let (mut backend, state) = RecordingBackend::new(
            vec![
                documents(vec![person_document("0x10")]),
                RecordingResponse::Result(QueryResult::Ok),
            ],
            CommitBehavior::Success,
        );
        backend.given_enabled = true;
        (backend, state)
    };
    let (backend, handwritten_state) = make_backend();
    let handwritten_database = Database::with_backend(Box::new(backend), "test");
    let manager = type_bridge_orm::_manager::EntityManager::<NativePerson>::from_registry(
        &handwritten_database,
        registry,
    )
    .unwrap();
    let snapshots = manager
        .delete_returning(&NativePerson {
            iid: Some("0x10".into()),
            identifier: String::new(),
            email: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(snapshots.count(), 1);
    let snapshot = snapshots.into_items().remove(0);
    let (backend, projected_state) = make_backend();
    let projected_database = Database::with_backend(Box::new(backend), "test");
    let projected = ProjectedCrudExecutor::new(&installed)
        .delete_entity_by_iid_returning(
            &projected_database,
            &type_id(TypeKind::Entity, "person"),
            "0x10",
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .unwrap();
    assert_eq!(snapshot.iid.as_deref(), Some(projected.iid()));
    let person = type_id(TypeKind::Entity, "person");
    for (name, actual) in [
        ("identifier", snapshot.identifier),
        ("email", snapshot.email),
    ] {
        assert_eq!(
            projected.fields()[&field(&person, name)][0].value(),
            &CanonicalValue::String(CanonicalString::new(actual).unwrap())
        );
    }
    let handwritten = handwritten_state.lock().unwrap();
    let projected = projected_state.lock().unwrap();
    assert_eq!(handwritten.queries, projected.queries);
    assert_eq!(
        serde_json::to_vec(&handwritten.given_rows).unwrap(),
        serde_json::to_vec(&projected.given_rows).unwrap()
    );
    assert_eq!(handwritten.queries.len(), 2);
    assert_eq!((handwritten.commits, handwritten.rollbacks), (1, 0));
    assert_eq!((projected.commits, projected.rollbacks), (1, 0));
}

#[tokio::test]
async fn handwritten_returning_materialization_failure_rolls_back_the_deletion() {
    let installed = installed_with_authority();
    let mut doc = person_document("0x10");
    doc["attributes"]["email"] = serde_json::json!("reject@example.test");
    let (mut backend, state) = RecordingBackend::new(
        vec![
            documents(vec![doc]),
            RecordingResponse::Result(QueryResult::Ok),
        ],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "test");
    let manager = type_bridge_orm::_manager::EntityManager::<NativePerson>::from_registry(
        &database,
        Arc::new(installed.match_registry().unwrap()),
    )
    .unwrap();
    let error = manager
        .delete_returning(&NativePerson {
            iid: Some("0x10".into()),
            identifier: String::new(),
            email: String::new(),
        })
        .await
        .unwrap_err();
    assert!(matches!(error, OrmError::Hydration { .. }), "{error:?}");
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 2);
    assert_eq!((state.commits, state.rollbacks), (0, 1));
}

#[derive(Debug, PartialEq)]
struct NativeMembership {
    iid: Option<String>,
    players: Vec<String>,
}
impl type_bridge_orm::_relation::TypeBridgeRelation for NativeMembership {
    const TYPE_NAME: &'static str = "membership";
    fn owned_attributes() -> &'static [type_bridge_orm::_entity::OwnedAttributeInfo] {
        &[]
    }
    fn role_info() -> &'static [type_bridge_orm::_relation::RoleInfo] {
        &[]
    }
    fn iid(&self) -> Option<&str> {
        self.iid.as_deref()
    }
    fn set_iid(&mut self, iid: String) {
        self.iid = Some(iid);
    }
    fn to_attribute_values(&self) -> Vec<(&'static str, type_bridge_orm::AttributeValue)> {
        vec![]
    }
    fn to_role_player_refs(&self) -> Vec<type_bridge_orm::_relation::RolePlayerRef> {
        vec![]
    }
    fn from_document(doc: &serde_json::Map<String, serde_json::Value>) -> Result<Self, OrmError> {
        Ok(Self {
            iid: None,
            players: doc["role_players"]
                .as_array()
                .unwrap()
                .iter()
                .map(|player| player["player_iid"].as_str().unwrap().to_owned())
                .collect(),
        })
    }
}

#[tokio::test]
async fn handwritten_and_projected_relations_share_returning_deletion() {
    let installed = installed_with_authority();
    let make_backend = || {
        let (mut backend, state) = RecordingBackend::new(
            vec![
                documents(vec![
                    serde_json::json!({"_iid":"0x20", "_type":"membership", "attributes":{}, "_role_0_players":[person_document("0x10")]}),
                ]),
                RecordingResponse::Result(QueryResult::Ok),
            ],
            CommitBehavior::Success,
        );
        backend.given_enabled = true;
        (backend, state)
    };
    let (backend, handwritten_state) = make_backend();
    let database = Database::with_backend(Box::new(backend), "test");
    let manager = type_bridge_orm::_manager::RelationManager::<NativeMembership>::from_registry(
        &database,
        Arc::new(installed.match_registry().unwrap()),
    )
    .unwrap();
    let snapshots = manager
        .delete_returning(&NativeMembership {
            iid: Some("0x20".into()),
            players: vec![],
        })
        .await
        .unwrap();
    assert_eq!(snapshots.count(), 1);
    let snapshot = snapshots.into_items().remove(0);
    let (backend, projected_state) = make_backend();
    let projected_db = Database::with_backend(Box::new(backend), "test");
    let projected = ProjectedCrudExecutor::new(&installed)
        .delete_relation_by_iid_returning(
            &projected_db,
            &type_id(TypeKind::Relation, "membership"),
            "0x20",
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .unwrap();
    assert_eq!(snapshot.iid.as_deref(), Some(projected.iid()));
    assert_eq!(
        snapshot.players,
        projected.roles()[&RoleId::new("membership", "member").unwrap()]
            .iter()
            .map(|player| player.iid().to_owned())
            .collect::<Vec<_>>()
    );
    let handwritten = handwritten_state.lock().unwrap();
    let projected = projected_state.lock().unwrap();
    assert_eq!(handwritten.queries, projected.queries);
    assert_eq!(handwritten.queries.len(), 2);
    assert_eq!(
        serde_json::to_vec(&handwritten.given_rows).unwrap(),
        serde_json::to_vec(&projected.given_rows).unwrap()
    );
    assert_eq!((handwritten.commits, handwritten.rollbacks), (1, 0));
    assert_eq!((projected.commits, projected.rollbacks), (1, 0));
}

struct CommitHook {
    state: Arc<Mutex<RecordingState>>,
    events: Arc<Mutex<Vec<&'static str>>>,
}
impl type_bridge_orm::hooks::LifecycleHook for CommitHook {
    fn name(&self) -> &str {
        "returning-commit-order"
    }
    fn before_operation<'a>(
        &'a self,
        _: &'a mut type_bridge_orm::hooks::HookContext,
    ) -> BoxFuture<
        'a,
        Result<type_bridge_orm::hooks::PreHookResult, type_bridge_orm::hooks::HookError>,
    > {
        Box::pin(async move {
            assert_eq!(self.state.lock().unwrap().commits, 0);
            self.events.lock().unwrap().push("pre");
            Ok(type_bridge_orm::hooks::PreHookResult::Continue)
        })
    }
    fn after_operation<'a>(
        &'a self,
        _: &'a type_bridge_orm::hooks::HookContext,
    ) -> BoxFuture<'a, Result<(), type_bridge_orm::hooks::HookError>> {
        Box::pin(async move {
            assert_eq!(self.state.lock().unwrap().commits, 1);
            self.events.lock().unwrap().push("post");
            Ok(())
        })
    }
}

#[tokio::test]
async fn handwritten_returning_hooks_publish_only_after_successful_commit() {
    for fail_commit in [false, true] {
        let installed = installed_with_authority();
        let (mut backend, state) = RecordingBackend::new(
            vec![
                documents(vec![person_document("0x10")]),
                RecordingResponse::Result(QueryResult::Ok),
            ],
            if fail_commit {
                CommitBehavior::Failure(
                    CommitFailureCertainty::DefinitelyAborted,
                    "provider-secret",
                )
            } else {
                CommitBehavior::Success
            },
        );
        backend.given_enabled = true;
        let database = Database::with_backend(Box::new(backend), "test");
        let mut manager = type_bridge_orm::_manager::EntityManager::<NativePerson>::from_registry(
            &database,
            Arc::new(installed.match_registry().unwrap()),
        )
        .unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        manager.add_hook(Arc::new(CommitHook {
            state: Arc::clone(&state),
            events: Arc::clone(&events),
        }));
        let result = manager
            .delete_returning(&NativePerson {
                iid: Some("0x10".into()),
                identifier: String::new(),
                email: String::new(),
            })
            .await;
        if fail_commit {
            let OrmError::ExecutionDiagnostic(error) = result.unwrap_err() else {
                panic!("classified redacted refusal");
            };
            assert_eq!(error.code().as_str(), "commit_definitely_aborted");
            assert!(!error.to_string().contains("provider-secret"));
            assert_eq!(*events.lock().unwrap(), ["pre"]);
        } else {
            assert_eq!(result.unwrap().count(), 1);
            assert_eq!(*events.lock().unwrap(), ["pre", "post"]);
        }
        let state = state.lock().unwrap();
        assert_eq!((state.commits, state.rollbacks), (1, 0));
    }
}

#[test]
fn native_manager_future_sizes_stay_bounded() {
    fn size<F, Fut>(_: F) -> usize
    where
        F: FnOnce() -> Fut,
    {
        std::mem::size_of::<Fut>()
    }
    let installed = installed_with_authority();
    let (backend, _) = RecordingBackend::new(vec![], CommitBehavior::Success);
    let db = Database::with_backend(Box::new(backend), "size-only");
    let crud = ProjectedCrudExecutor::new(&installed);
    let person = type_id(TypeKind::Entity, "person");
    let relation = type_id(TypeKind::Relation, "membership");
    let create = person_create(&installed);
    let relation_create = membership_create(&installed);
    for (name, bytes, ceiling) in [
        (
            "entity-get",
            size(|| crud.get_entity_by_iid(&db, &person, "0x10")),
            6480,
        ),
        (
            "entity-count",
            size(|| crud.count_entities(&db, &person)),
            // The server version now carries its pre-release suffix, the
            // database handle its lint levels, and a plan its lints.
            5824,
        ),
        (
            "entity-insert",
            size(|| crud.insert_entity(&db, &create)),
            9368,
        ),
        (
            "entity-returning",
            size(|| crud.delete_entity_by_iid_returning(&db, &person, "0x10")),
            8192,
        ),
        (
            "relation-insert",
            size(|| crud.insert_relation(&db, &relation_create)),
            8192,
        ),
        (
            "relation-get",
            size(|| crud.get_relation_by_iid(&db, &relation, "0x20")),
            8192,
        ),
        (
            "relation-returning",
            size(|| crud.delete_relation_by_iid_returning(&db, &relation, "0x20")),
            8192,
        ),
    ] {
        eprintln!("MANAGER_FUTURE {name} bytes={bytes} ceiling={ceiling}");
        assert!(bytes <= ceiling, "{name}: {bytes} > {ceiling}");
    }
}

#[tokio::test]
async fn default_manager_read_does_not_allocate_an_authored_bulk_payload() {
    // Backtrace origin unavailable in macOS global allocator (see
    // allocations::count_from): macOS runs the reads but skips the
    // origin-filtered zero check, which Linux and Windows keep.
    let origin = (!cfg!(target_os = "macos"))
        .then_some("match_request::plan_fetch_stack::build_bulk_plan_fetch_stack");
    for target_route in [false, true] {
        let installed = installed_with_authority();
        let (backend, state) = RecordingBackend::new(
            vec![documents(vec![person_document("0x10")])],
            CommitBehavior::Success,
        );
        let db = Database::with_backend(Box::new(backend), "read-allocation");
        let crud = ProjectedCrudExecutor::new(&installed);
        let person = type_id(TypeKind::Entity, "person");
        // BuiltPlans now shares a layout size with unrelated allocations. Count
        // only allocations originating in its boxed bulk-stack constructor.
        let bytes = std::mem::size_of::<type_bridge_contract::query_plan::BuiltPlans>();
        let count = if target_route {
            let (result, count) = allocations::count_from(
                bytes,
                origin,
                crud.get_by_iid_on_target(
                    type_bridge_orm::QueryTarget::Database(&db),
                    &person,
                    "0x10",
                    None,
                ),
            )
            .await;
            assert_eq!(result.unwrap().unwrap().iid(), "0x10");
            count
        } else {
            let (result, count) = allocations::count_from(
                bytes,
                origin,
                crud.get_entity_by_iid(&db, &person, "0x10"),
            )
            .await;
            assert_eq!(result.unwrap().unwrap().iid(), "0x10");
            count
        };
        if origin.is_some() {
            assert_eq!(
                count, 0,
                "default manager read allocated a {bytes}-byte bulk payload"
            );
        }
        assert_eq!(state.lock().unwrap().opens, vec![TxType::Read]);
    }
}

#[tokio::test]
async fn single_crud_does_not_allocate_the_batch_execution_future() {
    use type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic;
    use type_bridge_orm::session::backend::AnswerCancellation;
    use type_bridge_orm::{
        ProjectedBatch, ProjectedBatchExecutor, ProjectedBatchInvocationControl,
        ProjectedBatchOperation, ProjectedBatchRow, QueryExecutionResourceLimits,
    };
    let installed = installed_with_authority();
    let create = person_create(&installed);
    let model = create.type_id().clone();
    let batch = ProjectedBatch::try_new(
        &installed,
        model.clone(),
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(create.clone())],
    )
    .unwrap();
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![person_document("0x10")])],
        CommitBehavior::Success,
    );
    let db = Database::with_backend(Box::new(backend), "default-allocation");
    let crud = ProjectedCrudExecutor::new(&installed);
    let executor = ProjectedBatchExecutor::new(&installed);
    let mapper_model = model.clone();
    let probe = executor.execute_mapped(
        &db,
        &batch,
        ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        ),
        None,
        move |_| {
            drop(mapper_model);
            Ok::<Option<ProjectedThing>, SdkExecutionDiagnostic>(None)
        },
    );
    let bytes = std::mem::size_of_val(&probe);
    eprintln!("CONTROLLED_FUTURE_ALLOCATION bytes={bytes}");
    drop(probe);
    let (result, count) = allocations::count(bytes, crud.insert_entity(&db, &create)).await;
    assert_eq!(result.unwrap().item().unwrap().iid(), "0x10");
    assert_eq!(
        count, 0,
        "default call allocated the {bytes}-byte controlled execution future"
    );
    assert_eq!(state.lock().unwrap().commits, 1);

    let (mut backend, state) = RecordingBackend::new(
        vec![RecordingResponse::Error("allocation probe")],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let db = Database::with_backend(Box::new(backend), "controlled-allocation");
    let (result, count) = allocations::count(
        bytes,
        crud.insert_entity_controlled(
            &db,
            &create,
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        ),
    )
    .await;
    assert_eq!(
        result.unwrap_err().code().as_str(),
        "provider_operation_failed"
    );
    assert_eq!(
        count, 0,
        "single-plan control must not allocate the old {bytes}-byte batch execution future"
    );
    assert_eq!(state.lock().unwrap().rollbacks, 1);
}

#[tokio::test]
async fn registry_manager_single_and_bulk_commits_keep_certainty_and_redact_provider_text() {
    use type_bridge_orm::_dynamic::DynamicRolePlayerInput;
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};
    use type_bridge_orm::AttributeValue;
    let installed = installed_with_authority();
    let registry = Arc::new(installed.match_registry().unwrap());
    for (certainty, code) in [
        (
            CommitFailureCertainty::DefinitelyAborted,
            "commit_definitely_aborted",
        ),
        (CommitFailureCertainty::Unknown, "commit_outcome_unknown"),
    ] {
        for (relation, bulk) in [(false, false), (false, true), (true, false), (true, true)] {
            let responses = if bulk {
                let rows = (0..2)
                    .map(|index| {
                        let iid = if index == 0 { "0x10" } else { "0x11" };
                        let mut document = if relation {
                            membership_document(iid)
                        } else {
                            person_document(iid)
                        };
                        document["ordinal"] = serde_json::json!(index);
                        if relation {
                            document["_role_0_players"][0]["_iid"] = serde_json::json!("0x01");
                        }
                        document
                    })
                    .collect();
                vec![documents(rows)]
            } else {
                let mut document = if relation {
                    membership_document("0x10")
                } else {
                    person_document("0x10")
                };
                if relation {
                    document
                        .as_object_mut()
                        .unwrap()
                        .retain(|key, _| !key.starts_with("_role_"));
                    document["_role_0_players"] = serde_json::json!([person_document("0x01")]);
                }
                vec![documents(vec![document])]
            };
            let (backend, state) = RecordingBackend::new(
                responses,
                CommitBehavior::Failure(certainty, "provider-secret"),
            );
            let db = Database::with_backend(Box::new(backend), "native-commit");
            let result = if relation {
                let manager = DynamicRelationManager::from_registry(
                    &db,
                    Arc::clone(&registry),
                    registry.relation("membership").unwrap(),
                );
                let players = vec![DynamicRolePlayerInput {
                    role_name: "member".into(),
                    player_type_name: "person".into(),
                    iid: Some("0x01".into()),
                    key: None,
                }];
                if bulk {
                    manager
                        .insert_many(&[(vec![], players.clone()), (vec![], players)])
                        .await
                        .map(|_| ())
                } else {
                    manager.insert(&vec![], &players).await.map(|_| ())
                }
            } else {
                let manager = DynamicEntityManager::from_registry(
                    &db,
                    Arc::clone(&registry),
                    registry.entity("person").unwrap(),
                );
                let attributes = vec![
                    ("identifier".into(), AttributeValue::String("ada".into())),
                    (
                        "email".into(),
                        AttributeValue::String("ada@example.test".into()),
                    ),
                ];
                if bulk {
                    let mut second = attributes.clone();
                    second.push(("nickname".into(), AttributeValue::String("Ada".into())));
                    manager.insert_many(&[attributes, second]).await.map(|_| ())
                } else {
                    manager.insert(&attributes).await.map(|_| ())
                }
            };
            let error = result.unwrap_err();
            let OrmError::ExecutionDiagnostic(error) = error else {
                panic!(
                    "classified native manager commit relation={relation} bulk={bulk}: {error:?}"
                );
            };
            use type_bridge_contract::error_code::ErrorCategory;
            use type_bridge_contract::sdk_diagnostic::{
                SdkCommitFailureOutcome, SdkDiagnosticDetailValue,
            };
            assert_eq!(error.category(), ErrorCategory::Transaction);
            let outcome = match certainty {
                CommitFailureCertainty::DefinitelyAborted => {
                    SdkCommitFailureOutcome::DefinitelyAborted
                }
                CommitFailureCertainty::Unknown => SdkCommitFailureOutcome::Unknown,
            };
            assert!(
                error
                    .details()
                    .values()
                    .any(|value| value == &SdkDiagnosticDetailValue::CommitOutcome(outcome))
            );
            assert_eq!(
                type_bridge_orm::lower_execution_error(
                    OrmError::ExecutionDiagnostic(error.clone()),
                    type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write
                ),
                *error
            );
            assert_eq!(error.code().as_str(), code);
            assert!(!error.to_string().contains("provider-secret"));
            let state = state.lock().unwrap();
            assert_eq!((state.commits, state.rollbacks), (1, 0));
        }
    }
}

#[tokio::test]
async fn controlled_single_updates_share_one_query_with_uncontrolled_ones() {
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::session::backend::AnswerCancellation;
    let installed = installed();
    let executor = ProjectedCrudExecutor::new(&installed);
    for relation in [false, true] {
        let input = if relation {
            membership_create(&installed)
        } else {
            person_create(&installed)
        };
        let iid = if relation { "0x20" } else { "0x10" };
        let empty_cases: &[bool] = &[false, true];
        for &empty in empty_cases {
            let mut baseline = None;
            for controlled in [false, true] {
                for borrowed in [false, true] {
                    let document = if relation {
                        membership_document(iid)
                    } else {
                        person_document(iid)
                    };
                    let responses = vec![documents(if empty { vec![] } else { vec![document] })];
                    let (mut backend, state) =
                        RecordingBackend::new(responses, CommitBehavior::Success);
                    backend.given_enabled = true;
                    let database = Database::with_backend(Box::new(backend), "single-update");
                    let limits = QueryExecutionResourceLimits {
                        statements: Some(1),
                        ..Default::default()
                    };
                    let cancellation = AnswerCancellation::default();
                    let thing = if borrowed {
                        let transaction =
                            database.transaction_context(TxType::Write).await.unwrap();
                        let result = match (relation, controlled) {
                            (false, false) => {
                                executor
                                    .update_entity_in_transaction(&transaction, iid, &input)
                                    .await
                            }
                            (false, true) => {
                                executor
                                    .update_entity_in_transaction_controlled(
                                        &transaction,
                                        iid,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                            (true, false) => {
                                executor
                                    .update_relation_in_transaction(&transaction, iid, &input)
                                    .await
                            }
                            (true, true) => {
                                executor
                                    .update_relation_in_transaction_controlled(
                                        &transaction,
                                        iid,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                        }
                        .unwrap();
                        assert_eq!(state.lock().unwrap().commits, 0);
                        transaction.commit_sdk().await.unwrap();
                        result
                    } else {
                        match (relation, controlled) {
                            (false, false) => executor.update_entity(&database, iid, &input).await,
                            (false, true) => {
                                executor
                                    .update_entity_controlled(
                                        &database,
                                        iid,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                            (true, false) => executor.update_relation(&database, iid, &input).await,
                            (true, true) => {
                                executor
                                    .update_relation_controlled(
                                        &database,
                                        iid,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                        }
                        .unwrap()
                    };
                    assert_eq!(thing.count(), usize::from(!empty));
                    assert_eq!(thing.item().map(|item| item.iid()), (!empty).then_some(iid));
                    let state = state.lock().unwrap();
                    assert_eq!(
                        state.queries.len(),
                        1,
                        "relation={relation} controlled={controlled} borrowed={borrowed}"
                    );
                    assert_eq!(state.commits, 1);
                    assert_eq!(state.rollbacks, 0);
                    let actual = (state.queries.clone(), state.given_rows.clone());
                    if let Some(expected) = &baseline {
                        assert_eq!(&actual, expected);
                    } else {
                        baseline = Some(actual);
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn controlled_single_inserts_share_the_uncontrolled_one_query_for_owned_and_borrowed_targets()
{
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::session::backend::AnswerCancellation;
    let installed = installed();
    let executor = ProjectedCrudExecutor::new(&installed);
    for relation in [false, true] {
        let input = if relation {
            membership_create(&installed)
        } else {
            person_create(&installed)
        };
        let iid = if relation { "0x20" } else { "0x10" };
        let mut baseline = None;
        let empty_cases: &[bool] = &[false, true];
        for &empty in empty_cases {
            for controlled in [false, true] {
                for borrowed in [false, true] {
                    let document = if relation {
                        membership_document(iid)
                    } else {
                        person_document(iid)
                    };
                    let (mut backend, state) = RecordingBackend::new(
                        vec![documents(if empty { vec![] } else { vec![document] })],
                        CommitBehavior::Success,
                    );
                    backend.given_enabled = true;
                    let database = Database::with_backend(Box::new(backend), "single-insert");
                    let limits = QueryExecutionResourceLimits {
                        statements: Some(1),
                        ..Default::default()
                    };
                    let cancellation = AnswerCancellation::default();
                    let thing = if borrowed {
                        let transaction =
                            database.transaction_context(TxType::Write).await.unwrap();
                        let result = match (relation, controlled) {
                            (false, false) => {
                                executor
                                    .insert_entity_in_transaction(&transaction, &input)
                                    .await
                            }
                            (false, true) => {
                                executor
                                    .insert_entity_in_transaction_controlled(
                                        &transaction,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                            (true, false) => {
                                executor
                                    .insert_relation_in_transaction(&transaction, &input)
                                    .await
                            }
                            (true, true) => {
                                executor
                                    .insert_relation_in_transaction_controlled(
                                        &transaction,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                        }
                        .unwrap();
                        assert_eq!(state.lock().unwrap().commits, 0);
                        transaction.commit_sdk().await.unwrap();
                        result
                    } else {
                        match (relation, controlled) {
                            (false, false) => executor.insert_entity(&database, &input).await,
                            (false, true) => {
                                executor
                                    .insert_entity_controlled(
                                        &database,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                            (true, false) => executor.insert_relation(&database, &input).await,
                            (true, true) => {
                                executor
                                    .insert_relation_controlled(
                                        &database,
                                        &input,
                                        limits,
                                        cancellation,
                                    )
                                    .await
                            }
                        }
                        .unwrap()
                    };
                    assert_eq!(thing.count(), usize::from(!empty));
                    assert_eq!(thing.item().map(|item| item.iid()), (!empty).then_some(iid));
                    let state = state.lock().unwrap();
                    assert_eq!(
                        state.queries.len(),
                        1,
                        "relation={relation} controlled={controlled} borrowed={borrowed}"
                    );
                    assert_eq!(state.commits, 1);
                    assert_eq!(state.rollbacks, 0);
                    let actual = (state.queries.clone(), state.given_rows.clone());
                    if let Some(expected) = &baseline {
                        assert_eq!(&actual, expected);
                    } else {
                        baseline = Some(actual);
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn controlled_single_update_preserves_captured_control_and_poison_after_dispatch() {
    use type_bridge_orm::session::backend::AnswerCancellation;
    use type_bridge_orm::{ProjectedBatchInvocationControl, QueryExecutionResourceLimits};
    let installed = installed();
    let executor = ProjectedCrudExecutor::new(&installed);
    let input = person_create(&installed);
    for expired in [false, true] {
        let cancellation = AnswerCancellation::default();
        let mut limits = QueryExecutionResourceLimits::default();
        if expired {
            limits.timeout_milliseconds = type_bridge_orm::QueryTimeout::from_milliseconds(1);
        } else {
            cancellation.cancel();
        }
        let control = ProjectedBatchInvocationControl::capture(limits, cancellation);
        if expired {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let (mut backend, state) = RecordingBackend::new(vec![], CommitBehavior::Success);
        backend.given_enabled = true;
        let database = Database::with_backend(Box::new(backend), "single-update");
        let failure = executor
            .update_entity_controlled_with_control(&database, "0x10", &input, control)
            .await
            .unwrap_err();
        assert_eq!(
            failure.code().as_str(),
            if expired {
                "transaction_deadline_exceeded"
            } else {
                "provider_cancelled"
            }
        );
        assert!(state.lock().unwrap().opens.is_empty());
    }
    for cancelled in [false, true] {
        for borrowed in [false, true] {
            let cancellation = AnswerCancellation::default();
            let mut limits = QueryExecutionResourceLimits::default();
            let mut document = person_document("0x10");
            let response = if cancelled {
                RecordingResponse::Cancel(
                    cancellation.clone(),
                    QueryResult::Documents(vec![document]),
                )
            } else {
                limits.attribute_values = 2;
                document["attributes"]["nickname"] = serde_json::json!(["extra"]);
                documents(vec![document])
            };
            let (mut backend, state) =
                RecordingBackend::new(vec![response], CommitBehavior::Success);
            backend.given_enabled = true;
            let database = Database::with_backend(Box::new(backend), "single-update");
            let failure = if borrowed {
                let transaction = database.transaction_context(TxType::Write).await.unwrap();
                let failure = executor
                    .update_entity_in_transaction_controlled(
                        &transaction,
                        "0x10",
                        &input,
                        limits,
                        cancellation,
                    )
                    .await
                    .unwrap_err();
                assert_eq!(transaction.commit_sdk().await.unwrap_err(), failure);
                transaction.rollback().await.unwrap();
                failure
            } else {
                executor
                    .update_entity_controlled(&database, "0x10", &input, limits, cancellation)
                    .await
                    .unwrap_err()
            };
            if cancelled {
                assert_eq!(failure.code().as_str(), "provider_cancelled");
            } else {
                assert_eq!(
                    failure.category(),
                    ErrorCategory::ResourceLimit,
                    "{failure:?}"
                );
            }
            let state = state.lock().unwrap();
            assert_eq!(state.queries.len(), 1);
            assert_eq!(state.commits, 0);
            assert_eq!(state.rollbacks, usize::from(borrowed || !cancelled));
        }
    }
}

#[tokio::test]
async fn controlled_empty_relation_updates_do_not_diagnose_missing_references() {
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::session::backend::AnswerCancellation;
    let installed = installed();
    let input = membership_create(&installed);
    for reference_exists in [false, true] {
        for borrowed in [false, true] {
            let references = if reference_exists {
                vec![serde_json::json!({
                    "kind0": {"kind":"value", "value":{"kind":"long", "value":"1"}},
                    "ordinal1": {"kind":"value", "value":{"kind":"long", "value":"0"}},
                    "reference2": {"kind":"value", "value":{"kind":"long", "value":"0"}},
                    "thing3": {"kind":"thing", "iid":"0x10", "type_id":{"kind":"entity", "label":"person"}}
                })]
            } else {
                vec![]
            };
            let (mut backend, state) = RecordingBackend::new(
                vec![
                    documents(vec![]),
                    RecordingResponse::Result(QueryResult::Rows(references)),
                ],
                CommitBehavior::Success,
            );
            backend.given_enabled = true;
            let database = Database::with_backend(Box::new(backend), "single-update");
            let executor = ProjectedCrudExecutor::new(&installed);
            let limits = QueryExecutionResourceLimits::default();
            let cancellation = AnswerCancellation::default();
            let result = if borrowed {
                let transaction = database.transaction_context(TxType::Write).await.unwrap();
                let result = executor
                    .update_relation_in_transaction_controlled(
                        &transaction,
                        "0x20",
                        &input,
                        limits,
                        cancellation,
                    )
                    .await
                    .unwrap();
                assert_eq!(state.lock().unwrap().commits, 0);
                transaction.commit_sdk().await.unwrap();
                result
            } else {
                executor
                    .update_relation_controlled(&database, "0x20", &input, limits, cancellation)
                    .await
                    .unwrap()
            };
            assert_eq!(result.count(), 0);
            assert!(result.items().is_empty());
            assert!(result.item().is_none());
            let state = state.lock().unwrap();
            assert_eq!(state.queries.len(), 1);
            assert_eq!((state.commits, state.rollbacks), (1, 0));
        }
    }
}

#[tokio::test]
async fn single_updates_refuse_a_foreign_iid_before_owned_commit_and_poison_borrowed_targets() {
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::session::backend::AnswerCancellation;
    let installed = installed();
    let executor = ProjectedCrudExecutor::new(&installed);
    for relation in [false, true] {
        let input = if relation {
            membership_create(&installed)
        } else {
            person_create(&installed)
        };
        let iid = if relation { "0x20" } else { "0x10" };
        for controlled in [false, true] {
            for borrowed in [false, true] {
                let document = if relation {
                    membership_document("0xff")
                } else {
                    person_document("0xff")
                };
                let (mut backend, state) =
                    RecordingBackend::new(vec![documents(vec![document])], CommitBehavior::Success);
                backend.given_enabled = true;
                let database = Database::with_backend(Box::new(backend), "single-update");
                let limits = QueryExecutionResourceLimits {
                    statements: Some(1),
                    ..Default::default()
                };
                let cancellation = AnswerCancellation::default();
                let failure = if borrowed {
                    let transaction = database.transaction_context(TxType::Write).await.unwrap();
                    let result = match (relation, controlled) {
                        (false, false) => {
                            executor
                                .update_entity_in_transaction(&transaction, iid, &input)
                                .await
                        }
                        (false, true) => {
                            executor
                                .update_entity_in_transaction_controlled(
                                    &transaction,
                                    iid,
                                    &input,
                                    limits,
                                    cancellation,
                                )
                                .await
                        }
                        (true, false) => {
                            executor
                                .update_relation_in_transaction(&transaction, iid, &input)
                                .await
                        }
                        (true, true) => {
                            executor
                                .update_relation_in_transaction_controlled(
                                    &transaction,
                                    iid,
                                    &input,
                                    limits,
                                    cancellation,
                                )
                                .await
                        }
                    }
                    .unwrap_err();
                    assert_eq!(state.lock().unwrap().commits, 0);
                    assert_eq!(transaction.commit_sdk().await.unwrap_err(), result);
                    transaction.rollback().await.unwrap();
                    result
                } else {
                    match (relation, controlled) {
                        (false, false) => executor.update_entity(&database, iid, &input).await,
                        (false, true) => {
                            executor
                                .update_entity_controlled(
                                    &database,
                                    iid,
                                    &input,
                                    limits,
                                    cancellation,
                                )
                                .await
                        }
                        (true, false) => executor.update_relation(&database, iid, &input).await,
                        (true, true) => {
                            executor
                                .update_relation_controlled(
                                    &database,
                                    iid,
                                    &input,
                                    limits,
                                    cancellation,
                                )
                                .await
                        }
                    }
                    .unwrap_err()
                };
                assert_eq!(
                    failure.code().as_str(),
                    "projected_batch_update_identity_changed"
                );
                let state = state.lock().unwrap();
                assert_eq!(
                    state.queries.len(),
                    1,
                    "relation={relation} controlled={controlled} borrowed={borrowed}"
                );
                assert_eq!(state.commits, 0);
                assert_eq!(state.rollbacks, 1);
            }
        }
    }
}

#[tokio::test]
async fn empty_relation_updates_do_not_dispatch_diagnosis_failures() {
    use type_bridge_orm::QueryExecutionResourceLimits;
    use type_bridge_orm::session::backend::AnswerCancellation;
    let installed = installed();
    let input = membership_create(&installed);
    for outcome in ["provider", "cancelled", "statement_ceiling"] {
        for borrowed in [false, true] {
            let cancellation = AnswerCancellation::default();
            let mut responses = vec![documents(vec![])];
            let mut limits = QueryExecutionResourceLimits::default();
            match outcome {
                "provider" => responses.push(RecordingResponse::Error("diagnosis-provider-secret")),
                "cancelled" => responses.push(RecordingResponse::Cancel(
                    cancellation.clone(),
                    QueryResult::Rows(vec![]),
                )),
                _ => limits.statements = Some(1),
            }
            let (mut backend, state) = RecordingBackend::new(responses, CommitBehavior::Success);
            backend.given_enabled = true;
            let database = Database::with_backend(Box::new(backend), "single-update");
            let executor = ProjectedCrudExecutor::new(&installed);
            let result = if borrowed {
                let transaction = database.transaction_context(TxType::Write).await.unwrap();
                let result = executor
                    .update_relation_in_transaction_controlled(
                        &transaction,
                        "0x20",
                        &input,
                        limits,
                        cancellation.clone(),
                    )
                    .await
                    .unwrap();
                assert_eq!(state.lock().unwrap().commits, 0);
                transaction.commit_sdk().await.unwrap();
                result
            } else {
                executor
                    .update_relation_controlled(
                        &database,
                        "0x20",
                        &input,
                        limits,
                        cancellation.clone(),
                    )
                    .await
                    .unwrap()
            };
            assert_eq!(result.count(), 0);
            assert!(result.items().is_empty());
            assert!(result.item().is_none());
            assert!(!cancellation.is_cancelled());
            let state = state.lock().unwrap();
            assert_eq!(state.queries.len(), 1);
            assert_eq!((state.commits, state.rollbacks), (1, 0));
        }
    }
}

#[tokio::test]
async fn handwritten_single_writes_materialize_all_roots_before_commit_and_attach_only_one_iid() {
    for count in [0, 1, 2] {
        for put in [false, true] {
            let installed = installed_with_authority();
            let (backend, state) = RecordingBackend::new(
                vec![documents(
                    ["0x10", "0x11"]
                        .into_iter()
                        .take(count)
                        .map(person_document)
                        .collect(),
                )],
                CommitBehavior::Success,
            );
            let db = Database::with_backend(Box::new(backend), "native-full-results");
            let manager = type_bridge_orm::_manager::EntityManager::<NativePerson>::from_registry(
                &db,
                installed.manager_registry().unwrap(),
            )
            .unwrap();
            let mut input = NativePerson {
                iid: None,
                identifier: "ada".into(),
                email: "ada@example.test".into(),
            };
            let result = if put {
                manager.put(&mut input).await
            } else {
                manager.insert(&mut input).await
            }
            .unwrap();
            assert_eq!(result.count(), count);
            assert_eq!(result.item().is_some(), count == 1);
            assert_eq!(
                input.iid.as_deref(),
                if count == 1 { Some("0x10") } else { None }
            );
            assert_eq!(
                result
                    .items()
                    .iter()
                    .map(|item| item.iid.as_deref().unwrap())
                    .collect::<Vec<_>>(),
                ["0x10", "0x11"][..count]
            );
            let state = state.lock().unwrap();
            assert_eq!(state.queries.len(), 1);
            assert_eq!((state.commits, state.rollbacks), (1, 0));
        }
    }
    let installed = installed_with_authority();
    let mut rejected = person_document("0x11");
    rejected["attributes"]["email"] = serde_json::json!("reject@example.test");
    let (backend, state) = RecordingBackend::new(
        vec![documents(vec![person_document("0x10"), rejected])],
        CommitBehavior::Success,
    );
    let db = Database::with_backend(Box::new(backend), "native-materialization-failure");
    let manager = type_bridge_orm::_manager::EntityManager::<NativePerson>::from_registry(
        &db,
        installed.manager_registry().unwrap(),
    )
    .unwrap();
    let mut input = NativePerson {
        iid: None,
        identifier: "ada".into(),
        email: "ada@example.test".into(),
    };
    assert!(matches!(
        manager.insert(&mut input).await,
        Err(OrmError::Hydration { .. })
    ));
    assert!(input.iid.is_none());
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert_eq!((state.commits, state.rollbacks), (0, 1));
}

#[tokio::test]
async fn controlled_single_mapper_cancellation_fails_before_releasing_atomicity() {
    use type_bridge_orm::projected_crud::ProjectedWriteTarget as WriteTarget;
    use type_bridge_orm::{
        AnswerCancellation, ProjectedBatchInvocationControl, ProjectedBatchOperation,
        ProjectedBatchRow, QueryExecutionResourceLimits, TransactionContextState,
    };
    let installed = installed_with_authority();
    let executor = ProjectedCrudExecutor::new(&installed);
    for borrowed in [false, true] {
        let input = person_create(&installed);
        let model = input.type_id().clone();
        let cancellation = AnswerCancellation::default();
        let control = ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::default(),
            cancellation.clone(),
        );
        let batch = executor
            .single_controlled_write_batch(
                &model,
                ProjectedBatchOperation::Insert,
                ProjectedBatchRow::Create(input),
                &control,
            )
            .unwrap();
        let (mut backend, state) = RecordingBackend::new(
            vec![documents(vec![person_document("0x10")])],
            CommitBehavior::Success,
        );
        backend.given_enabled = true;
        let db = Database::with_backend(Box::new(backend), "mapper-cancellation");
        let transaction = if borrowed {
            Some(db.transaction_context(TxType::Write).await.unwrap())
        } else {
            None
        };
        let target = transaction
            .as_ref()
            .map_or(WriteTarget::Database(&db), WriteTarget::Transaction);
        let error = executor
            .execute_controlled_single_write(target, &batch, control, |result| {
                assert_eq!(result.count(), 1);
                cancellation.cancel();
                Ok(())
            })
            .await
            .unwrap_err();
        assert_eq!(error.code().as_str(), "provider_cancelled");
        assert_eq!(state.lock().unwrap().queries.len(), 1);
        assert_eq!(state.lock().unwrap().commits, 0);
        if let Some(transaction) = transaction {
            assert_eq!(
                transaction.lifecycle_state().await,
                TransactionContextState::RollbackOnly
            );
            assert_eq!(state.lock().unwrap().rollbacks, 0);
            transaction.rollback().await.unwrap();
        }
        assert_eq!(state.lock().unwrap().rollbacks, usize::from(borrowed));
    }
}

#[tokio::test]
async fn compatibility_reads_preserve_arbitrary_first_and_native_origins_on_every_direct_target() {
    use type_bridge_orm::_dynamic::{DynamicComparisonOp, DynamicExpr};
    use type_bridge_orm::{
        ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    for borrowed in [None, Some(TxType::Read), Some(TxType::Write)] {
        for first in [false, true] {
            for present in [false, true] {
                let installed = installed_with_authority();
                let model = type_id(TypeKind::Entity, "person");
                let (mut backend, state) = RecordingBackend::new(
                    vec![documents(if present {
                        vec![person_document("0x10")]
                    } else {
                        vec![]
                    })],
                    CommitBehavior::Success,
                );
                backend.given_enabled = true;
                let database = Database::with_backend(Box::new(backend), "compatibility-read");
                let transaction = match borrowed {
                    Some(kind) => Some(database.transaction_context(kind).await.unwrap()),
                    None => None,
                };
                let target = transaction
                    .as_ref()
                    .map_or(QueryTarget::Database(&database), QueryTarget::Transaction);
                let expressions = [DynamicExpr::Compare {
                    attr_name: "email".into(),
                    operator: DynamicComparisonOp::Eq,
                    value: type_bridge_orm::value::AttributeValue::String(
                        "ada@example.test".into(),
                    ),
                }];
                let control = ProjectedManagerFilterInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                );
                let executor = ProjectedManagerFilterExecutor::new(&installed);
                let things = if first {
                    executor
                        .compatibility_first_on_target(target, &model, &expressions, control)
                        .await
                        .unwrap()
                        .into_iter()
                        .collect::<Vec<_>>()
                } else {
                    executor
                        .compatibility_all_on_target(target, &model, &expressions, control)
                        .await
                        .unwrap()
                };
                assert_eq!(things.len(), usize::from(present));
                if let Some(thing) = things.first() {
                    assert_eq!(thing.iid(), "0x10");
                    assert!(
                        thing
                            .try_to_reference(&installed)
                            .unwrap()
                            .origin_carrier()
                            .is_some()
                    );
                }
                if let Some(transaction) = &transaction {
                    assert_eq!(
                        transaction.lifecycle_state().await,
                        type_bridge_orm::TransactionContextState::Active
                    );
                }
                let state = state.lock().unwrap();
                assert_eq!(state.opens, [borrowed.unwrap_or(TxType::Read)]);
                assert_eq!(state.queries.len(), 1);
                assert_eq!(state.query_modes, ["given"]);
                assert_eq!(state.queries[0].contains("limit 1;"), first);
                assert_eq!(state.commits, 0);
                assert_eq!(state.rollbacks, 0);
                assert_eq!(state.closes, usize::from(borrowed.is_none()));
            }
        }
    }
}

#[tokio::test]
async fn compatibility_read_failure_retains_the_borrowed_write_predispatch_state() {
    use type_bridge_orm::{
        ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    let installed = installed_with_authority();
    let (mut backend, state) = RecordingBackend::new(
        vec![RecordingResponse::Error("read failed")],
        CommitBehavior::Success,
    );
    backend.given_enabled = true;
    let database = Database::with_backend(Box::new(backend), "compatibility-read-failure");
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .compatibility_all_on_target(
            QueryTarget::Transaction(&transaction),
            &type_id(TypeKind::Entity, "person"),
            &[],
            ProjectedManagerFilterInvocationControl::capture(
                Default::default(),
                Default::default(),
            ),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, type_bridge_orm::QueryTargetError::Direct(OrmError::QueryExecution(ref message)) if message == "Provider query failed")
    );
    assert_eq!(
        transaction.lifecycle_state().await,
        type_bridge_orm::TransactionContextState::Active
    );
    // A read-only plan fails before the lease has any possible mutation.
    let (mut prior_backend, _) = RecordingBackend::new(
        vec![RecordingResponse::Error("read failed")],
        CommitBehavior::Success,
    );
    prior_backend.given_enabled = true;
    let prior_database =
        Database::with_backend(Box::new(prior_backend), "prior-compatibility-read");
    let prior_transaction = prior_database
        .transaction_context(TxType::Write)
        .await
        .unwrap();
    let registry = installed.manager_registry().unwrap();
    let prior_manager = type_bridge_orm::_manager::DynamicEntityManager::with_registry_transaction(
        prior_transaction.clone(),
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    assert!(
        matches!(prior_manager.all().await.unwrap_err(), OrmError::QueryExecution(ref message) if message == "Provider query failed")
    );
    assert_eq!(
        transaction.lifecycle_state().await,
        prior_transaction.lifecycle_state().await
    );
    let state = state.lock().unwrap();
    assert_eq!(state.queries.len(), 1);
    assert_eq!((state.commits, state.rollbacks, state.closes), (0, 0, 0));
}

#[tokio::test]
async fn compatibility_scalar_reads_share_plan_answers_on_owned_read_and_write_targets() {
    use type_bridge_orm::{
        ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    for borrowed in [None, Some(TxType::Read), Some(TxType::Write)] {
        let installed = installed_with_authority();
        let model = type_id(TypeKind::Entity, "person");
        let (mut backend, state) = RecordingBackend::new(
            vec![
                RecordingResponse::Result(QueryResult::Rows(vec![
                    serde_json::json!({"PlanCount":{"kind":"value","value":CanonicalValue::Long(3)}}),
                ])),
                RecordingResponse::Result(QueryResult::Rows(vec![
                    serde_json::json!({"root0":{"kind":"thing","iid":"0x10","type_id":{"kind":"entity","label":"person"}}}),
                ])),
                RecordingResponse::Result(QueryResult::Rows(vec![])),
                RecordingResponse::Result(QueryResult::Rows(vec![
                    serde_json::json!({"PlanCount":{"kind":"value","value":CanonicalValue::Long(-1)}}),
                ])),
            ],
            CommitBehavior::Success,
        );
        backend.given_enabled = true;
        let database = Database::with_backend(Box::new(backend), "compatibility-scalar");
        let transaction = match borrowed {
            Some(kind) => Some(database.transaction_context(kind).await.unwrap()),
            None => None,
        };
        let target = transaction
            .as_ref()
            .map_or(QueryTarget::Database(&database), QueryTarget::Transaction);
        let control = || {
            ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default())
        };
        let executor = ProjectedManagerFilterExecutor::new(&installed);
        assert_eq!(
            executor
                .compatibility_count_on_target(target, &model, &[], control())
                .await
                .unwrap(),
            3
        );
        assert!(
            executor
                .compatibility_exists_on_target(target, &model, &[], control())
                .await
                .unwrap()
        );
        assert!(
            !executor
                .compatibility_exists_on_target(target, &model, &[], control())
                .await
                .unwrap()
        );
        assert_eq!(
            executor
                .compatibility_count_on_target(target, &model, &[], control())
                .await
                .unwrap_err()
                .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read)
                .code()
                .as_str(),
            // The plan answer refuses a negative count before the manager reads it.
            "query_plan_answer_shape"
        );
        let state = state.lock().unwrap();
        assert_eq!(state.queries.len(), 4);
        assert_eq!(state.commits, 0);
        assert_eq!(state.rollbacks, 0);
        assert_eq!(state.closes, if borrowed.is_some() { 0 } else { 4 });
    }
}

#[tokio::test]
async fn compatibility_read_admission_checks_budget_and_cancellation_before_provider_io() {
    use type_bridge_orm::{
        AnswerCancellation, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, QueryExecutionResourceLimits, QueryTarget,
    };
    let installed = installed_with_authority();
    let model = type_id(TypeKind::Entity, "person");
    let (backend, state) = RecordingBackend::new(vec![], CommitBehavior::Success);
    let database = Database::with_backend(Box::new(backend), "compatibility-preflight");
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let diagnostic = executor
        .compatibility_all_on_target(
            QueryTarget::Database(&database),
            &model,
            &[],
            ProjectedManagerFilterInvocationControl::capture(
                QueryExecutionResourceLimits {
                    bytes: 1,
                    ..Default::default()
                },
                AnswerCancellation::default(),
            ),
        )
        .await
        .unwrap_err()
        .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read);
    assert_eq!(
        diagnostic.code().as_str(),
        type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT.as_str()
    );
    let cancellation = AnswerCancellation::default();
    cancellation.cancel();
    let diagnostic = executor
        .compatibility_count_on_target(
            QueryTarget::Database(&database),
            &model,
            &[],
            ProjectedManagerFilterInvocationControl::capture(Default::default(), cancellation),
        )
        .await
        .unwrap_err()
        .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read);
    assert_eq!(diagnostic.code().as_str(), "provider_cancelled");
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.queries.is_empty());
}

fn manager_statement_capture() -> (Arc<Mutex<Vec<String>>>, tracing::Dispatch) {
    use tracing_subscriber::layer::SubscriberExt;
    let events = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let dispatch = type_bridge_orm::debug::scoped(
        tracing_subscriber::registry()
            .with(tracing_subscriber::EnvFilter::new("type_bridge=trace"))
            .with(type_bridge_orm::debug::DebugLayer(Arc::new(move |event| {
                if event.name == "type_bridge.io.provider.statement" {
                    captured
                        .lock()
                        .unwrap()
                        .push(event.fields["statement"].as_str().unwrap().to_owned());
                }
            }))),
    );
    (events, dispatch)
}

#[tokio::test]
async fn native_manager_with_given_disabled_hides_write_fields_and_provider_errors() {
    use tracing::instrument::WithSubscriber;
    use type_bridge_orm::value::AttributeValue;
    let registry = installed_with_authority().manager_registry().unwrap();
    let descriptor = registry.entity("person").unwrap();
    let marker = "private-write-field-marker";
    let (mut backend, state) = RecordingBackend::new(
        vec![RecordingResponse::Error("echo private-write-field-marker")],
        CommitBehavior::Success,
    );
    backend.given_enabled = false;
    backend.given_transport_enabled = false;
    let database = Database::with_backend(Box::new(backend), "literal-manager-write");
    let manager = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
        &database,
        Arc::clone(&registry),
        descriptor,
    );
    let (events, dispatch) = manager_statement_capture();
    let error = manager
        .insert(&vec![(
            "identifier".into(),
            AttributeValue::String(marker.into()),
        )])
        .with_subscriber(dispatch)
        .await
        .unwrap_err();
    assert!(!format!("{error} {error:?}").contains(marker));
    assert!(
        state
            .lock()
            .unwrap()
            .queries
            .iter()
            .any(|wire| wire.contains(marker))
    );
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert!(events[0].contains("{write_value_"));
    assert!(!events[0].contains(marker));
}

#[tokio::test]
async fn direct_manager_list_filter_and_iid_trace_the_explained_statements() {
    use tracing::instrument::WithSubscriber;
    use type_bridge_orm::_dynamic::{DynamicComparisonOp, DynamicExpr};
    use type_bridge_orm::execution_program::ExplainedStep;
    use type_bridge_orm::{
        MatchMode, ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl,
        ProjectedManagerReadTerminal, QueryTarget,
    };
    let installed = installed_with_authority();
    let model = type_id(TypeKind::Entity, "person");
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let control =
        || ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default());
    let filter_marker = "manager-private@example.test";
    let iid = "0xaabb";
    for given in [true, false] {
        for expressions in [
            vec![],
            vec![DynamicExpr::Compare {
                attr_name: "email".into(),
                operator: DynamicComparisonOp::Eq,
                value: type_bridge_orm::value::AttributeValue::String(filter_marker.into()),
            }],
            vec![DynamicExpr::Iid { iid: iid.into() }],
        ] {
            let (mut backend, state) = RecordingBackend::new(
                vec![documents(vec![person_document(iid)])],
                CommitBehavior::Success,
            );
            backend.given_enabled = given;
            backend.given_transport_enabled = given;
            let database = Database::with_backend(Box::new(backend), "manager-read-inspection");
            let target = QueryTarget::Database(&database);
            let explanation = executor
                .explain_compatibility_on_target(
                    target,
                    &model,
                    &expressions,
                    MatchMode::Exact,
                    ProjectedManagerReadTerminal::All,
                    control(),
                )
                .unwrap();
            let json = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();
            let [ExplainedStep::Bound { plan, .. }] = &explanation.steps[..] else {
                panic!("bound read")
            };
            assert!(state.lock().unwrap().queries.is_empty());
            let (events, dispatch) = manager_statement_capture();
            let result = executor
                .compatibility_all_on_target(target, &model, &expressions, control())
                .with_subscriber(dispatch)
                .await
                .unwrap();
            assert_eq!(result[0].iid(), iid);
            let events = events.lock().unwrap();
            assert_eq!(*events, plan.statements);
            assert_eq!(events.len(), 1);
            for marker in [filter_marker, iid] {
                assert!(!json.contains(marker) && !events[0].contains(marker));
            }
            let state = state.lock().unwrap();
            match expressions.first() {
                Some(DynamicExpr::Iid { .. }) => assert!(state.queries[0].contains(iid)),
                Some(DynamicExpr::Compare { .. }) if !given => {
                    assert!(state.queries[0].contains(filter_marker))
                }
                _ => {}
            }
        }
    }
}

#[tokio::test]
async fn borrowed_manager_reads_use_the_transaction_given_transport_capability() {
    use type_bridge_orm::_dynamic::{DynamicComparisonOp, DynamicExpr};
    use type_bridge_orm::{
        ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    for given in [false, true] {
        let installed = installed_with_authority();
        let (mut backend, state) = RecordingBackend::new(
            vec![documents(vec![person_document("0x10")])],
            CommitBehavior::Success,
        );
        backend.given_enabled = true;
        backend.given_transport_enabled = given;
        let database = Database::with_backend(Box::new(backend), "manager-read-transport");
        let transaction = database.transaction_context(TxType::Write).await.unwrap();
        let things = ProjectedManagerFilterExecutor::new(&installed)
            .compatibility_all_on_target(
                QueryTarget::Transaction(&transaction),
                &type_id(TypeKind::Entity, "person"),
                &[DynamicExpr::Compare {
                    attr_name: "email".into(),
                    operator: DynamicComparisonOp::Eq,
                    value: type_bridge_orm::value::AttributeValue::String(
                        "ada@example.test".into(),
                    ),
                }],
                ProjectedManagerFilterInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                ),
            )
            .await
            .unwrap();
        assert_eq!(things.len(), 1);
        assert_eq!(things[0].iid(), "0x10");
        assert_eq!(
            transaction.lifecycle_state().await,
            type_bridge_orm::TransactionContextState::Active
        );
        let state = state.lock().unwrap();
        assert_eq!(
            state.query_modes,
            [if given { "given" } else { "canonical" }]
        );
        assert_eq!(state.queries.len(), 1);
        assert_eq!((state.commits, state.rollbacks, state.closes), (0, 0, 0));
    }
}

#[tokio::test]
async fn subtype_manager_reads_share_native_origins_and_keep_exact_and_iid_fences() {
    use type_bridge_orm::{
        ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    for borrowed in [None, Some(TxType::Read), Some(TxType::Write)] {
        let installed = installed_with_authority();
        let root = type_id(TypeKind::Entity, "actor");
        let (mut backend, state) = RecordingBackend::new(
            vec![
                documents(vec![person_document("0x10")]),
                documents(vec![person_document("0x10")]),
                RecordingResponse::Result(QueryResult::Rows(vec![
                    serde_json::json!({"PlanCount":{"kind":"value","value":CanonicalValue::Long(1)}}),
                ])),
                documents(vec![]),
                documents(vec![person_document("0x11")]),
                documents(vec![person_document("0x10")]),
                documents(vec![event_document("0x10")]),
            ],
            CommitBehavior::Success,
        );
        backend.given_enabled = true;
        let database = Database::with_backend(Box::new(backend), "subtype-native-read");
        let transaction = match borrowed {
            Some(kind) => Some(database.transaction_context(kind).await.unwrap()),
            None => None,
        };
        let target = transaction
            .as_ref()
            .map_or(QueryTarget::Database(&database), QueryTarget::Transaction);
        let executor = ProjectedManagerFilterExecutor::new(&installed);
        let control = || {
            ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default())
        };
        let all = executor
            .all_including_subtypes_on_target(target, &root, control())
            .await
            .unwrap();
        let one = executor
            .get_by_iid_including_subtypes_on_target(target, &root, "0x10", control())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(all.len(), 1);
        for thing in [&all[0], &one] {
            assert_eq!(thing.type_id(), &type_id(TypeKind::Entity, "person"));
            assert_eq!(thing.iid(), "0x10");
            assert!(
                thing
                    .try_to_reference(&installed)
                    .unwrap()
                    .origin_carrier()
                    .is_some()
            );
        }
        assert_eq!(
            executor
                .count_including_subtypes_on_target(target, &root, control())
                .await
                .unwrap(),
            1
        );
        assert!(
            executor
                .get_by_iid_including_subtypes_on_target(target, &root, "0x10", control())
                .await
                .unwrap()
                .is_none()
        );
        let wrong_iid = executor
            .get_by_iid_including_subtypes_on_target(target, &root, "0x10", control())
            .await
            .unwrap_err()
            .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read);
        assert_eq!(wrong_iid.code().as_str(), "hydrated_iid_mismatch");
        let abstract_default = executor
            .compatibility_all_on_target(target, &root, &[], control())
            .await
            .unwrap();
        assert_eq!(abstract_default.len(), 1);
        assert_eq!(
            abstract_default[0].type_id(),
            &type_id(TypeKind::Entity, "person")
        );
        let wrong_exact = executor
            .compatibility_all_on_target(
                target,
                &type_id(TypeKind::Entity, "person"),
                &[],
                control(),
            )
            .await
            .unwrap_err()
            .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read);
        assert_eq!(wrong_exact.category(), ErrorCategory::ResultDecode);
        let state = state.lock().unwrap();
        assert_eq!(state.queries.len(), 7);
        assert!(
            state.queries[..6]
                .iter()
                .all(|query| query.contains("isa actor") && !query.contains("isa! actor"))
        );
        assert!(state.queries[6].contains("isa! person"));
        assert_eq!((state.commits, state.rollbacks), (0, 0));
    }
}

#[tokio::test]
async fn ordered_repeated_players_keep_positions_until_all_write_entrypoints_refuse_before_io() {
    use type_bridge_orm::{
        ProjectedBatch, ProjectedBatchExecutor, ProjectedBatchInvocationControl,
        ProjectedBatchOperation, ProjectedBatchRow,
    };
    let schema = ORDERED_SCHEMA.replace("        distinct: true\n", "");
    let installed = installed_ordered_with_schema(&schema);
    let relation = type_id(TypeKind::Relation, "collaboration");
    let role = RoleId::new("collaboration", "participant").unwrap();
    let create = |installed: &InstalledRuntimeProjection| {
        ProjectedCreate::try_new(
            installed,
            relation.clone(),
            vec![],
            vec![(
                role.clone(),
                ["0x10", "0x11", "0x10"]
                    .into_iter()
                    .map(|iid| {
                        ProjectedReference::try_new(
                            installed,
                            type_id(TypeKind::Entity, "person"),
                            Some(iid.into()),
                            vec![],
                        )
                        .unwrap()
                    })
                    .collect(),
            )],
        )
    };
    let input = create(&installed).unwrap();
    let assert_sequence = |input: &ProjectedCreate| {
        assert_eq!(
            input.roles()[&role]
                .iter()
                .map(|player| player.iid().unwrap())
                .collect::<Vec<_>>(),
            ["0x10", "0x11", "0x10"]
        );
    };
    assert_sequence(&input);
    let distinct = create(&installed_ordered()).unwrap_err();
    assert_eq!(distinct.code().as_str(), "ordered_distinct_duplicate");
    assert!(
        distinct
            .path()
            .contains(&type_bridge_contract::sdk_diagnostic::SdkDiagnosticPathSegment::Index(2))
    );

    for operation in ["insert", "put", "put_many", "update"] {
        let (mut backend, state) = RecordingBackend::new(vec![], CommitBehavior::Success);
        backend.given_enabled = true;
        let database = Database::with_backend(Box::new(backend), "ordered-repeats");
        let crud = ProjectedCrudExecutor::new(&installed);
        let failure = match operation {
            "insert" => crud.insert_relation(&database, &input).await.unwrap_err(),
            "put" => crud.put_relation(&database, &input).await.unwrap_err(),
            "update" => crud
                .update_relation(&database, "0x20", &input)
                .await
                .unwrap_err(),
            _ => {
                let batch = ProjectedBatch::try_new(
                    &installed,
                    relation.clone(),
                    ProjectedBatchOperation::Put,
                    vec![
                        ProjectedBatchRow::Create(input.clone()),
                        ProjectedBatchRow::Create(input.clone()),
                    ],
                )
                .unwrap();
                for index in 0..batch.len() {
                    let Some((_, ProjectedBatchRow::Create(value))) = batch.row_at(index) else {
                        panic!("put row")
                    };
                    assert_sequence(value);
                }
                let failure = ProjectedBatchExecutor::new(&installed)
                    .execute(
                        &database,
                        &batch,
                        ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .await
                    .unwrap_err();
                for index in 0..batch.len() {
                    let Some((_, ProjectedBatchRow::Create(value))) = batch.row_at(index) else {
                        panic!("put row")
                    };
                    assert_sequence(value);
                }
                failure
            }
        };
        assert_eq!(
            failure.code().as_str(),
            "query_plan_ordered_collection_unsupported",
            "{operation}"
        );
        assert_eq!(failure.category(), ErrorCategory::UnsupportedCapability);
        assert_sequence(&input);
        let state = state.lock().unwrap();
        assert!(state.opens.is_empty(), "{operation}");
        assert!(state.queries.is_empty(), "{operation}");
        assert_eq!((state.commits, state.rollbacks, state.closes), (0, 0, 0));
    }
}

#[tokio::test]
async fn keyword_and_iid_manager_reads_explain_the_statement_ceiling_execution_applies() {
    use type_bridge_orm::_dynamic::DynamicExpr;
    use type_bridge_orm::{
        MatchMode, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, ProjectedManagerReadTerminal, QueryTarget,
    };
    let installed = installed_with_authority();
    let model = type_id(TypeKind::Entity, "person");
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let control = |statements| {
        ProjectedManagerFilterInvocationControl::capture(
            type_bridge_orm::QueryExecutionResourceLimits {
                statements,
                ..Default::default()
            },
            Default::default(),
        )
    };
    let code = |error: type_bridge_orm::QueryTargetError| {
        error
            .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read)
            .code()
            .as_str()
            .to_owned()
    };
    let iid_filter = ProjectedManagerFilter::try_new(&installed, model.clone())
        .and_then(|filter| {
            filter.try_and_iid(
                &installed,
                &type_bridge_contract::id::Iid::new("0x10").unwrap(),
            )
        })
        .unwrap();
    for statements in [Some(0), Some(1), None] {
        for read in ["keyword_all", "keyword_count", "iid_first"] {
            let (backend, state) = RecordingBackend::new(
                vec![documents(vec![person_document("0x10")])],
                CommitBehavior::Success,
            );
            let database = Database::with_backend(Box::new(backend), "manager-read-ceiling");
            let target = QueryTarget::Database(&database);
            let (explained, executed) = match read {
                "keyword_all" => (
                    executor.explain_compatibility_on_target(
                        target,
                        &model,
                        &[DynamicExpr::Iid { iid: "0x10".into() }],
                        MatchMode::Exact,
                        ProjectedManagerReadTerminal::All,
                        control(statements),
                    ),
                    executor
                        .compatibility_all_on_target(
                            target,
                            &model,
                            &[DynamicExpr::Iid { iid: "0x10".into() }],
                            control(statements),
                        )
                        .await
                        .map(|_| ()),
                ),
                "keyword_count" => (
                    executor.explain_compatibility_on_target(
                        target,
                        &model,
                        &[],
                        MatchMode::Exact,
                        ProjectedManagerReadTerminal::Count,
                        control(statements),
                    ),
                    executor
                        .compatibility_count_on_target(target, &model, &[], control(statements))
                        .await
                        .map(|_| ()),
                ),
                _ => (
                    executor.explain_on_target(
                        target,
                        &iid_filter,
                        ProjectedManagerReadTerminal::First,
                        control(statements),
                    ),
                    executor
                        .first_on_target(target, &iid_filter, control(statements))
                        .await
                        .map(|_| ()),
                ),
            };
            let sent = state.lock().unwrap().queries.len();
            match statements {
                Some(0) => {
                    // Execution refuses before sending a statement; explain refuses alike.
                    assert_eq!(sent, 0, "{read}");
                    let executed = code(executed.unwrap_err());
                    assert_eq!(
                        executed,
                        type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str(),
                        "{read}"
                    );
                    assert_eq!(code(explained.unwrap_err()), executed, "{read}");
                }
                _ => {
                    let explained = explained.unwrap();
                    assert!(sent > 0, "{read}");
                    assert_eq!(
                        explained.possible_statement_limit_refusal,
                        statements.filter(|_| explained.read_statements.max.is_none()),
                        "{read}"
                    );
                }
            }
        }
    }
}
