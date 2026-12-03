#[path = "support/native_batch.rs"]
mod native_batch;
mod native_batch_answer_item {
    pub use type_bridge_orm::session::backend::{AnswerItem, QueryResult};
}
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use type_bridge_contract::error_code::ErrorCategory;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
use type_bridge_contract::schema::{DocumentId, OwnsFactId};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticMessage, SdkDiagnosticName, SdkDiagnosticPathSegment,
    SdkExecutionDiagnostic, SdkQueryDiagnosticPathKind,
};
use type_bridge_contract::temporal::CanonicalDuration;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_core_lib::version::Version;
use type_bridge_orm::session::backend::{
    AnswerConsumer, AnswerControl, BoundedAnswerLimits, BoundedAnswerReader, BoundedAnswerStats,
    BoxFuture, DriverBackend, GivenRowsSpec, QueryResult, TransactionOps,
};
use type_bridge_orm::{
    AnswerCancellation, ClassifiedCommitError, CommitFailureCertainty, Database,
    InstalledRuntimeProjection, OrmError, ProjectedAttributeValue, ProjectedBatch,
    ProjectedBatchExecutor, ProjectedBatchInvocationControl, ProjectedBatchOperation,
    ProjectedBatchResult, ProjectedBatchRow, ProjectedCreate, ProjectedReference,
    QueryExecutionResourceLimits, TransactionContextState, TxType,
};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

const SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  tag: { value: string }
  lag: { value: duration }
entities:
  person:
    owns:
      identifier: { key: true }
      tag: { card: { min: 0 } }
      lag: { card: { min: 0 } }
relations:
  membership:
    owns:
      identifier: { key: true }
    relates:
      member: { card: { min: 0, max: 4 } }
plays:
  person:
    membership: [member]
"#;

#[derive(Default)]
struct State {
    dispatched_limits: Vec<(u64, u64)>,
    allow_materializing: bool,
    opens: Vec<TxType>,
    calls: Vec<(String, GivenRowsSpec)>,
    responses: VecDeque<Response>,
    commits: usize,
    rollbacks: usize,
}

enum Response {
    Rows(Vec<Value>),
    ReferenceGuard(Vec<Value>),
    Documents(Vec<Value>),
    ProviderAfter(Vec<Value>),
    CancelAfter(Vec<Value>, AnswerCancellation),
    PendingAfter(Vec<Value>),
    Underreported(Vec<Value>),
    ReportedStats(BoundedAnswerStats),
    Error(&'static str),
}

fn reference_proof_row(
    source: &str,
    documents: &[Value],
) -> type_bridge_orm::session::backend::AnswerItem {
    let names = source
        .rsplit("select ")
        .next()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .split(',')
        .map(|name| name.trim().trim_start_matches('$'))
        .collect::<Vec<_>>();
    let mut row = serde_json::Map::new();
    for &[ordinal_name, identity_name] in names.as_chunks::<2>().0 {
        let marker = format!("let ${ordinal_name} = ");
        let ordinal: usize = source
            .split(&marker)
            .nth(1)
            .expect("reference ordinal assignment")
            .split(';')
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        row.insert(
            ordinal_name.into(),
            json!({"kind":"value", "value":CanonicalValue::Long(ordinal as i64)}),
        );
        let identity = documents
            .iter()
            .find(|document| document["ordinal"].as_u64() == Some(ordinal as u64));
        row.insert(identity_name.into(), identity.map_or_else(|| json!({"kind":"absent"}), |document| json!({"kind":"thing", "iid":document["iid"], "type_id":{"kind":"entity", "label":document["_type"]}})));
    }
    type_bridge_orm::session::backend::AnswerItem::Row(row.into())
}

#[derive(Clone, Copy)]
enum CommitBehavior {
    Success,
    Failure,
}

struct RecordingBackend {
    state: Arc<Mutex<State>>,
    version: Option<Version>,
    given: bool,
    commit: CommitBehavior,
}

impl DriverBackend for RecordingBackend {
    fn match_capabilities(&self) -> type_bridge_orm::CapabilitySet {
        if self.state.lock().unwrap().allow_materializing {
            type_bridge_orm::CapabilitySet::all()
        } else {
            type_bridge_orm::CapabilitySet::new()
        }
    }

    fn open_transaction(
        &self,
        _database: &str,
        tx_type: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        self.state.lock().unwrap().opens.push(tx_type);
        let transaction = RecordingTransaction {
            state: Arc::clone(&self.state),
            given: self.given,
            commit: self.commit,
        };
        Box::pin(async move { Ok(Box::new(transaction) as Box<dyn TransactionOps>) })
    }

    fn is_open(&self) -> bool {
        true
    }

    fn server_version(&self) -> Option<Version> {
        self.version.clone()
    }

    fn supports_given_rows(&self) -> bool {
        self.given
    }
}

struct RecordingTransaction {
    state: Arc<Mutex<State>>,
    given: bool,
    commit: CommitBehavior,
}

impl TransactionOps for RecordingTransaction {
    fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.query_with_rows(
            typeql,
            GivenRowsSpec {
                variables: vec![],
                rows: vec![],
            },
        )
    }

    fn query_with_rows(
        &mut self,
        typeql: &str,
        rows: GivenRowsSpec,
    ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        let result = {
            let mut state = self.state.lock().unwrap();
            assert!(
                state.allow_materializing,
                "projected batch used a materializing query seam"
            );
            state.calls.push((typeql.to_owned(), rows));
            match state.responses.pop_front().expect("materializing response") {
                Response::Documents(documents) => {
                    native_batch::result(typeql, QueryResult::Documents(documents))
                }
                Response::Rows(rows) => QueryResult::Rows(rows),
                _ => panic!("materializing response"),
            }
        };
        Box::pin(async move { Ok(result) })
    }

    fn query_bounded<'a>(
        &'a mut self,
        typeql: &'a str,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
        self.query_with_rows_bounded(
            typeql,
            GivenRowsSpec {
                variables: vec![],
                rows: vec![],
            },
            limits,
            consumer,
        )
    }

    fn query_with_rows_bounded<'a>(
        &'a mut self,
        typeql: &'a str,
        rows: GivenRowsSpec,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
        let response = {
            let mut state = self.state.lock().unwrap();
            state
                .dispatched_limits
                .push((limits.max_items, limits.max_bytes));
            state.calls.push((typeql.to_owned(), rows));
            if typeql.contains("$reference_ordinal") {
                let Some(Response::ReferenceGuard(documents)) = state.responses.front() else {
                    panic!("explicit reference guard evidence");
                };
                Response::ReferenceGuard(documents.clone())
            } else {
                if matches!(state.responses.front(), Some(Response::ReferenceGuard(_))) {
                    state.responses.pop_front();
                }
                state
                    .responses
                    .pop_front()
                    .expect("unexpected projected batch provider call")
            }
        };
        let source = typeql.to_owned();
        Box::pin(async move {
            let shape = native_batch::FixtureSource::new(&source);
            let mut reader = BoundedAnswerReader::new(limits);
            reader.check_before_read()?;
            let mut deliver = |documents: Vec<Value>| -> Result<(), OrmError> {
                for document in documents {
                    if reader.accept(shape.item(document), consumer)? == AnswerControl::Stop {
                        break;
                    }
                }
                Ok(())
            };
            match response {
                Response::Rows(rows) => {
                    for row in rows {
                        if reader.accept(
                            type_bridge_orm::session::backend::AnswerItem::Row(row),
                            consumer,
                        )? == AnswerControl::Stop
                        {
                            break;
                        }
                    }
                    Ok(reader.stats())
                }
                Response::ReferenceGuard(documents) => {
                    reader.accept(reference_proof_row(&source, &documents), consumer)?;
                    Ok(reader.stats())
                }
                Response::Documents(documents) => {
                    deliver(documents)?;
                    Ok(reader.stats())
                }
                Response::ProviderAfter(documents) => {
                    deliver(documents)?;
                    Err(OrmError::QueryExecution("stream failed".to_owned()))
                }
                Response::CancelAfter(documents, cancellation) => {
                    deliver(documents)?;
                    cancellation.cancel();
                    std::future::pending().await
                }
                Response::PendingAfter(documents) => {
                    deliver(documents)?;
                    std::future::pending().await
                }
                Response::ReportedStats(stats) => Ok(stats),
                Response::Underreported(documents) => {
                    for document in documents {
                        if consumer.accept(shape.item(document))? == AnswerControl::Stop {
                            break;
                        }
                    }
                    Ok(BoundedAnswerStats::default())
                }
                Response::Error(message) => Err(OrmError::QueryExecution(message.to_owned())),
            }
        })
    }

    fn supports_given_rows(&self) -> bool {
        self.given
    }

    fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { panic!("projected batch used the unclassified commit seam") })
    }

    fn commit_classified(&mut self) -> BoxFuture<'_, Result<(), ClassifiedCommitError>> {
        self.state.lock().unwrap().commits += 1;
        let behavior = self.commit;
        Box::pin(async move {
            match behavior {
                CommitBehavior::Success => Ok(()),
                CommitBehavior::Failure => Err(ClassifiedCommitError::Driver {
                    certainty: CommitFailureCertainty::DefinitelyAborted,
                    message: "commit failed".to_owned(),
                }),
            }
        })
    }

    fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.lock().unwrap().rollbacks += 1;
        Box::pin(async { Ok(()) })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { Ok(()) })
    }
}

fn fixture(
    responses: Vec<Response>,
    version: Version,
    given: bool,
    commit: CommitBehavior,
) -> (Database, Arc<Mutex<State>>) {
    let state = Arc::new(Mutex::new(State {
        responses: responses.into(),
        ..State::default()
    }));
    let backend = RecordingBackend {
        state: Arc::clone(&state),
        version: Some(version),
        given,
        commit,
    };
    (
        Database::with_backend(Box::new(backend), "batch-test"),
        state,
    )
}

fn installed() -> InstalledRuntimeProjection {
    installed_with_schema(SCHEMA, ProjectionHandler::python_v1())
}

fn installed_with_schema(schema: &str, handler: ProjectionHandler) -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("projected-batch-executor.yaml").unwrap(),
        schema,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(
        project(
            &resolved,
            BindingTarget::Python,
            &ProjectionConfig::python(),
            &[handler],
            &[],
        )
        .unwrap(),
    )
    .unwrap()
}

fn installed_for_manager_reads() -> InstalledRuntimeProjection {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("recorded-manager.yaml").unwrap(), SCHEMA)])
            .unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let context = type_bridge_schema::ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new("recorded-manager").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        type_bridge_schema::schema_authority_capability_vocabulary(),
    );
    let verified = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &context,
    )
    .unwrap();
    installed().with_schema_authority(&verified)
}

fn installed_with_ordered_role() -> InstalledRuntimeProjection {
    let schema = SCHEMA
        .replace(
            "member: { card: { min: 0, max: 4 } }",
            "member: { card: { min: 0, max: 4 } }\n      participant: { card: { min: 0, max: 3 }, ordered: true }",
        )
        .replace("membership: [member]", "membership: [member, participant]");
    installed_with_schema(&schema, ProjectionHandler::python_v2())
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

fn person_create(installed: &InstalledRuntimeProjection, identifier: &str) -> ProjectedCreate {
    let person = type_id(TypeKind::Entity, "person");
    ProjectedCreate::try_new(
        installed,
        person.clone(),
        vec![(
            field(&person, "identifier"),
            vec![string_value(installed, "identifier", identifier)],
        )],
        vec![],
    )
    .unwrap()
}

fn membership_create(
    installed: &InstalledRuntimeProjection,
    identifier: &str,
    player_iid: &str,
) -> ProjectedCreate {
    let person = type_id(TypeKind::Entity, "person");
    let player =
        ProjectedReference::try_new(installed, person, Some(player_iid.to_owned()), vec![])
            .unwrap();
    membership_create_with_reference(installed, identifier, player)
}

fn membership_create_by_key(
    installed: &InstalledRuntimeProjection,
    identifier: &str,
    player_key: &str,
) -> ProjectedCreate {
    let person = type_id(TypeKind::Entity, "person");
    let player = ProjectedReference::try_new(
        installed,
        person.clone(),
        None,
        vec![(
            field(&person, "identifier"),
            string_value(installed, "identifier", player_key),
        )],
    )
    .unwrap();
    membership_create_with_reference(installed, identifier, player)
}

fn membership_create_with_reference(
    installed: &InstalledRuntimeProjection,
    identifier: &str,
    player: ProjectedReference,
) -> ProjectedCreate {
    let membership = type_id(TypeKind::Relation, "membership");
    ProjectedCreate::try_new(
        installed,
        membership.clone(),
        vec![(
            field(&membership, "identifier"),
            vec![string_value(installed, "identifier", identifier)],
        )],
        vec![(RoleId::new("membership", "member").unwrap(), vec![player])],
    )
    .unwrap()
}

fn control() -> ProjectedBatchInvocationControl {
    ProjectedBatchInvocationControl::capture(
        QueryExecutionResourceLimits::default(),
        AnswerCancellation::default(),
    )
}

fn person_document(ordinal: usize, iid: &str, identifier: &str) -> Value {
    json!({
        "ordinal": ordinal,
        "_iid": iid,
        "_type": "person",
        "attributes": {"identifier": [{"value": identifier}]}
    })
}

fn membership_document(ordinal: usize, iid: &str, identifier: &str, player_iid: &str) -> Value {
    json!({
        "ordinal": ordinal,
        "_iid": iid,
        "_type": "membership",
        "attributes": {"identifier": [{"value": identifier}]},
        "role_players": [{
            "role": "member",
            "iid": player_iid,
            "type_name": "person",
            "attributes": {"identifier": [{"value": "player-key"}]}
        }]
    })
}

#[derive(Clone, Copy, Debug)]
enum BatchKind {
    Entity,
    Relation,
}

fn three_row_batch(installed: &InstalledRuntimeProjection, kind: BatchKind) -> ProjectedBatch {
    match kind {
        BatchKind::Entity => ProjectedBatch::try_new(
            installed,
            type_id(TypeKind::Entity, "person"),
            ProjectedBatchOperation::Insert,
            (0..3)
                .map(|ordinal| {
                    ProjectedBatchRow::Create(person_create(
                        installed,
                        &format!("person-{ordinal}"),
                    ))
                })
                .collect(),
        ),
        BatchKind::Relation => ProjectedBatch::try_new(
            installed,
            type_id(TypeKind::Relation, "membership"),
            ProjectedBatchOperation::Insert,
            (0..3)
                .map(|ordinal| {
                    ProjectedBatchRow::Create(membership_create(
                        installed,
                        &format!("membership-{ordinal}"),
                        &format!("0x1{ordinal}"),
                    ))
                })
                .collect(),
        ),
    }
    .unwrap()
}

fn hydration_documents(kind: BatchKind) -> Vec<Value> {
    (0..3)
        .map(|ordinal| match kind {
            BatchKind::Entity => person_document(
                ordinal,
                &format!("0x2{ordinal}"),
                &format!("person-{ordinal}"),
            ),
            BatchKind::Relation => {
                let mut document = membership_document(
                    ordinal,
                    &format!("0x3{ordinal}"),
                    &format!("membership-{ordinal}"),
                    &format!("0x1{ordinal}"),
                );
                document["role_players"][0]["role"] = json!("membership:member");
                document
            }
        })
        .collect()
}

fn successful_responses(kind: BatchKind) -> Vec<Response> {
    vec![Response::Documents(hydration_documents(kind))]
}

fn assert_native_fixture(source: &str, relative: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(relative);
    if std::env::var("TYPE_BRIDGE_UPDATE_PLAN_FIXTURES").as_deref() == Ok("1") {
        std::fs::write(&path, source).unwrap();
    }
    assert_eq!(source, std::fs::read_to_string(path).unwrap());
}

fn assert_abandoned_atomic_failure(state: &Arc<Mutex<State>>) {
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!((state.rollbacks, state.commits), (0, 0));
    assert!(state.responses.is_empty());
}

fn assert_owned_atomic_failure(state: &Arc<Mutex<State>>, expected_calls: usize) {
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), expected_calls);
    assert_eq!(state.rollbacks, 1);
    assert_eq!(state.commits, 0);
    assert!(state.responses.is_empty());
}

#[tokio::test]
async fn empty_and_missing_given_transport_reject_without_transaction_or_provider_work() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let empty = ProjectedBatch::try_new(
        &installed,
        person.clone(),
        ProjectedBatchOperation::Insert,
        vec![],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 11, 5),
        false,
        CommitBehavior::Success,
    );
    assert_eq!(
        ProjectedBatchExecutor::new(&installed)
            .execute(&database, &empty, control())
            .await
            .unwrap(),
        ProjectedBatchResult::Things(Default::default())
    );
    assert!(state.lock().unwrap().opens.is_empty());

    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(&installed, "ada"))],
    )
    .unwrap();
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(diagnostic.category(), ErrorCategory::UnsupportedCapability);
    assert_eq!(
        diagnostic.code().as_str(),
        "projected_batch_transport_unsupported"
    );
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.calls.is_empty());
}

#[tokio::test]
async fn empty_unkeyed_put_keeps_admission_without_provider_or_transaction_work() {
    let schema = SCHEMA.replace("identifier: { key: true }", "identifier: { card: 1 }");
    let installed = installed_with_schema(&schema, ProjectionHandler::python_v1());
    let empty = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Put,
        vec![],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 14, 0),
        true,
        CommitBehavior::Success,
    );
    let result = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &empty, control())
        .await
        .unwrap();
    assert_eq!(result, ProjectedBatchResult::Things(Default::default()));
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.calls.is_empty());
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn keyless_put_plans_over_the_statement_limit_refuse_before_provider_work() {
    let schema = SCHEMA.replace("identifier: { key: true }", "identifier: { card: 1 }");
    let installed = installed_with_schema(&schema, ProjectionHandler::python_v1());
    // Each equal row must see the previous insert: three plans.
    let row = ProjectedBatchRow::Create(person_create(&installed, "same"));
    let batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Put,
        vec![row.clone(), row.clone(), row],
    )
    .unwrap();
    assert_eq!(batch.resource_measure().statements(), 1);
    let (database, state) = fixture(
        vec![],
        Version::new(3, 14, 0),
        true,
        CommitBehavior::Success,
    );
    let limits = QueryExecutionResourceLimits {
        statements: Some(2),
        ..Default::default()
    };
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(
            &database,
            &batch,
            ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default()),
        )
        .await
        .unwrap_err();
    assert_eq!(
        diagnostic.code().as_str(),
        type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str()
    );
    let state = state.lock().unwrap();
    assert!(state.calls.is_empty());
    assert_eq!(state.commits, 0);
}

#[tokio::test]
async fn empty_mapped_execution_is_infallible_and_never_invokes_the_mapper() {
    let installed = installed();
    let empty = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Insert,
        vec![],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 11, 5),
        false,
        CommitBehavior::Success,
    );

    let result = ProjectedBatchExecutor::new(&installed)
        .execute_mapped(&database, &empty, control(), Vec::<String>::new(), |_| {
            panic!("an empty batch must not invoke its mapper")
        })
        .await
        .unwrap();

    assert!(result.is_empty());
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.calls.is_empty());
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn mapped_execution_preserves_input_order_before_owned_commit() {
    let installed = installed();
    let batch = three_row_batch(&installed, BatchKind::Entity);
    let (database, state) = fixture(
        vec![Response::Documents(vec![
            person_document(1, "0x21", "person-1"),
            person_document(2, "0x22", "person-2"),
            person_document(0, "0x20", "person-0"),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let mapper_state = Arc::clone(&state);

    let mapped = ProjectedBatchExecutor::new(&installed)
        .execute_mapped(
            &database,
            &batch,
            control(),
            Vec::<String>::new(),
            |result| {
                let state = mapper_state.lock().unwrap();
                assert_eq!(state.commits, 0, "mapper must run before commit");
                assert_eq!(state.rollbacks, 0, "mapper must run before rollback");
                drop(state);
                let ProjectedBatchResult::Things(things) = result else {
                    panic!("insert returned a delete result")
                };
                Ok(things
                    .into_items()
                    .into_iter()
                    .map(|thing| thing.iid().to_owned())
                    .collect())
            },
        )
        .await
        .unwrap();

    assert_eq!(mapped, ["0x20", "0x21", "0x22"]);
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn first_middle_and_last_mapper_failures_roll_back_owned_execution_once() {
    for failing_ordinal in 0..3 {
        let installed = installed();
        let batch = three_row_batch(&installed, BatchKind::Entity);
        let (database, state) = fixture(
            successful_responses(BatchKind::Entity),
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );

        let diagnostic = ProjectedBatchExecutor::new(&installed)
            .execute_mapped(
                &database,
                &batch,
                control(),
                Vec::<String>::new(),
                |result| {
                    let ProjectedBatchResult::Things(things) = result else {
                        panic!("insert returned a delete result")
                    };
                    let mut mapped = Vec::with_capacity(things.count());
                    let (items, indexes) = things.into_parts();
                    for (thing, ordinal) in items.into_iter().zip(indexes) {
                        if ordinal == failing_ordinal {
                            return Err(ProjectedBatchExecutor::binding_materialization_failure(
                                u64::try_from(ordinal).expect("three-row batch ordinal fits u64"),
                            ));
                        }
                        mapped.push(thing.iid().to_owned());
                    }
                    Ok(mapped)
                },
            )
            .await
            .unwrap_err();

        assert_eq!(
            diagnostic.code().as_str(),
            "generated_model_materialization_failed"
        );
        assert_eq!(diagnostic.category(), ErrorCategory::Integrity);
        assert!(matches!(
            diagnostic.path(),
            [SdkDiagnosticPathSegment::Argument(argument), SdkDiagnosticPathSegment::Index(index)]
                if argument.as_str() == "rows" && *index == failing_ordinal as u64
        ));
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 1);
        assert_eq!(state.commits, 0);
        assert_eq!(state.rollbacks, 1);
        assert!(state.responses.is_empty());
    }
}

#[tokio::test]
async fn owned_mapper_panic_rolls_back_once_before_resuming_the_original_panic() {
    const PANIC_MESSAGE: &str = "owned mapper panic sentinel";

    let installed = installed();
    let batch = three_row_batch(&installed, BatchKind::Entity);
    let (database, state) = fixture(
        successful_responses(BatchKind::Entity),
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );

    let task = tokio::spawn(async move {
        ProjectedBatchExecutor::new(&installed)
            .execute_mapped(
                &database,
                &batch,
                control(),
                (),
                |_| -> std::result::Result<(), SdkExecutionDiagnostic> {
                    std::panic::panic_any(PANIC_MESSAGE)
                },
            )
            .await
    });
    let panic = task
        .await
        .expect_err("the original mapper panic must resume after cleanup")
        .into_panic();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&PANIC_MESSAGE));

    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 1);
    assert!(state.responses.is_empty());
}

#[tokio::test]
async fn borrowed_mapper_failure_latches_the_exact_cause_and_rejects_commit() {
    let installed = installed();
    let batch = three_row_batch(&installed, BatchKind::Entity);
    let (database, state) = fixture(
        successful_responses(BatchKind::Entity),
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();

    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction_mapped(
            &transaction,
            &batch,
            control(),
            Vec::<String>::new(),
            |result| {
                let ProjectedBatchResult::Things(things) = result else {
                    panic!("insert returned a delete result")
                };
                let mut mapped = Vec::with_capacity(things.count());
                let (items, indexes) = things.into_parts();
                for (thing, ordinal) in items.into_iter().zip(indexes) {
                    if ordinal == 1 {
                        return Err(ProjectedBatchExecutor::binding_materialization_failure(
                            u64::try_from(ordinal).expect("three-row batch ordinal fits u64"),
                        ));
                    }
                    mapped.push(thing.iid().to_owned());
                }
                Ok(mapped)
            },
        )
        .await
        .unwrap_err();

    assert_eq!(
        diagnostic.code().as_str(),
        "generated_model_materialization_failed"
    );
    assert_eq!(diagnostic.category(), ErrorCategory::Integrity);
    assert!(matches!(
        diagnostic.path(),
        [SdkDiagnosticPathSegment::Argument(argument), SdkDiagnosticPathSegment::Index(1)]
            if argument.as_str() == "rows"
    ));
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    assert_eq!(
        transaction.rollback_only_cause().await.as_ref(),
        Some(&diagnostic)
    );
    let commit = transaction.commit_sdk().await.unwrap_err();
    assert_eq!(commit.code().as_str(), "transaction_rollback_only");
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn borrowed_mapper_panic_poisons_before_resuming_the_original_panic() {
    const PANIC_MESSAGE: &str = "borrowed mapper panic sentinel";

    let installed = installed();
    let batch = three_row_batch(&installed, BatchKind::Entity);
    let (database, state) = fixture(
        successful_responses(BatchKind::Entity),
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let inspected_transaction = transaction.clone();

    let task = tokio::spawn(async move {
        ProjectedBatchExecutor::new(&installed)
            .execute_in_transaction_mapped(
                &transaction,
                &batch,
                control(),
                (),
                |_| -> std::result::Result<(), SdkExecutionDiagnostic> {
                    std::panic::panic_any(PANIC_MESSAGE)
                },
            )
            .await
    });
    let panic = task
        .await
        .expect_err("the original mapper panic must resume after poisoning")
        .into_panic();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&PANIC_MESSAGE));

    assert_eq!(
        inspected_transaction.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    let cause = inspected_transaction
        .rollback_only_cause()
        .await
        .expect("mapper panic must record a redacted rollback-only cause");
    assert_eq!(cause.category(), ErrorCategory::Integrity);
    assert_eq!(
        cause.code().as_str(),
        "generated_model_materialization_failed"
    );
    assert_eq!(
        cause.message().as_str(),
        "The generated model could not materialize validated projected evidence"
    );
    assert!(cause.details().is_empty());
    assert!(matches!(
        cause.path(),
        [SdkDiagnosticPathSegment::Argument(argument)] if argument.as_str() == "rows"
    ));
    assert_eq!(
        inspected_transaction
            .commit_sdk()
            .await
            .unwrap_err()
            .code()
            .as_str(),
        "transaction_rollback_only"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn cancellation_triggered_by_the_mapper_poisons_borrowed_execution() {
    let installed = installed();
    let batch = three_row_batch(&installed, BatchKind::Entity);
    let (database, state) = fixture(
        successful_responses(BatchKind::Entity),
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let cancellation = AnswerCancellation::default();
    let mapper_cancellation = cancellation.clone();

    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction_mapped(
            &transaction,
            &batch,
            ProjectedBatchInvocationControl::capture(
                QueryExecutionResourceLimits::default(),
                cancellation,
            ),
            Vec::<String>::new(),
            move |result| {
                mapper_cancellation.cancel();
                let ProjectedBatchResult::Things(things) = result else {
                    panic!("insert returned a delete result")
                };
                Ok(things
                    .into_items()
                    .into_iter()
                    .map(|thing| thing.iid().to_owned())
                    .collect())
            },
        )
        .await
        .unwrap_err();

    assert_eq!(diagnostic.code().as_str(), "provider_cancelled");
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    assert_eq!(
        transaction.rollback_only_cause().await.as_ref(),
        Some(&diagnostic)
    );
    assert_eq!(
        transaction.commit_sdk().await.unwrap_err().code().as_str(),
        "transaction_rollback_only"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn deadline_crossed_by_the_mapper_poisons_borrowed_execution() {
    let installed = installed();
    let batch = three_row_batch(&installed, BatchKind::Entity);
    let (database, state) = fixture(
        successful_responses(BatchKind::Entity),
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let limits = QueryExecutionResourceLimits {
        timeout_milliseconds: type_bridge_orm::QueryTimeout::from_milliseconds(2_000),
        ..QueryExecutionResourceLimits::default()
    };
    let mapper_ran = Arc::new(AtomicBool::new(false));
    let mapper_probe = Arc::clone(&mapper_ran);
    let control = ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default());
    let deadline = control.deadline().instant();

    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction_mapped(
            &transaction,
            &batch,
            control,
            Vec::<String>::new(),
            move |result| {
                mapper_probe.store(true, Ordering::SeqCst);
                // This synchronous checkpoint uses the real clock, beyond Tokio virtual time.
                std::thread::sleep(
                    deadline
                        .expect("test has a finite deadline")
                        .saturating_duration_since(std::time::Instant::now())
                        + Duration::from_millis(1),
                );
                let ProjectedBatchResult::Things(things) = result else {
                    panic!("insert returned a delete result")
                };
                Ok(things
                    .into_items()
                    .into_iter()
                    .map(|thing| thing.iid().to_owned())
                    .collect())
            },
        )
        .await
        .unwrap_err();

    assert_eq!(diagnostic.code().as_str(), "transaction_deadline_exceeded");
    assert!(
        mapper_ran.load(Ordering::SeqCst),
        "deadline mapper must run"
    );
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    assert_eq!(
        transaction.rollback_only_cause().await.as_ref(),
        Some(&diagnostic)
    );
    assert_eq!(
        transaction.commit_sdk().await.unwrap_err().code().as_str(),
        "transaction_rollback_only"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn entity_insert_is_one_call_and_correlates_shuffled_documents_by_ordinal() {
    let ordered_schema = SCHEMA.replace(
        "tag: { card: { min: 0 } }",
        "tag: { card: { min: 0 }, ordered: true }",
    );
    for (installed, ordered) in [
        (installed(), false),
        (
            installed_with_schema(&ordered_schema, ProjectionHandler::python_v2()),
            true,
        ),
    ] {
        let person = type_id(TypeKind::Entity, "person");
        let batch = ProjectedBatch::try_new(
            &installed,
            person,
            ProjectedBatchOperation::Insert,
            vec![
                ProjectedBatchRow::Create(person_create(&installed, "ada")),
                ProjectedBatchRow::Create(person_create(&installed, "bob")),
            ],
        )
        .unwrap();
        let (database, state) = fixture(
            vec![Response::Documents(vec![
                person_document(1, "0x11", "bob"),
                person_document(0, "0x10", "ada"),
            ])],
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );

        let ProjectedBatchResult::Things(things) = ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await
            .unwrap()
        else {
            panic!("insert returned delete result")
        };
        assert_eq!(
            things
                .items()
                .iter()
                .map(|thing| thing.iid())
                .collect::<Vec<_>>(),
            ["0x10", "0x11"]
        );
        let state = state.lock().unwrap();
        assert_native_fixture(
            &state.calls[0].0,
            "fixtures/native_batch/entity_insert_is_one_call_and_correlates_shuffled_documents_by_ordinal.tql",
        );
        assert_eq!(state.calls.len(), 1);
        assert_eq!(state.calls[0].1.rows.len(), 2);
        assert!(state.calls[0].0.contains("insert $root0 isa person;"));
        assert!(state.calls[0].0.contains("fetch"));
        assert_eq!(state.commits, 1);
        assert_eq!(state.rollbacks, 0);
        if ordered {
            assert!(
                state
                    .calls
                    .iter()
                    .all(|(source, _)| !source.contains("has tag"))
            );
        }
    }
}

#[tokio::test]
async fn put_uses_one_multirow_key_pattern_and_preserves_hit_identity() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Put,
        vec![
            ProjectedBatchRow::Create(person_create(&installed, "hit")),
            ProjectedBatchRow::Create(person_create(&installed, "miss")),
        ],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Documents(vec![
            person_document(0, "0x10", "hit"),
            person_document(1, "0x11", "miss"),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );

    let ProjectedBatchResult::Things(things) = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap()
    else {
        panic!("put returned delete result")
    };
    assert_eq!(
        things
            .items()
            .iter()
            .map(|thing| thing.iid())
            .collect::<Vec<_>>(),
        ["0x10", "0x11"]
    );
    let state = state.lock().unwrap();
    assert_native_fixture(
        &state.calls[0].0,
        "fixtures/native_batch/put_uses_one_multirow_key_pattern_and_preserves_hit_identity.tql",
    );
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.calls[0].1.rows.len(), 2);
    assert_eq!(
        state.calls[0].0.matches("put $root0 isa! person").count(),
        1
    );
    assert!(state.calls[0].0.contains("has identifier == $field_0_0"));
}

#[tokio::test]
async fn empty_ordered_only_model_batches_insert_and_update_without_empty_write_stages() {
    let installed = installed_with_schema(
        "format: typebridge.schema/v2\nattributes:\n  tag: { value: string }\nentities:\n  memo:\n    owns:\n      tag: { card: { min: 0, max: 3 }, ordered: true }\n",
        ProjectionHandler::python_v2(),
    );
    let memo = type_id(TypeKind::Entity, "memo");
    for operation in [
        ProjectedBatchOperation::Insert,
        ProjectedBatchOperation::Update,
    ] {
        let create = ProjectedCreate::try_new(&installed, memo.clone(), vec![], vec![]).unwrap();
        let row = match operation {
            ProjectedBatchOperation::Insert => ProjectedBatchRow::Create(create),
            ProjectedBatchOperation::Update => ProjectedBatchRow::Update {
                iid: "0x10".into(),
                replacement: create,
            },
            _ => unreachable!(),
        };
        let batch =
            ProjectedBatch::try_new(&installed, memo.clone(), operation, vec![row]).unwrap();
        let (database, state) = fixture(
            vec![Response::Documents(vec![
                json!({"ordinal": 0, "_iid": "0x10", "_type": "memo", "attributes": {}}),
            ])],
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );
        let ProjectedBatchResult::Things(things) = ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await
            .unwrap()
        else {
            panic!("memo model result")
        };
        assert_eq!(things.count(), 1);
        assert_eq!(things.items()[0].iid(), "0x10");
        assert!(things.items()[0].fields()[&field(&memo, "tag")].is_empty());
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 1);
        assert!(
            state
                .calls
                .iter()
                .all(|(source, _)| !source.contains("has tag"))
        );
        assert_eq!((state.commits, state.rollbacks), (1, 0));
    }

    let create = ProjectedCreate::try_new(&installed, memo.clone(), vec![], vec![]).unwrap();
    let batch = ProjectedBatch::try_new(
        &installed,
        memo,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(create)],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![
            Response::Documents(vec![json!({"ordinal": 0, "iid": "0x10"})]),
            Response::Error("readback failed"),
        ],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction(&transaction, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    assert_eq!(
        transaction.rollback_only_cause().await.unwrap().code(),
        diagnostic.code()
    );
    assert_eq!(
        transaction.commit_sdk().await.unwrap_err().code().as_str(),
        "transaction_rollback_only"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!((state.commits, state.rollbacks), (0, 0));
}

#[tokio::test]
async fn relation_insert_resolves_players_and_creates_exact_type_before_links() {
    for (variant, installed) in [installed(), installed_with_ordered_role()]
        .into_iter()
        .enumerate()
    {
        let membership = type_id(TypeKind::Relation, "membership");
        let batch = ProjectedBatch::try_new(
            &installed,
            membership,
            ProjectedBatchOperation::Insert,
            vec![ProjectedBatchRow::Create(membership_create(
                &installed, "m-1", "0xAb",
            ))],
        )
        .unwrap();
        let (database, state) = fixture(
            vec![Response::Documents(vec![{
                let mut document = membership_document(0, "0x20", "m-1", "0xab");
                document["role_players"][0]["role"] = json!("membership:member");
                document
            }])],
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );

        ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await
            .unwrap();
        let state = state.lock().unwrap();
        assert_native_fixture(
            &state.calls[0].0,
            [
                "fixtures/native_batch/relation_insert_resolves_players_and_creates_exact_type_before_links.tql",
                "fixtures/native_batch/relation_insert_resolves_players_and_creates_exact_type_before_links_ordered_role.tql",
            ][variant],
        );
        assert_eq!(state.calls.len(), 1);
        let (source, rows) = &state.calls[0];
        assert!(rows.rows.iter().flatten().any(|value| matches!(value, type_bridge_orm::session::backend::GivenValue::String(iid) if iid == "0xab")));
        assert!(source.contains("isa! person;") && source.contains("iid 0xab"));
        assert!(
            source.find("insert $root0 isa membership;").unwrap()
                < source.find("$root0 links (member:").unwrap()
        );
        assert!(source.contains("select $root0, $ordinal1; distinct;"));
        assert!(source.contains("\"_role_0_players\""));
    }
}

#[tokio::test]
async fn key_reference_uses_its_selected_key_and_scoped_roles_are_validated() {
    let installed = installed();
    let membership = type_id(TypeKind::Relation, "membership");
    let batch = ProjectedBatch::try_new(
        &installed,
        membership,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(membership_create_by_key(
            &installed,
            "m-key",
            "player-key",
        ))],
    )
    .unwrap();
    let scoped_document = || {
        let mut document = membership_document(0, "0x20", "m-key", "0x10");
        document["role_players"][0]["role"] = json!("membership:member");
        document
    };
    let (database, state) = fixture(
        vec![Response::Documents(vec![scoped_document()])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap();
    {
        let state = state.lock().unwrap();
        assert_native_fixture(
            &state.calls[0].0,
            "fixtures/native_batch/key_reference_uses_its_selected_key_and_scoped_roles_are_validated.tql",
        );
        let key_column = state.calls[0]
            .1
            .variables
            .iter()
            .position(|variable| variable == "player_0_0")
            .unwrap();
        assert!(matches!(
            &state.calls[0].1.rows[0][key_column],
            type_bridge_orm::session::backend::GivenValue::String(value) if value == "player-key"
        ));
        assert!(state.calls[0].0.contains("== $player_0_0;"));
    }

    let (database, state) = fixture(
        vec![Response::Documents(vec![{
            let mut document = scoped_document();
            document["role_players"][0]["role"] = json!("other:member");
            document
        }])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(diagnostic.code().as_str(), "query_remote_document_key");
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.rollbacks, 1);
    assert_eq!(state.commits, 0);
}

#[tokio::test]
async fn mixed_iid_and_key_reference_arms_bind_shared_iid_evidence() {
    let installed = installed();
    let membership = type_id(TypeKind::Relation, "membership");
    let batch = ProjectedBatch::try_new(
        &installed,
        membership,
        ProjectedBatchOperation::Insert,
        vec![
            ProjectedBatchRow::Create(membership_create(&installed, "m-iid", "0x10")),
            ProjectedBatchRow::Create(membership_create_by_key(&installed, "m-key", "player-key")),
        ],
    )
    .unwrap();
    let scoped_document = |ordinal, iid: &str, key: &str, player: &str| {
        let mut document = membership_document(ordinal, iid, key, player);
        document["role_players"][0]["role"] = json!("membership:member");
        document
    };
    let (database, state) = fixture(
        vec![Response::Documents(vec![
            scoped_document(1, "0x21", "m-key", "0x11"),
            scoped_document(0, "0x20", "m-iid", "0x10"),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );

    ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap();

    let state = state.lock().unwrap();
    assert_native_fixture(
        &state.calls[0].0,
        "fixtures/native_batch/mixed_iid_and_key_reference_arms_bind_shared_iid_evidence.tql",
    );
    assert_eq!(state.calls.len(), 1);
    let source = &state.calls[0].0;
    assert!(source.contains("iid(") && source.contains("has identifier"));
    assert!(source.contains("try {") && source.contains(" or "));
    assert!(source.contains("\"_role_0_players\""));
}

#[tokio::test]
async fn mixed_relation_put_is_one_call_and_keeps_key_hit_identity() {
    let installed = installed();
    let membership = type_id(TypeKind::Relation, "membership");
    let batch = ProjectedBatch::try_new(
        &installed,
        membership,
        ProjectedBatchOperation::Put,
        vec![
            ProjectedBatchRow::Create(membership_create(&installed, "hit", "0x10")),
            ProjectedBatchRow::Create(membership_create(&installed, "miss", "0x11")),
        ],
    )
    .unwrap();
    let scoped_document = |ordinal, iid: &str, key: &str, player: &str| {
        let mut document = membership_document(ordinal, iid, key, player);
        document["role_players"][0]["role"] = json!("membership:member");
        document
    };
    let (database, state) = fixture(
        vec![Response::Documents(vec![
            scoped_document(1, "0x31", "miss", "0x11"),
            scoped_document(0, "0x30", "hit", "0x10"),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let ProjectedBatchResult::Things(things) = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap()
    else {
        panic!("relation put returned delete result")
    };
    assert_eq!(
        things
            .items()
            .iter()
            .map(|thing| thing.iid())
            .collect::<Vec<_>>(),
        ["0x30", "0x31"]
    );
    let state = state.lock().unwrap();
    assert_native_fixture(
        &state.calls[0].0,
        "fixtures/native_batch/mixed_relation_put_is_one_call_and_keeps_key_hit_identity.tql",
    );
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.calls[0].1.rows.len(), 2);
    let source = &state.calls[0].0;
    assert!(source.contains("put $root0 isa! membership"));
    assert!(source.contains("delete try { links (member:"));
    assert!(source.contains("of $root0;"));
    assert!(source.contains("$root0 links (member:"));
    assert!(source.contains("\"_role_0_players\""));
    assert!(state.responses.is_empty());
}

#[tokio::test]
async fn relation_update_is_one_call_preserves_keys_and_replaces_roles() {
    let installed = installed();
    let membership = type_id(TypeKind::Relation, "membership");
    let batch = ProjectedBatch::try_new(
        &installed,
        membership,
        ProjectedBatchOperation::Update,
        vec![ProjectedBatchRow::Update {
            iid: "0x30".to_owned(),
            replacement: membership_create(&installed, "updated", "0x11"),
        }],
    )
    .unwrap();
    let mut hydrated = membership_document(0, "0x30", "updated", "0x11");
    hydrated["role_players"][0]["role"] = json!("membership:member");
    let (database, state) = fixture(
        vec![Response::Documents(vec![hydrated])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap();
    let state = state.lock().unwrap();
    assert_native_fixture(
        &state.calls[0].0,
        "fixtures/native_batch/relation_update_is_one_call_preserves_keys_and_replaces_roles.tql",
    );
    assert_eq!(state.calls.len(), 1);
    let source = &state.calls[0].0;
    assert!(!source.contains("has $PlanHas"));
    assert!(source.contains("key_guard"));
    assert_eq!(source.matches("links (member: $PlanPlayers").count(), 2);
    assert!(source.contains("$root0 links (member:"));
    assert!(state.responses.is_empty());
}

#[tokio::test]
async fn relation_delete_is_one_exact_idempotent_call() {
    let installed = installed();
    let batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Relation, "membership"),
        ProjectedBatchOperation::Delete,
        vec![
            ProjectedBatchRow::Delete {
                iid: "0x30".to_owned(),
            },
            ProjectedBatchRow::Delete {
                iid: "0x31".to_owned(),
            },
        ],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Documents(vec![
            json!({"ordinal": 1}),
            json!({"ordinal": 0, "iid": "0x30"}),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    assert_eq!(
        ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await
            .unwrap(),
        ProjectedBatchResult::Deleted
    );
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert!(state.calls[0].0.contains("$thing1 isa! membership;"));
    assert!(state.calls[0].0.contains("delete $thing1;"));
    assert!(!state.calls[0].0.contains(" links "));
    assert!(state.responses.is_empty());
}

#[tokio::test]
async fn delete_is_one_idempotent_call_and_accepts_absent_targets() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Delete,
        vec![
            ProjectedBatchRow::Delete { iid: "0x10".into() },
            ProjectedBatchRow::Delete { iid: "0x11".into() },
        ],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Documents(vec![
            json!({"ordinal": 1}),
            json!({"ordinal": 0}),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    assert_eq!(
        ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await
            .unwrap(),
        ProjectedBatchResult::Deleted
    );
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert!(state.calls[0].0.contains("delete $thing1;"));
    assert_eq!(state.commits, 1);
}

#[tokio::test]
async fn borrowed_postmutation_failure_is_atomic_and_latches_exact_first_cause() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(&installed, "ada"))],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![
            Response::Documents(vec![json!({"ordinal": 0, "iid": "0x10"})]),
            Response::Error("hydrate failed"),
        ],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction(&transaction, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    assert_eq!(
        transaction.rollback_only_cause().await.unwrap().code(),
        diagnostic.code()
    );
    let commit = transaction.commit_sdk().await.unwrap_err();
    assert_eq!(commit.code().as_str(), "transaction_rollback_only");
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.commits, 0);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn deterministic_item_limit_failure_precedes_first_mutation_dispatch() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Insert,
        vec![
            ProjectedBatchRow::Create(person_create(&installed, "ada")),
            ProjectedBatchRow::Create(person_create(&installed, "bob")),
        ],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let limits = QueryExecutionResourceLimits {
        items: 1,
        ..QueryExecutionResourceLimits::default()
    };
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(
            &database,
            &batch,
            ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default()),
        )
        .await
        .unwrap_err();
    assert_eq!(diagnostic.category(), ErrorCategory::ResourceLimit);
    assert_eq!(diagnostic.code().as_str(), "batch_item_limit");
    let state = state.lock().unwrap();
    assert!(state.calls.is_empty());
    assert_eq!(state.rollbacks, 0);
    assert_eq!(state.commits, 0);
}

#[tokio::test]
async fn owned_commit_failure_is_not_followed_by_rollback() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Delete,
        vec![ProjectedBatchRow::Delete { iid: "0x10".into() }],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Documents(vec![json!({"ordinal": 0})])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Failure,
    );
    ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap_err();
    let state = state.lock().unwrap();
    assert_eq!(state.commits, 1);
    assert_eq!(state.rollbacks, 0);
}

#[tokio::test]
async fn update_is_one_call_preserves_keys_and_rejects_a_changed_target_iid() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person.clone(),
        ProjectedBatchOperation::Update,
        vec![ProjectedBatchRow::Update {
            iid: "0xAb".into(),
            replacement: person_create(&installed, "new-key"),
        }],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Documents(vec![person_document(
            0, "0xab", "new-key",
        )])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap();
    {
        let state = state.lock().unwrap();
        assert_native_fixture(
            &state.calls[0].0,
            "fixtures/native_batch/update_is_one_call_preserves_keys_and_rejects_a_changed_target_iid.tql",
        );
        assert_eq!(state.calls.len(), 1);
        assert!(matches!(
            &state.calls[0].1.rows[0][1],
            type_bridge_orm::session::backend::GivenValue::String(iid) if iid == "0xab"
        ));
        assert!(state.calls[0].0.contains("$root0 isa! person;"));
        assert!(state.calls[0].0.contains("of $root0"));
    }

    let (database, state) = fixture(
        vec![Response::Documents(vec![person_document(
            0, "0x11", "new-key",
        )])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(
        diagnostic.code().as_str(),
        "projected_batch_update_identity_changed"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 1);
    assert_eq!(state.rollbacks, 1);
    assert_eq!(state.commits, 0);
}

#[tokio::test]
async fn borrowed_success_stays_active_and_transport_refusal_does_not_poison() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(&installed, "ada"))],
    )
    .unwrap();
    let (database, _) = fixture(
        vec![Response::Documents(vec![person_document(0, "0x10", "ada")])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction(&transaction, &batch, control())
        .await
        .unwrap();
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::Active
    );

    let (database, state) = fixture(
        vec![],
        Version::new(3, 11, 5),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction(&transaction, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(
        diagnostic.code().as_str(),
        "projected_batch_transport_unsupported"
    );
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::Active
    );
    assert!(state.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn first_malformed_mutation_item_wins_over_a_later_answer_limit() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(&installed, "ada"))],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Documents(vec![
            json!({"ordinal": 0}),
            json!({"ordinal": 0, "iid": "0x10"}),
            json!({"ordinal": 0, "iid": "0x11"}),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction(&transaction, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(diagnostic.code().as_str(), "query_remote_document_value");
    assert_eq!(
        transaction.rollback_only_cause().await.unwrap().code(),
        diagnostic.code()
    );
    assert_eq!(state.lock().unwrap().calls.len(), 1);
}

#[tokio::test]
async fn inline_write_answer_rejects_a_different_requested_player_identity() {
    let installed = installed();
    let membership = type_id(TypeKind::Relation, "membership");
    let batch = ProjectedBatch::try_new(
        &installed,
        membership,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(membership_create(
            &installed, "m-1", "0x10",
        ))],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Documents(vec![membership_document(
            0, "0x20", "m-1", "0x11",
        )])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Write).await.unwrap();
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute_in_transaction(&transaction, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(diagnostic.code().as_str(), "provider_identity_mismatch");
    assert_eq!(
        transaction.lifecycle_state().await,
        TransactionContextState::RollbackOnly
    );
    assert_eq!(state.lock().unwrap().calls.len(), 1);
}

#[tokio::test]
async fn provider_temporal_preflight_keeps_the_exact_batch_field_path() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let lag = field(&person, "lag");
    let create = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![
            (
                field(&person, "identifier"),
                vec![string_value(&installed, "identifier", "ada")],
            ),
            (
                lag.clone(),
                vec![
                    ProjectedAttributeValue::try_new(
                        &installed,
                        type_id(TypeKind::Attribute, "lag"),
                        CanonicalValue::Duration(CanonicalDuration::new(true, 0, 1, 0, 0).unwrap()),
                    )
                    .unwrap(),
                ],
            ),
        ],
        vec![],
    )
    .unwrap();
    let batch = ProjectedBatch::try_new(
        &installed,
        person,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(create)],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(diagnostic.category(), ErrorCategory::InvalidInput);
    assert_eq!(diagnostic.code().as_str(), "provider_duration_out_of_range");
    assert_eq!(
        diagnostic.path(),
        [
            SdkDiagnosticPathSegment::Argument(
                type_bridge_contract::sdk_diagnostic::SdkDiagnosticName::new("rows").unwrap(),
            ),
            SdkDiagnosticPathSegment::Index(0),
            SdkDiagnosticPathSegment::Field(lag),
        ]
    );
    assert!(state.lock().unwrap().opens.is_empty());
}

#[test]
fn first_middle_last_validation_rejects_entity_and_relation_rows_without_io() {
    let installed = installed();
    for failure_ordinal in 0..3 {
        let person = type_id(TypeKind::Entity, "person");
        let entity_rows = (0..3)
            .map(|ordinal| ProjectedBatchRow::Update {
                iid: if ordinal == failure_ordinal {
                    "not-an-iid".to_owned()
                } else {
                    format!("0x4{ordinal}")
                },
                replacement: person_create(&installed, &format!("entity-{ordinal}")),
            })
            .collect();
        let diagnostic = ProjectedBatch::try_new(
            &installed,
            person,
            ProjectedBatchOperation::Update,
            entity_rows,
        )
        .unwrap_err();
        assert_eq!(diagnostic.category(), ErrorCategory::InvalidInput);
        assert!(
            diagnostic
                .path()
                .contains(&SdkDiagnosticPathSegment::Index(failure_ordinal))
        );

        let membership = type_id(TypeKind::Relation, "membership");
        let relation_rows = (0..3)
            .map(|ordinal| {
                ProjectedBatchRow::Create(if ordinal == failure_ordinal {
                    person_create(&installed, &format!("invalid-{ordinal}"))
                } else {
                    membership_create(
                        &installed,
                        &format!("relation-{ordinal}"),
                        &format!("0x5{ordinal}"),
                    )
                })
            })
            .collect();
        let diagnostic = ProjectedBatch::try_new(
            &installed,
            membership,
            ProjectedBatchOperation::Insert,
            relation_rows,
        )
        .unwrap_err();
        assert_eq!(diagnostic.code().as_str(), "batch_row_model_mismatch");
        assert!(
            diagnostic
                .path()
                .contains(&SdkDiagnosticPathSegment::Index(failure_ordinal))
        );
    }

    let (_database, state) = fixture(
        vec![],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.calls.is_empty());
}

#[tokio::test]
async fn first_middle_last_provider_failures_roll_back_entity_and_relation_batches() {
    let installed = installed();
    for kind in [BatchKind::Entity, BatchKind::Relation] {
        for failure_position in 0..3 {
            let batch = three_row_batch(&installed, kind);
            let responses = vec![Response::ProviderAfter(
                hydration_documents(kind)[..failure_position].to_vec(),
            )];
            let (database, state) = fixture(
                responses,
                Version::new(3, 13, 6),
                true,
                CommitBehavior::Success,
            );
            let diagnostic = ProjectedBatchExecutor::new(&installed)
                .execute(&database, &batch, control())
                .await
                .unwrap_err();
            assert_eq!(diagnostic.category(), ErrorCategory::Provider);
            assert_owned_atomic_failure(&state, 1);
        }
    }
}

#[tokio::test]
async fn first_middle_last_hydration_failures_publish_nothing_and_roll_back() {
    let installed = installed();
    for kind in [BatchKind::Entity, BatchKind::Relation] {
        for failure_position in 0..3 {
            let batch = three_row_batch(&installed, kind);
            let mut responses = Vec::new();
            let mut documents = hydration_documents(kind);
            match kind {
                BatchKind::Entity => documents[failure_position]["_iid"] = json!("bad-iid"),
                BatchKind::Relation => {
                    documents[failure_position]["role_players"][0]["role"] = json!("other:member");
                }
            }
            responses.push(Response::Documents(documents));
            let (database, state) = fixture(
                responses,
                Version::new(3, 13, 6),
                true,
                CommitBehavior::Success,
            );
            let diagnostic = ProjectedBatchExecutor::new(&installed)
                .execute(&database, &batch, control())
                .await
                .unwrap_err();
            // A malformed iid is a document value; a foreign role fails
            // the typed result decoding.
            let expected = match kind {
                BatchKind::Entity => ErrorCategory::Integrity,
                BatchKind::Relation => ErrorCategory::ResultDecode,
            };
            assert_eq!(diagnostic.category(), expected);
            assert_owned_atomic_failure(&state, 1);
        }
    }
}

#[tokio::test]
async fn first_middle_last_inflight_cancellation_abandons_both_batch_kinds() {
    let installed = installed();
    for kind in [BatchKind::Entity, BatchKind::Relation] {
        for interruption_position in 0..3 {
            let batch = three_row_batch(&installed, kind);
            let cancellation = AnswerCancellation::default();
            let responses = vec![Response::CancelAfter(
                hydration_documents(kind)[..interruption_position].to_vec(),
                cancellation.clone(),
            )];
            let (database, state) = fixture(
                responses,
                Version::new(3, 13, 6),
                true,
                CommitBehavior::Success,
            );
            let diagnostic = ProjectedBatchExecutor::new(&installed)
                .execute(
                    &database,
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        QueryExecutionResourceLimits::default(),
                        cancellation,
                    ),
                )
                .await
                .unwrap_err();
            assert_eq!(diagnostic.code().as_str(), "provider_cancelled");
            assert_abandoned_atomic_failure(&state);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn first_middle_last_inflight_timeout_abandons_both_batch_kinds() {
    let installed = installed();
    for kind in [BatchKind::Entity, BatchKind::Relation] {
        for interruption_position in 0..3 {
            let batch = three_row_batch(&installed, kind);
            let responses = vec![Response::PendingAfter(
                hydration_documents(kind)[..interruption_position].to_vec(),
            )];
            let (database, state) = fixture(
                responses,
                Version::new(3, 13, 6),
                true,
                CommitBehavior::Success,
            );
            let limits = QueryExecutionResourceLimits {
                // Real preparation must reach the pending stream before virtual timeout.
                timeout_milliseconds: type_bridge_orm::QueryTimeout::from_milliseconds(10_000),
                ..QueryExecutionResourceLimits::default()
            };
            let diagnostic = ProjectedBatchExecutor::new(&installed)
                .execute(
                    &database,
                    &batch,
                    ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default()),
                )
                .await
                .unwrap_err();
            assert_eq!(diagnostic.code().as_str(), "transaction_deadline_exceeded");
            assert_abandoned_atomic_failure(&state);
        }
    }
}

#[tokio::test]
async fn allocation_preflight_rejects_both_batch_kinds_before_opening_transactions() {
    let installed = installed();
    for kind in [BatchKind::Entity, BatchKind::Relation] {
        let batch = three_row_batch(&installed, kind);
        let (database, state) = fixture(
            vec![],
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );
        let limits = QueryExecutionResourceLimits {
            bytes: batch.resource_measure().bytes(),
            ..QueryExecutionResourceLimits::default()
        };
        let diagnostic = ProjectedBatchExecutor::new(&installed)
            .execute(
                &database,
                &batch,
                ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default()),
            )
            .await
            .unwrap_err();
        assert_eq!(
            diagnostic.code().as_str(),
            "projected_batch_preparation_allocation_limit"
        );
        let state = state.lock().unwrap();
        assert!(state.opens.is_empty());
        assert!(state.calls.is_empty());
        assert_eq!(state.rollbacks, 0);
        assert_eq!(state.commits, 0);
    }
}

#[tokio::test]
async fn commit_failures_are_terminal_for_complete_entity_and_relation_batches() {
    let installed = installed();
    for kind in [BatchKind::Entity, BatchKind::Relation] {
        let batch = three_row_batch(&installed, kind);
        let (database, state) = fixture(
            successful_responses(kind),
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Failure,
        );
        ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await
            .unwrap_err();
        let state = state.lock().unwrap();
        assert!(state.responses.is_empty());
        assert_eq!(state.commits, 1);
        assert_eq!(state.rollbacks, 0);
    }
}

#[tokio::test]
async fn local_reply_accounting_defeats_underreported_provider_stats() {
    let installed = installed();
    let batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(&installed, "ada"))],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Underreported(vec![
            person_document(0, "0x10", "ada"),
            person_document(0, "0x10", "ada"),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let limits = QueryExecutionResourceLimits {
        items: 1,
        ..QueryExecutionResourceLimits::default()
    };
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(
            &database,
            &batch,
            ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default()),
        )
        .await
        .unwrap_err();
    assert_eq!(diagnostic.category(), ErrorCategory::ResourceLimit);
    assert_owned_atomic_failure(&state, 1);
}

#[tokio::test]
async fn reply_bytes_and_projected_structure_are_bounded_before_publication() {
    let installed = installed();
    let entity_batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(&installed, "ada"))],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::Underreported(vec![person_document(
            0,
            "0x10",
            &"x".repeat(131_072),
        )])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let limits = QueryExecutionResourceLimits {
        bytes: 64 * 1_024,
        ..QueryExecutionResourceLimits::default()
    };
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(
            &database,
            &entity_batch,
            ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default()),
        )
        .await
        .unwrap_err();
    assert_eq!(diagnostic.category(), ErrorCategory::ResourceLimit);
    assert_owned_atomic_failure(&state, 1);

    let relation_batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Relation, "membership"),
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(membership_create(
            &installed,
            "membership",
            "0x10",
        ))],
    )
    .unwrap();
    let mut output = membership_document(0, "0x30", "membership", "0x10");
    output["role_players"].as_array_mut().unwrap().push(json!({
        "role": "membership:member",
        "iid": "0x11",
        "type_name": "person",
        "attributes": {"identifier": [{"value": "second-player"}]}
    }));
    output["role_players"][0]["role"] = json!("membership:member");
    let (database, state) = fixture(
        vec![Response::Documents(vec![output])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let limits = QueryExecutionResourceLimits {
        role_players: 1,
        ..QueryExecutionResourceLimits::default()
    };
    let diagnostic = ProjectedBatchExecutor::new(&installed)
        .execute(
            &database,
            &relation_batch,
            ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default()),
        )
        .await
        .unwrap_err();
    assert_eq!(
        diagnostic.code().as_str(),
        "projected_batch_output_resource_limit"
    );
    assert_owned_atomic_failure(&state, 1);
}

#[tokio::test]
async fn native_batches_split_five_thousand_rows_atomically_for_every_write_form() {
    let installed = installed();
    for kind in [BatchKind::Entity, BatchKind::Relation] {
        for operation in [
            ProjectedBatchOperation::Insert,
            ProjectedBatchOperation::Put,
            ProjectedBatchOperation::Update,
            ProjectedBatchOperation::Delete,
        ] {
            for fail_last in [false, true] {
                let model = type_id(
                    match kind {
                        BatchKind::Entity => TypeKind::Entity,
                        BatchKind::Relation => TypeKind::Relation,
                    },
                    match kind {
                        BatchKind::Entity => "person",
                        BatchKind::Relation => "membership",
                    },
                );
                let batch = ProjectedBatch::try_new(
                    &installed,
                    model,
                    operation,
                    (0..5000)
                        .map(|ordinal| {
                            let iid = format!("0x{:04x}", ordinal + 1);
                            if operation == ProjectedBatchOperation::Delete {
                                return ProjectedBatchRow::Delete { iid };
                            }
                            let replacement = match kind {
                                BatchKind::Entity => {
                                    person_create(&installed, &format!("p-{ordinal}"))
                                }
                                BatchKind::Relation => {
                                    membership_create(&installed, &format!("p-{ordinal}"), "0xff")
                                }
                            };
                            if operation == ProjectedBatchOperation::Update {
                                ProjectedBatchRow::Update { iid, replacement }
                            } else {
                                ProjectedBatchRow::Create(replacement)
                            }
                        })
                        .collect(),
                )
                .unwrap();
                let width = if matches!(
                    operation,
                    ProjectedBatchOperation::Update | ProjectedBatchOperation::Delete
                ) {
                    64
                } else {
                    4096
                };
                let ranges = (0..5000)
                    .step_by(width)
                    .map(|start| start..(start + width).min(5000))
                    .collect::<Vec<_>>();
                let mut responses = Vec::new();
                for range in ranges.clone() {
                    let documents = range
                        .clone()
                        .map(|ordinal| {
                            let iid = format!("0x{:04x}", ordinal + 1);
                            if operation == ProjectedBatchOperation::Delete {
                                return json!({"ordinal":ordinal});
                            }
                            match kind {
                                BatchKind::Entity => {
                                    person_document(ordinal, &iid, &format!("p-{ordinal}"))
                                }
                                BatchKind::Relation => membership_document(
                                    ordinal,
                                    &iid,
                                    &format!("p-{ordinal}"),
                                    "0xff",
                                ),
                            }
                        })
                        .collect();
                    responses.push(if fail_last && range.end == 5000 {
                        Response::ProviderAfter(documents)
                    } else {
                        Response::Documents(documents)
                    });
                }
                let (database, state) = fixture(
                    responses,
                    Version::new(3, 13, 6),
                    true,
                    CommitBehavior::Success,
                );
                let result = ProjectedBatchExecutor::new(&installed)
                    .execute(&database, &batch, control())
                    .await;
                if fail_last {
                    assert_eq!(
                        result.unwrap_err().code().as_str(),
                        "provider_operation_failed",
                        "{kind:?} {operation:?}"
                    );
                } else if operation == ProjectedBatchOperation::Delete {
                    assert_eq!(result.unwrap(), ProjectedBatchResult::Deleted);
                } else {
                    let ProjectedBatchResult::Things(things) = result.unwrap() else {
                        panic!("write result");
                    };
                    assert_eq!(things.count(), 5000);
                    for (ordinal, thing) in things.items().iter().enumerate() {
                        assert_eq!(thing.iid(), format!("0x{:04x}", ordinal + 1));
                    }
                }
                let state = state.lock().unwrap();
                assert_eq!(state.opens, [TxType::Write]);
                assert_eq!(
                    state
                        .calls
                        .iter()
                        .map(|(_, rows)| rows.rows.len())
                        .collect::<Vec<_>>(),
                    ranges.iter().map(|range| range.len()).collect::<Vec<_>>()
                );
                assert_eq!(
                    (state.commits, state.rollbacks),
                    if fail_last { (0, 1) } else { (1, 0) }
                );
                assert!(state.responses.is_empty());
            }
        }
    }
}

#[tokio::test]
async fn wide_unordered_fields_use_only_forced_pieces_and_last_failure_rolls_back() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let tag = field(&person, "tag");
    for count in [253, 254, 300] {
        for operation in [
            ProjectedBatchOperation::Insert,
            ProjectedBatchOperation::Put,
            ProjectedBatchOperation::Update,
        ] {
            let boundary = if operation == ProjectedBatchOperation::Update {
                253
            } else {
                254
            };
            for fail_last in [false, true] {
                let values = (0..count)
                    .map(|index| string_value(&installed, "tag", &format!("v-{index:04}")))
                    .collect();
                let create = ProjectedCreate::try_new(
                    &installed,
                    person.clone(),
                    vec![
                        (
                            field(&person, "identifier"),
                            vec![string_value(&installed, "identifier", "wide")],
                        ),
                        (tag.clone(), values),
                    ],
                    vec![],
                )
                .unwrap();
                let row = if operation == ProjectedBatchOperation::Update {
                    ProjectedBatchRow::Update {
                        iid: "0x10".into(),
                        replacement: create,
                    }
                } else {
                    ProjectedBatchRow::Create(create)
                };
                let batch =
                    ProjectedBatch::try_new(&installed, person.clone(), operation, vec![row])
                        .unwrap();
                let mut document = person_document(0, "0x10", "wide");
                document["attributes"]["tag"] = (0..count)
                    .map(|index| json!({"value":format!("v-{index:04}")}))
                    .collect::<Vec<_>>()
                    .into();
                let mut responses = Vec::new();
                if count > boundary {
                    responses.push(Response::Documents(vec![
                        json!({"ordinal":0,"iid":"0x10","_type":"person"}),
                    ]));
                }
                responses.push(if fail_last {
                    Response::ProviderAfter(vec![document])
                } else {
                    Response::Documents(vec![document])
                });
                let (database, state) = fixture(
                    responses,
                    Version::new(3, 13, 6),
                    true,
                    CommitBehavior::Success,
                );
                let result = ProjectedBatchExecutor::new(&installed)
                    .execute(&database, &batch, control())
                    .await;
                if fail_last {
                    assert_eq!(
                        result.unwrap_err().code().as_str(),
                        "provider_operation_failed"
                    );
                } else {
                    let ProjectedBatchResult::Things(things) = result.unwrap_or_else(|error| {
                        panic!("count={count} operation={operation:?}: {error:?}")
                    }) else {
                        panic!("write result")
                    };
                    assert_eq!(things.items()[0].fields()[&tag].len(), count);
                    let actual = things.items()[0].fields()[&tag]
                        .iter()
                        .map(|value| value.value().clone())
                        .collect::<std::collections::BTreeSet<_>>();
                    let expected = (0..count)
                        .map(|index| {
                            CanonicalValue::String(
                                CanonicalString::new(format!("v-{index:04}")).unwrap(),
                            )
                        })
                        .collect();
                    assert_eq!(actual, expected);
                }
                let state = state.lock().unwrap();
                assert_eq!(state.opens, [TxType::Write]);
                assert_eq!(state.calls.len(), if count <= boundary { 1 } else { 2 });
                assert_eq!(
                    state
                        .calls
                        .iter()
                        .filter(|(query, _)| query.contains("fetch"))
                        .count(),
                    1
                );
                if count > boundary {
                    assert!(!state.calls[0].0.contains("fetch"));
                }
                assert_eq!(
                    (state.commits, state.rollbacks),
                    if fail_last { (0, 1) } else { (1, 0) }
                );
            }
        }
    }
}

#[tokio::test]
async fn wide_unordered_players_use_only_forced_pieces_and_last_failure_rolls_back() {
    let installed = installed_with_schema(
        &SCHEMA.replace(
            "member: { card: { min: 0, max: 4 } }",
            "member: { card: { min: 0 } }",
        ),
        ProjectionHandler::python_v1(),
    );
    let membership = type_id(TypeKind::Relation, "membership");
    let person = type_id(TypeKind::Entity, "person");
    let member = RoleId::new("membership", "member").unwrap();
    for count in [253_usize, 254, 300] {
        for operation in [
            ProjectedBatchOperation::Insert,
            ProjectedBatchOperation::Put,
            ProjectedBatchOperation::Update,
        ] {
            let boundary = if operation == ProjectedBatchOperation::Update {
                253
            } else {
                254
            };
            for fail_last in [false, true] {
                let players = (0..count)
                    .map(|index| {
                        ProjectedReference::try_new(
                            &installed,
                            person.clone(),
                            Some(format!("0x{:04x}", index + 1)),
                            vec![],
                        )
                        .unwrap()
                    })
                    .collect();
                let create = ProjectedCreate::try_new(
                    &installed,
                    membership.clone(),
                    vec![(
                        field(&membership, "identifier"),
                        vec![string_value(&installed, "identifier", "wide-role")],
                    )],
                    vec![(member.clone(), players)],
                )
                .unwrap();
                let row = if operation == ProjectedBatchOperation::Update {
                    ProjectedBatchRow::Update {
                        iid: "0x8000".into(),
                        replacement: create,
                    }
                } else {
                    ProjectedBatchRow::Create(create)
                };
                let batch =
                    ProjectedBatch::try_new(&installed, membership.clone(), operation, vec![row])
                        .unwrap();
                let mut document = membership_document(0, "0x8000", "wide-role", "0x01");
                document["role_players"] = (0..count).map(|index| json!({"role":"member", "iid":format!("0x{:04x}",index+1), "type_name":"person", "attributes":{"identifier":[{"value":format!("p-{index:04}")}]}})).collect::<Vec<_>>().into();
                let mut responses = Vec::new();
                let guard_count = if count <= boundary {
                    0
                } else if count == 300 {
                    5
                } else {
                    4
                };
                if guard_count > 0 {
                    responses.push(Response::ReferenceGuard((1..count).map(|index| json!({"ordinal":index,"iid":format!("0x{:04x}", index + 1),"_type":"person"})).collect()));
                }
                if count > boundary {
                    responses.push(Response::Documents(vec![
                        json!({"ordinal":0,"iid":"0x8000","_type":"membership"}),
                    ]));
                }
                if count > boundary {
                    for _ in 1..(count - 1).div_ceil(64) {
                        responses.push(Response::Documents(vec![]));
                    }
                }
                responses.push(if fail_last {
                    Response::ProviderAfter(vec![document])
                } else {
                    Response::Documents(vec![document])
                });
                let (database, state) = fixture(
                    responses,
                    Version::new(3, 13, 6),
                    true,
                    CommitBehavior::Success,
                );
                let result = ProjectedBatchExecutor::new(&installed)
                    .execute(&database, &batch, control())
                    .await;
                if fail_last {
                    assert_eq!(
                        result.unwrap_err().code().as_str(),
                        "provider_operation_failed"
                    );
                } else {
                    let ProjectedBatchResult::Things(things) = result.unwrap_or_else(|error| {
                        panic!("count={count} operation={operation:?}: {error:?}")
                    }) else {
                        panic!("write result")
                    };
                    assert_eq!(things.items()[0].roles()[&member].len(), count);
                    let actual = things.items()[0].roles()[&member]
                        .iter()
                        .map(|player| player.iid().to_owned())
                        .collect::<std::collections::BTreeSet<_>>();
                    let expected = (0..count)
                        .map(|index| format!("0x{:04x}", index + 1))
                        .collect();
                    assert_eq!(actual, expected);
                }
                let state = state.lock().unwrap();
                assert_eq!(state.opens, [TxType::Write]);
                assert_eq!(
                    state.calls.len(),
                    if count <= boundary {
                        1
                    } else {
                        1 + (count - 1).div_ceil(64) + guard_count
                    }
                );
                assert_eq!(
                    state
                        .calls
                        .iter()
                        .filter(|(query, _)| query.contains("fetch"))
                        .count(),
                    1
                );
                assert_eq!(
                    (state.commits, state.rollbacks),
                    if fail_last { (0, 1) } else { (1, 0) }
                );
            }
        }
    }
}

#[tokio::test]
async fn homogeneous_relation_put_hits_and_misses_keep_one_provider_call() {
    for hit in [false, true] {
        let installed = installed();
        let batch = ProjectedBatch::try_new(
            &installed,
            type_id(TypeKind::Relation, "membership"),
            ProjectedBatchOperation::Put,
            vec![ProjectedBatchRow::Create(membership_create(
                &installed, "m", "0x10",
            ))],
        )
        .unwrap();
        let iid = if hit { "0x30" } else { "0x31" };
        let (database, state) = fixture(
            vec![Response::Documents(vec![membership_document(
                0, iid, "m", "0x10",
            )])],
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );
        let ProjectedBatchResult::Things(things) = ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await
            .unwrap()
        else {
            panic!("put result");
        };
        assert_eq!(things.items()[0].iid(), iid);
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 1);
        assert!(state.calls[0].0.contains("put $root0 isa! membership"));
        assert!(state.calls[0].0.contains("$root0 links (member:"));
        assert_eq!((state.commits, state.rollbacks), (1, 0));
    }
}

#[tokio::test]
async fn ordered_role_returning_delete_keeps_empty_roles_and_refuses_population_before_commit() {
    let installed = installed_with_ordered_role();
    let role = RoleId::new("membership", "participant").unwrap();
    for populated in [false, true] {
        let batch = ProjectedBatch::try_new(
            &installed,
            type_id(TypeKind::Relation, "membership"),
            ProjectedBatchOperation::Delete,
            vec![ProjectedBatchRow::Delete { iid: "0x20".into() }],
        )
        .unwrap();
        let mut document = membership_document(0, "0x20", "m-1", "0xab");
        document["role_players"][0]["role"] = json!("membership:member");
        if populated {
            document["role_players"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "role": "membership:participant", "iid": "0xac", "type_name": "person",
                    "attributes": {"identifier": [{"value": "ordered-player"}]},
                }));
        }
        let (database, state) = fixture(
            vec![
                Response::Documents(vec![document]),
                Response::Documents(vec![]),
            ],
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );
        let result = ProjectedBatchExecutor::new(&installed)
            .returning_deleted()
            .execute(&database, &batch, control())
            .await;
        if populated {
            assert_eq!(
                result.unwrap_err().code().as_str(),
                "query_plan_hydration_ordered_role"
            );
            let state = state.lock().unwrap();
            assert_eq!(state.calls.len(), 1);
            assert!(!state.calls[0].0.contains("delete"));
            assert_eq!((state.commits, state.rollbacks), (0, 1));
        } else {
            let ProjectedBatchResult::Things(things) = result.unwrap() else {
                panic!("returning deletion")
            };
            assert_eq!(things.count(), 1);
            assert_eq!(things.items()[0].iid(), "0x20");
            assert!(things.items()[0].is_deleted());
            assert!(things.items()[0].roles()[&role].is_empty());
            let state = state.lock().unwrap();
            assert_eq!(state.calls.len(), 2);
            assert!(!state.calls[0].0.contains("delete"));
            assert!(state.calls[1].0.contains("delete"));
            assert_eq!((state.commits, state.rollbacks), (1, 0));
        }
    }
}

#[tokio::test]
async fn returning_batch_captures_all_chunks_before_any_deletion() {
    let installed = installed();
    let batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Delete,
        (0..5000)
            .map(|ordinal| ProjectedBatchRow::Delete {
                iid: format!("0x{:04x}", ordinal + 1),
            })
            .collect(),
    )
    .unwrap();
    for fail_last in [false, true] {
        let mut responses = Vec::new();
        let ranges = (0..5000)
            .step_by(64)
            .map(|start| start..(start + 64).min(5000))
            .collect::<Vec<_>>();
        for range in ranges.clone() {
            responses.push(Response::Documents(
                range
                    .map(|ordinal| {
                        person_document(
                            ordinal,
                            &format!("0x{:04x}", ordinal + 1),
                            &format!("p-{ordinal}"),
                        )
                    })
                    .collect(),
            ));
        }
        for _ in 1..ranges.len() {
            responses.push(Response::Documents(vec![]));
        }
        responses.push(if fail_last {
            Response::ProviderAfter(vec![])
        } else {
            Response::Documents(vec![])
        });
        let (database, state) = fixture(
            responses,
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );
        let result = ProjectedBatchExecutor::new(&installed)
            .returning_deleted()
            .execute(&database, &batch, control())
            .await;
        if fail_last {
            assert_eq!(
                result.unwrap_err().code().as_str(),
                "provider_operation_failed"
            );
            let state = state.lock().unwrap();
            assert_eq!(state.opens, [TxType::Write]);
            assert_eq!(state.calls.len(), 2 * ranges.len());
            assert!(
                state.calls[..ranges.len()]
                    .iter()
                    .all(|(query, _)| query.contains("fetch") && !query.contains("delete"))
            );
            assert_eq!((state.commits, state.rollbacks), (0, 1));
            continue;
        }
        let ProjectedBatchResult::Things(things) = result.unwrap() else {
            panic!("returning deletion");
        };
        assert_eq!(things.count(), 5000);
        for (ordinal, thing) in things.items().iter().enumerate() {
            assert!(thing.is_deleted());
            assert_eq!(thing.iid(), format!("0x{:04x}", ordinal + 1));
        }
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 2 * ranges.len());
        assert!(
            state.calls[..ranges.len()]
                .iter()
                .all(|(query, _)| query.contains("fetch") && !query.contains("delete"))
        );
        assert!(
            state.calls[ranges.len()..]
                .iter()
                .all(|(query, _)| query.contains("delete"))
        );
        for ((query, rows), range) in state.calls.iter().zip(ranges.iter().chain(&ranges)) {
            assert!(rows.rows.is_empty());
            for ordinal in range.clone() {
                assert!(query.contains(&format!("iid 0x{:04x};", ordinal + 1)));
            }
        }
        assert_eq!((state.commits, state.rollbacks), (1, 0));
    }
}

/// Key-selected model whose returning deletion sends its selector as a Given row.
#[derive(Debug)]
struct KeyedPerson {
    iid: Option<String>,
    identifier: String,
}

impl type_bridge_orm::_entity::TypeBridgeEntity for KeyedPerson {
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
        vec![(
            "identifier",
            type_bridge_orm::AttributeValue::String(self.identifier.clone()),
        )]
    }
    fn from_document(doc: &serde_json::Map<String, Value>) -> Result<Self, OrmError> {
        Ok(Self {
            iid: None,
            identifier: doc["identifier"].as_str().unwrap_or_default().to_owned(),
        })
    }
}

#[tokio::test]
async fn returning_capture_keeps_the_first_malformed_item_over_a_later_provider_failure() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Transport {
        /// A key selector reaches the provider as one Given row.
        GivenRows,
        /// Projected IIDs are rendered as literal membership on a Given backend.
        LiteralMembership,
        /// A backend without Given rows receives the same literal membership.
        LiteralWithoutGiven,
    }
    for transport in [
        Transport::GivenRows,
        Transport::LiteralMembership,
        Transport::LiteralWithoutGiven,
    ] {
        let installed = installed_for_manager_reads();
        let mut malformed = person_document(0, "0x10", "p");
        malformed.as_object_mut().unwrap().remove("attributes");
        // A later well-formed item must not hide the first malformed one.
        let documents = vec![malformed, person_document(0, "0x11", "q")];
        let (database, state) = fixture(
            vec![Response::ProviderAfter(documents)],
            Version::new(3, 13, 6),
            transport != Transport::LiteralWithoutGiven,
            CommitBehavior::Success,
        );
        let code = if transport == Transport::GivenRows {
            let manager = type_bridge_orm::_manager::EntityManager::<KeyedPerson>::from_registry(
                &database,
                Arc::new(installed.match_registry().unwrap()),
            )
            .unwrap();
            let error = manager
                .delete_returning(&KeyedPerson {
                    iid: None,
                    identifier: "p".into(),
                })
                .await
                .unwrap_err();
            let OrmError::Match(error) = error else {
                panic!("snapshot decode refusal: {error:?}");
            };
            error.code().as_str().to_owned()
        } else {
            let batch = ProjectedBatch::try_new(
                &installed,
                type_id(TypeKind::Entity, "person"),
                ProjectedBatchOperation::Delete,
                vec![ProjectedBatchRow::Delete { iid: "0x10".into() }],
            )
            .unwrap();
            ProjectedBatchExecutor::new(&installed)
                .returning_deleted()
                .execute(&database, &batch, control())
                .await
                .unwrap_err()
                .code()
                .as_str()
                .to_owned()
        };
        assert_eq!(code, "query_remote_document_value", "{transport:?}");
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 1, "{transport:?}");
        let (query, rows) = &state.calls[0];
        assert!(!query.contains("delete"), "{transport:?}");
        if transport == Transport::GivenRows {
            assert_eq!(rows.rows.len(), 1, "{transport:?}");
        } else {
            assert!(rows.rows.is_empty(), "{transport:?}");
            assert!(query.contains("iid 0x10;"), "{transport:?}");
        }
        assert_eq!((state.commits, state.rollbacks), (0, 1), "{transport:?}");
    }
}

#[tokio::test]
async fn self_updates_verify_source_iids_with_immutable_keys_in_one_statement() {
    let installed = installed_with_schema(
        "format: typebridge.schema/v2\nattributes:\n  identifier: { value: string }\nrelations:\n  membership:\n    owns:\n      identifier: { key: true }\n    relates:\n      member: { card: { min: 0, max: 1 } }\nplays:\n  membership:\n    membership: [member]\n",
        ProjectionHandler::python_v1(),
    );
    let membership = type_id(TypeKind::Relation, "membership");
    let member = RoleId::new("membership", "member").unwrap();
    let key = field(&membership, "identifier");
    for by_iid in [false, true] {
        for (source_iid, returned_iid, accepted) in [
            ("0x20", "0x20", true),
            ("0x99", "0x20", false),
            ("0x20", "0x99", false),
        ] {
            if by_iid && source_iid != "0x20" {
                continue;
            }
            let reference = ProjectedReference::try_new(
                &installed,
                membership.clone(),
                by_iid.then(|| "0x20".to_owned()),
                vec![(key.clone(), string_value(&installed, "identifier", "old"))],
            )
            .unwrap();
            let replacement = ProjectedCreate::try_new(
                &installed,
                membership.clone(),
                vec![(
                    key.clone(),
                    vec![string_value(&installed, "identifier", "old")],
                )],
                vec![(member.clone(), vec![reference])],
            )
            .unwrap();
            let batch = ProjectedBatch::try_new(
                &installed,
                membership.clone(),
                ProjectedBatchOperation::Update,
                vec![ProjectedBatchRow::Update {
                    iid: "0x20".into(),
                    replacement,
                }],
            )
            .unwrap();
            let mut document = json!({"ordinal":0,"_iid":"0x20","_type":"membership","attributes":{"identifier":[{"value":"old"}]},"role_players":[{"role":"member","iid":returned_iid,"type_name":"membership","attributes":{"identifier":[{"value":"old"}]}}],"reference_0_3":source_iid});
            if by_iid {
                document.as_object_mut().unwrap().remove("reference_0_3");
            }
            let (database, state) = fixture(
                vec![Response::Documents(vec![document])],
                Version::new(3, 13, 6),
                true,
                CommitBehavior::Success,
            );
            let result = ProjectedBatchExecutor::new(&installed)
                .execute(&database, &batch, control())
                .await;
            if accepted {
                result.unwrap();
            } else {
                assert_eq!(
                    result.unwrap_err().code().as_str(),
                    "provider_identity_mismatch"
                );
            }
            let state = state.lock().unwrap();
            assert_eq!(state.calls.len(), 1);
            assert_eq!(
                state.calls[0]
                    .0
                    .contains("\"reference_0_3\": iid($player3)"),
                !by_iid
            );
            assert_eq!(
                (state.commits, state.rollbacks),
                if accepted { (1, 0) } else { (0, 1) }
            );
        }
    }
}

#[tokio::test]
async fn raised_query_dimensions_keep_wide_projected_batches_in_one_statement() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let tag = field(&person, "tag");
    let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
    limits.structural.bindings = 1024;
    limits.structural.boolean_terms = 512;
    for given in [false, true] {
        for operation in [
            ProjectedBatchOperation::Insert,
            ProjectedBatchOperation::Put,
            ProjectedBatchOperation::Update,
        ] {
            let create = ProjectedCreate::try_new(
                &installed,
                person.clone(),
                vec![
                    (
                        field(&person, "identifier"),
                        vec![string_value(&installed, "identifier", "wide")],
                    ),
                    (
                        tag.clone(),
                        (0..300)
                            .map(|index| string_value(&installed, "tag", &format!("v-{index:04}")))
                            .collect(),
                    ),
                ],
                vec![],
            )
            .unwrap();
            let row = if operation == ProjectedBatchOperation::Update {
                ProjectedBatchRow::Update {
                    iid: "0x10".into(),
                    replacement: create,
                }
            } else {
                ProjectedBatchRow::Create(create)
            };
            let batch =
                ProjectedBatch::try_new(&installed, person.clone(), operation, vec![row]).unwrap();
            let mut document = person_document(0, "0x10", "wide");
            document["attributes"]["tag"] = (0..300)
                .map(|index| json!({"value":format!("v-{index:04}")}))
                .collect::<Vec<_>>()
                .into();
            let (database, state) = fixture(
                vec![Response::Documents(vec![document])],
                Version::new(3, 13, 6),
                given,
                CommitBehavior::Success,
            );
            let database = database.with_query_limits(limits).unwrap();
            let ProjectedBatchResult::Things(things) = ProjectedBatchExecutor::new(&installed)
                .execute(&database, &batch, control())
                .await
                .unwrap()
            else {
                panic!("write result")
            };
            assert_eq!(things.items()[0].fields()[&tag].len(), 300);
            let state = state.lock().unwrap();
            assert_eq!(state.opens, [TxType::Write]);
            assert_eq!(
                state.calls.len(),
                1,
                "operation={operation:?} given={given}"
            );
            assert_eq!((state.commits, state.rollbacks), (1, 0));
        }
    }
}

#[tokio::test]
async fn missing_wide_player_rolls_back_before_allocation() {
    let installed = installed_with_schema(
        &SCHEMA.replace("  membership:\n    owns:\n      identifier: { key: true }", "  membership:\n    owns:\n      identifier: { key: true }\n      tag: { card: { min: 0 } }"),
        ProjectionHandler::python_v1(),
    );
    let membership = type_id(TypeKind::Relation, "membership");
    let person = type_id(TypeKind::Entity, "person");
    let member = RoleId::new("membership", "member").unwrap();
    let create = ProjectedCreate::try_new(
        &installed,
        membership.clone(),
        vec![
            (
                field(&membership, "identifier"),
                vec![string_value(
                    &installed,
                    "identifier",
                    "missing-wide-player",
                )],
            ),
            (
                field(&membership, "tag"),
                (0..300)
                    .map(|index| string_value(&installed, "tag", &format!("tag-{index}")))
                    .collect(),
            ),
        ],
        vec![(
            member.clone(),
            (1..=3)
                .map(|index| {
                    ProjectedReference::try_new(
                        &installed,
                        person.clone(),
                        Some(format!("0x{index:04x}")),
                        vec![],
                    )
                    .unwrap()
                })
                .collect(),
        )],
    )
    .unwrap();
    let batch = ProjectedBatch::try_new(
        &installed,
        membership.clone(),
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(create)],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![Response::ReferenceGuard(vec![
            json!({"ordinal":1,"iid":"0x0002","_type":"person"}),
        ])],
        Version::new(3, 13, 6),
        true,
        CommitBehavior::Success,
    );
    let error = ProjectedBatchExecutor::new(&installed)
        .execute(&database, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(error.code().as_str(), "projected_batch_reference_missing");
    assert_eq!(error.category(), ErrorCategory::Integrity);
    assert_eq!(
        error.path(),
        &[
            SdkDiagnosticPathSegment::Argument(
                type_bridge_contract::sdk_diagnostic::SdkDiagnosticName::new("rows").unwrap()
            ),
            SdkDiagnosticPathSegment::Index(0),
            SdkDiagnosticPathSegment::Type(membership),
            SdkDiagnosticPathSegment::Role(member),
            SdkDiagnosticPathSegment::Index(2),
            SdkDiagnosticPathSegment::Type(person),
        ]
    );
    let state = state.lock().unwrap();
    assert_eq!(state.opens, [TxType::Write]);
    assert_eq!(state.calls.len(), 1);
    assert!(!state.calls[0].0.contains("insert"));
    assert_eq!((state.commits, state.rollbacks), (0, 1));
}
#[tokio::test]
async fn required_wide_fields_keep_a_same_plan_replacement_proof_and_roll_back_last_failure() {
    let installed = installed_with_schema(
        &SCHEMA.replace("tag: { card: { min: 0 } }", "tag: { card: { min: 1 } }"),
        ProjectionHandler::python_v1(),
    );
    let person = type_id(TypeKind::Entity, "person");
    let tag = field(&person, "tag");
    for count in [254, 300, 1000] {
        for operation in [
            ProjectedBatchOperation::Put,
            ProjectedBatchOperation::Update,
        ] {
            let boundary = if operation == ProjectedBatchOperation::Update {
                253
            } else {
                254
            };
            for fail_last in [false, true] {
                let values = (0..count)
                    .map(|index| string_value(&installed, "tag", &format!("v-{index:04}")))
                    .collect();
                let create = ProjectedCreate::try_new(
                    &installed,
                    person.clone(),
                    vec![
                        (
                            field(&person, "identifier"),
                            vec![string_value(&installed, "identifier", "wide")],
                        ),
                        (tag.clone(), values),
                    ],
                    vec![],
                )
                .unwrap();
                let row = if operation == ProjectedBatchOperation::Update {
                    ProjectedBatchRow::Update {
                        iid: "0x10".into(),
                        replacement: create,
                    }
                } else {
                    ProjectedBatchRow::Create(create)
                };
                let batch =
                    ProjectedBatch::try_new(&installed, person.clone(), operation, vec![row])
                        .unwrap();
                let mut document = person_document(0, "0x10", "wide");
                document["attributes"]["tag"] = (0..count)
                    .map(|index| json!({"value":format!("v-{index:04}")}))
                    .collect::<Vec<_>>()
                    .into();
                let mut responses = Vec::new();
                if count > boundary {
                    responses.push(Response::Documents(vec![
                        json!({"ordinal":0,"iid":"0x10","_type":"person"}),
                    ]));
                }
                responses.push(if fail_last {
                    Response::ProviderAfter(vec![document])
                } else {
                    Response::Documents(vec![document])
                });
                let (database, state) = fixture(
                    responses,
                    Version::new(3, 13, 6),
                    true,
                    CommitBehavior::Success,
                );
                let result = ProjectedBatchExecutor::new(&installed)
                    .execute(&database, &batch, control())
                    .await;
                if fail_last {
                    assert_eq!(
                        result.unwrap_err().code().as_str(),
                        "provider_operation_failed"
                    );
                } else {
                    let ProjectedBatchResult::Things(things) = result.unwrap_or_else(|error| {
                        panic!("count={count} operation={operation:?}: {error:?}")
                    }) else {
                        panic!("write result")
                    };
                    assert_eq!(things.items()[0].fields()[&tag].len(), count);
                    let actual = things.items()[0].fields()[&tag]
                        .iter()
                        .map(|value| value.value().clone())
                        .collect::<std::collections::BTreeSet<_>>();
                    let expected = (0..count)
                        .map(|index| {
                            CanonicalValue::String(
                                CanonicalString::new(format!("v-{index:04}")).unwrap(),
                            )
                        })
                        .collect();
                    assert_eq!(actual, expected);
                }
                let state = state.lock().unwrap();
                assert_eq!(state.opens, [TxType::Write]);
                assert_eq!(state.calls.len(), if count <= boundary { 1 } else { 2 });
                assert_eq!(
                    state
                        .calls
                        .iter()
                        .filter(|(query, _)| query.contains("fetch"))
                        .count(),
                    1
                );
                if count > boundary {
                    assert!(!state.calls[0].0.contains("fetch"));
                }
                assert_eq!(
                    (state.commits, state.rollbacks),
                    if fail_last { (0, 1) } else { (1, 0) }
                );
            }
        }
    }
}

#[tokio::test]
async fn returning_delete_inspection_matches_execution_resource_refusals() {
    let installed = installed();
    for rows in [1, 65] {
        let batch = ProjectedBatch::try_new(
            &installed,
            type_id(TypeKind::Entity, "person"),
            ProjectedBatchOperation::Delete,
            (1..=rows)
                .map(|iid| ProjectedBatchRow::Delete {
                    iid: format!("0x{iid:04x}"),
                })
                .collect(),
        )
        .unwrap();
        for limits in [
            QueryExecutionResourceLimits {
                statements: Some(if rows == 1 { 1 } else { 3 }),
                ..Default::default()
            },
            QueryExecutionResourceLimits {
                bytes: batch.resource_measure().bytes() + 1,
                ..Default::default()
            },
        ] {
            let (database, state) = fixture(
                vec![],
                Version::new(3, 14, 0),
                true,
                CommitBehavior::Success,
            );
            let executor = ProjectedBatchExecutor::new(&installed).returning_deleted();
            let invocation =
                || ProjectedBatchInvocationControl::capture(limits, AnswerCancellation::default());
            let inspected = executor
                .explain_on_target(
                    type_bridge_orm::QueryTarget::Database(&database),
                    &batch,
                    invocation(),
                )
                .unwrap_err();
            assert!(state.lock().unwrap().opens.is_empty());
            let executed = executor
                .execute(&database, &batch, invocation())
                .await
                .unwrap_err();
            assert_eq!(inspected, executed, "rows={rows}, limits={limits:?}");
            assert!(state.lock().unwrap().calls.is_empty());
        }
    }
}

#[tokio::test]
async fn native_batch_inspection_matches_provider_admission_and_empty_noop() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    let (database, state) = fixture(
        vec![],
        Version::new(3, 11, 0),
        true,
        CommitBehavior::Success,
    );
    let executor = ProjectedBatchExecutor::new(&installed);
    for nonempty in [false, true] {
        let batch = ProjectedBatch::try_new(
            &installed,
            person.clone(),
            ProjectedBatchOperation::Insert,
            if nonempty {
                vec![ProjectedBatchRow::Create(person_create(&installed, "key"))]
            } else {
                vec![]
            },
        )
        .unwrap();
        let inspected = executor.explain_on_target(
            type_bridge_orm::QueryTarget::Database(&database),
            &batch,
            control(),
        );
        let executed = executor.execute(&database, &batch, control()).await;
        if nonempty {
            assert_eq!(inspected.unwrap_err(), executed.unwrap_err());
        } else {
            assert!(inspected.unwrap().steps.is_empty());
            assert!(executed.is_ok());
        }
    }
    let state = state.lock().unwrap();
    assert!(state.opens.is_empty());
    assert!(state.calls.is_empty());
}

#[tokio::test]
async fn single_write_explanation_uses_the_recorded_native_transport() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    for given in [false, true] {
        let executor = type_bridge_orm::ProjectedCrudExecutor::new(&installed);
        let batch = executor
            .single_controlled_write_batch(
                &person,
                ProjectedBatchOperation::Insert,
                ProjectedBatchRow::Create(person_create(&installed, "caller-key")),
                &control(),
            )
            .unwrap();
        let (database, state) = fixture(
            vec![Response::Documents(vec![
                json!({"_iid":"0x10", "_type":"person", "attributes":{"identifier":"caller-key"}}),
            ])],
            Version::new(3, 14, 0),
            given,
            CommitBehavior::Success,
        );
        state.lock().unwrap().allow_materializing = true;
        let explanation = executor
            .explain_single_write_on_target(
                type_bridge_orm::QueryTarget::Database(&database),
                &batch,
                control(),
            )
            .unwrap();
        assert!(state.lock().unwrap().calls.is_empty());
        let type_bridge_orm::execution_program::ExplainedStep::Bound {
            plan,
            inlined_inputs,
            ..
        } = &explanation.steps[0]
        else {
            panic!("bound");
        };
        assert_eq!(plan.given.row_count, usize::from(given));
        assert_eq!(inlined_inputs.is_empty(), given);
        let result = executor
            .execute_single_write_on_target(
                type_bridge_orm::QueryTarget::Database(&database),
                &batch,
                control(),
                Ok,
            )
            .await
            .unwrap();
        assert_eq!(result.count(), 1);
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 1);
        let (wire, rows) = &state.calls[0];
        assert_eq!(rows.rows.is_empty(), !given);
        if given {
            assert_eq!(plan.statements.as_slice(), std::slice::from_ref(wire));
        } else {
            assert!(wire.contains("caller-key"));
            assert!(!plan.statements[0].contains("caller-key"));
            assert!(plan.statements[0].contains("<input>"));
        }
        assert_eq!((state.commits, state.rollbacks), (1, 0));
    }
}

#[tokio::test]
async fn missing_keyed_updates_check_every_proof_chunk() {
    let installed = installed();
    let batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Update,
        (0..65)
            .map(|ordinal| ProjectedBatchRow::Update {
                iid: format!("0x{:04x}", ordinal + 16),
                replacement: person_create(&installed, &format!("key-{ordinal}")),
            })
            .collect(),
    )
    .unwrap();
    for (changed_last, fail_last) in [(false, false), (true, false), (false, true)] {
        let mut last = json!({"ordinal":64});
        if changed_last {
            last["actual"] =
                json!({"kind":"thing","iid":"0x0050","type_id":{"kind":"entity","label":"person"}});
        }
        let responses = vec![
            Response::Documents(vec![]),
            Response::Documents(vec![]),
            Response::Documents((0..64).map(|ordinal| json!({"ordinal":ordinal})).collect()),
            if fail_last {
                Response::Error("last key proof")
            } else {
                Response::Documents(vec![last])
            },
        ];
        let (database, state) = fixture(
            responses,
            Version::new(3, 14, 0),
            true,
            CommitBehavior::Success,
        );
        let result = ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await;
        let explanation = ProjectedBatchExecutor::new(&installed)
            .explain_on_target(
                type_bridge_orm::QueryTarget::Database(&database),
                &batch,
                control(),
            )
            .unwrap();
        assert_eq!(explanation.read_statements.min, 0);
        assert_eq!(explanation.read_statements.max, Some(2));
        if changed_last {
            let error = result.unwrap_err();
            assert_eq!(error.code().as_str(), "query_plan_key_update");
            assert!(error.path().contains(&SdkDiagnosticPathSegment::Index(64)));
        } else if fail_last {
            assert_eq!(
                result.unwrap_err().code().as_str(),
                "provider_operation_failed"
            );
        } else {
            let ProjectedBatchResult::Things(things) = result.unwrap() else {
                panic!("things");
            };
            assert!(things.items().is_empty());
            assert!(things.input_indexes().is_empty());
        }
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 4);
        assert_eq!(state.calls[2].1.rows.len(), 64);
        assert_eq!(state.calls[3].1.rows.len(), 1);
        assert!(state.responses.is_empty());
        assert_eq!(
            (state.commits, state.rollbacks),
            if changed_last || fail_last {
                (0, 1)
            } else {
                (1, 0)
            }
        );
    }
}

fn installed_with_composite_key() -> InstalledRuntimeProjection {
    let schema = SCHEMA
        .replacen(
            "  tag: { value: string }",
            "  other: { value: string }\n  tag: { value: string }",
            1,
        )
        .replacen(
            "      identifier: { key: true }",
            "      identifier: { key: true }\n      other: { key: true }",
            1,
        );
    installed_with_schema(&schema, ProjectionHandler::python_v1())
}

#[test]
fn composite_key_replacements_require_every_key() {
    let installed = installed_with_composite_key();
    let person = type_id(TypeKind::Entity, "person");
    for supplied in ["identifier", "other"] {
        let error = ProjectedCreate::try_new(
            &installed,
            person.clone(),
            vec![(
                field(&person, supplied),
                vec![string_value(&installed, supplied, "key")],
            )],
            vec![],
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "missing_required_field");
    }
}

#[tokio::test]
async fn composite_missing_updates_validate_three_proof_chunks_and_stop_early() {
    use type_bridge_orm::execution_program::ExplainedStep;
    let installed = installed_with_composite_key();
    let person = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        person.clone(),
        ProjectedBatchOperation::Update,
        (0..129)
            .map(|ordinal| ProjectedBatchRow::Update {
                iid: format!("0x{:04x}", ordinal + 16),
                replacement: ProjectedCreate::try_new(
                    &installed,
                    person.clone(),
                    ["identifier", "other", "tag"]
                        .into_iter()
                        .map(|name| {
                            (
                                field(&person, name),
                                vec![string_value(&installed, name, &format!("{name}-{ordinal}"))],
                            )
                        })
                        .collect(),
                    vec![],
                )
                .unwrap(),
            })
            .collect(),
    )
    .unwrap();
    for case in [
        "missing",
        "changed_last",
        "provider_last",
        "changed_middle",
        "wrong_ordinal",
    ] {
        let mut responses = (0..3)
            .map(|_| Response::Documents(vec![]))
            .collect::<Vec<_>>();
        for start in [0, 64, 128] {
            let mut rows = (start..(start + 64).min(129))
                .map(|ordinal| json!({"ordinal":ordinal}))
                .collect::<Vec<_>>();
            if (case == "changed_last" && start == 128) || (case == "changed_middle" && start == 64)
            {
                rows[0]["actual"] = json!({"kind":"thing","iid":format!("0x{:04x}",start+16),"type_id":{"kind":"entity","label":"person"}});
            }
            if case == "wrong_ordinal" && start == 64 {
                rows.swap(0, 1);
            }
            responses.push(if case == "provider_last" && start == 128 {
                Response::Error("last composite key proof")
            } else {
                Response::Documents(rows)
            });
        }
        let (database, state) = fixture(
            responses,
            Version::new(3, 14, 0),
            true,
            CommitBehavior::Success,
        );
        let executor = ProjectedBatchExecutor::new(&installed);
        let explanation = executor
            .explain_on_target(
                type_bridge_orm::QueryTarget::Database(&database),
                &batch,
                control(),
            )
            .unwrap();
        assert_eq!(explanation.read_statements.min, 0);
        assert_eq!(explanation.read_statements.max, Some(3));
        let proof_range = explanation
            .steps
            .iter()
            .find_map(|step| {
                let ExplainedStep::Conditional { when_true, .. } = step else {
                    return None;
                };
                when_true.iter().find_map(|step| {
                    let ExplainedStep::DeferredProgram {
                        template,
                        read_statements,
                        ..
                    } = step
                    else {
                        return None;
                    };
                    (template["kind"] == "update_key_guard").then_some(read_statements)
                })
            })
            .expect("native conditional key proof");
        assert_eq!(proof_range.min, 1);
        assert_eq!(proof_range.max, Some(3));
        let result = executor.execute(&database, &batch, control()).await;
        match case {
            "missing" => {
                let ProjectedBatchResult::Things(things) = result.unwrap() else {
                    panic!("things");
                };
                assert!(things.items().is_empty());
            }
            "provider_last" => assert_eq!(
                result.unwrap_err().code().as_str(),
                "provider_operation_failed"
            ),
            "wrong_ordinal" => assert_eq!(result.unwrap_err().code().as_str(), "internal_failure"),
            _ => {
                let error = result.unwrap_err();
                assert_eq!(error.code().as_str(), "query_plan_key_update");
                assert!(error.path().contains(&SdkDiagnosticPathSegment::Index(
                    if case == "changed_last" { 128 } else { 64 }
                )));
            }
        }
        let state = state.lock().unwrap();
        let early = matches!(case, "changed_middle" | "wrong_ordinal");
        assert_eq!(state.calls.len(), if early { 5 } else { 6 });
        assert_eq!(state.responses.len(), usize::from(early));
        assert_eq!(state.calls[3].1.rows.len(), 64);
        assert_eq!(state.calls[4].1.rows.len(), 64);
        assert_eq!(state.calls[3].1.variables.len(), 4); // ordinal, IID and both keys
        if !early {
            assert_eq!(state.calls[5].1.rows.len(), 1);
        }
        assert_eq!(
            (state.commits, state.rollbacks),
            if case == "missing" { (1, 0) } else { (0, 1) }
        );
    }
}

#[tokio::test]
async fn iid_batch_chunks_keep_global_order_and_rollback_the_last_chunk() {
    let installed = installed();
    let person = type_id(TypeKind::Entity, "person");
    for fail_last in [false, true] {
        let batch = ProjectedBatch::try_new(
            &installed,
            person.clone(),
            ProjectedBatchOperation::Update,
            (0..300)
                .map(|index| ProjectedBatchRow::Update {
                    iid: format!("0x{:x}", index + 16),
                    replacement: person_create(&installed, &format!("key-{index}")),
                })
                .collect(),
        )
        .unwrap();
        let mut responses = Vec::new();
        for start in [0, 64, 128, 192, 256] {
            responses.push(if fail_last && start == 256 {
                Response::Error("last chunk")
            } else {
                Response::Documents(
                    (start..(start + 64).min(300))
                        .map(|index| {
                            person_document(
                                index,
                                &format!("0x{:x}", index + 16),
                                &format!("key-{index}"),
                            )
                        })
                        .collect(),
                )
            });
        }
        let (database, state) = fixture(
            responses,
            Version::new(3, 13, 6),
            true,
            CommitBehavior::Success,
        );
        let result = ProjectedBatchExecutor::new(&installed)
            .execute(&database, &batch, control())
            .await;
        if fail_last {
            assert!(result.is_err());
        } else {
            let ProjectedBatchResult::Things(things) = result.unwrap() else {
                panic!("things")
            };
            assert_eq!(things.input_indexes(), (0..300).collect::<Vec<_>>());
            assert_eq!(things.items().len(), 300);
        }
        let state = state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Write]);
        assert_eq!(state.calls.len(), 5);
        assert!(state.calls.iter().all(|(_, rows)| rows.rows.len() <= 64));
        assert_eq!(
            (state.commits, state.rollbacks),
            if fail_last { (0, 1) } else { (1, 0) }
        );
    }
}
#[tokio::test]
async fn manager_read_explanations_match_recorded_dispatches() {
    use type_bridge_contract::projection::ProjectedTokenIdentity;
    use type_bridge_orm::MatchMode;
    use type_bridge_orm::execution_program::ExplainedStep;
    use type_bridge_orm::{
        ProjectedManagerComparison, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, ProjectedManagerReadTerminal as Terminal,
        QueryTarget,
    };
    let installed = installed_for_manager_reads();
    let person = type_id(TypeKind::Entity, "person");
    let empty = ProjectedManagerFilter::try_new(&installed, person.clone()).unwrap();
    let keyed = empty
        .try_and(
            &installed,
            &ProjectedTokenIdentity::Field {
                owner: person.clone(),
                field: field(&person, "identifier"),
            },
            ProjectedManagerComparison::Eq,
            &string_value(&installed, "identifier", "read-key"),
        )
        .unwrap();
    let iid = empty
        .try_and_iid(
            &installed,
            &type_bridge_contract::id::Iid::new("0x10").unwrap(),
        )
        .unwrap();
    let no_matches = empty.try_and_iids(&installed, &[]).unwrap();
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let invocation = || {
        ProjectedManagerFilterInvocationControl::capture(
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        )
    };
    // Filter reads, released keyword reads, and the distinct IID-first builder.
    for (case, filter) in [
        ("filter", &keyed),
        ("keyword", &empty),
        ("iid", &iid),
        ("none", &no_matches),
    ] {
        for terminal in [
            Terminal::All,
            Terminal::First,
            Terminal::Count,
            Terminal::Exists,
        ] {
            if case == "iid" && terminal != Terminal::First {
                continue;
            }
            let (database, state) = fixture(
                vec![],
                Version::new(3, 14, 0),
                true,
                CommitBehavior::Success,
            );
            state.lock().unwrap().allow_materializing = true;
            let target = QueryTarget::Database(&database);
            let explanation = if case == "keyword" {
                executor
                    .explain_compatibility_on_target(
                        target,
                        &person,
                        &[],
                        MatchMode::Exact,
                        terminal,
                        invocation(),
                    )
                    .unwrap()
            } else {
                executor
                    .explain_on_target(target, filter, terminal, invocation())
                    .unwrap()
            };
            assert!(
                state.lock().unwrap().opens.is_empty(),
                "inspection opened a transaction"
            );
            let mut expected = Vec::new();
            for step in &explanation.steps {
                let ExplainedStep::Bound { plan, .. } = step else {
                    panic!("unexpected read step: {step:?}");
                };
                expected.extend(plan.statements.iter().cloned());
            }
            for statement in &expected {
                let response = if statement.contains("reduce ") {
                    // A count reduces into the lowerer's own variable; other
                    // reductions project theirs last.
                    let variable = if statement.contains("reduce $PlanCount = count") {
                        "PlanCount"
                    } else {
                        statement
                            .rsplit("select $")
                            .next()
                            .unwrap()
                            .split(';')
                            .next()
                            .unwrap()
                    };
                    let value = if terminal == Terminal::Exists {
                        CanonicalValue::Boolean(false)
                    } else {
                        CanonicalValue::Long(0)
                    };
                    Response::Rows(vec![json!({variable: {"kind":"value", "value":value}})])
                } else if statement.contains("fetch") {
                    Response::Documents(vec![])
                } else {
                    Response::Rows(vec![])
                };
                state.lock().unwrap().responses.push_back(response);
            }
            if case == "keyword" {
                match terminal {
                    Terminal::All => {
                        executor
                            .compatibility_all_on_target(target, &person, &[], invocation())
                            .await
                            .unwrap();
                    }
                    Terminal::First => {
                        executor
                            .compatibility_first_on_target(target, &person, &[], invocation())
                            .await
                            .unwrap();
                    }
                    Terminal::Count => {
                        assert_eq!(
                            executor
                                .compatibility_count_on_target(target, &person, &[], invocation())
                                .await
                                .unwrap(),
                            0
                        );
                    }
                    Terminal::Exists => {
                        assert!(
                            !executor
                                .compatibility_exists_on_target(target, &person, &[], invocation())
                                .await
                                .unwrap()
                        );
                    }
                    _ => unreachable!(),
                }
            } else {
                match terminal {
                    Terminal::All => {
                        executor
                            .all_on_target(target, filter, invocation())
                            .await
                            .unwrap();
                    }
                    Terminal::First => {
                        executor
                            .first_on_target(target, filter, invocation())
                            .await
                            .unwrap();
                    }
                    Terminal::Count => {
                        assert_eq!(
                            executor
                                .count_on_target(target, filter, invocation())
                                .await
                                .unwrap(),
                            0
                        );
                    }
                    Terminal::Exists => {
                        assert!(!executor.exists_on_target(target, filter, invocation()).await.unwrap_or_else(|error| panic!("{case} {terminal:?}: {error:?}; expected={expected:?}; calls={:?}", state.lock().unwrap().calls)));
                    }
                    _ => unreachable!(),
                }
            }
            let state = state.lock().unwrap();
            assert_eq!(
                state
                    .calls
                    .iter()
                    .map(|(text, _)| text.replace("iid 0x10;", "iid {root_iid_0};"))
                    .collect::<Vec<_>>(),
                expected,
                "{case} {terminal:?}"
            );
            assert!(state.responses.is_empty());
            if case == "none" {
                assert!(state.opens.is_empty());
            }
        }
    }
}

#[tokio::test]
async fn manager_read_inspection_keeps_owned_and_borrowed_provider_transport() {
    use type_bridge_contract::projection::ProjectedTokenIdentity;
    use type_bridge_orm::{
        ProjectedManagerComparison, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, ProjectedManagerReadTerminal, QueryTarget,
    };
    let installed = installed_for_manager_reads();
    let model = type_id(TypeKind::Entity, "person");
    let filter = ProjectedManagerFilter::try_new(&installed, model.clone())
        .unwrap()
        .try_and(
            &installed,
            &ProjectedTokenIdentity::Field {
                owner: model.clone(),
                field: field(&model, "identifier"),
            },
            ProjectedManagerComparison::Eq,
            &string_value(&installed, "identifier", "versionless-key"),
        )
        .unwrap();
    use type_bridge_orm::_dynamic::{DynamicComparisonOp, DynamicExpr};
    let keyword = [DynamicExpr::Compare {
        attr_name: "identifier".into(),
        operator: DynamicComparisonOp::Eq,
        value: type_bridge_orm::AttributeValue::String("versionless-key".into()),
    }];
    let iid = ProjectedManagerFilter::try_new(&installed, model.clone())
        .unwrap()
        .try_and_iid(
            &installed,
            &type_bridge_contract::id::Iid::new("0x10").unwrap(),
        )
        .unwrap();
    for (version, given, borrowed) in
        [None, Some(Version::new(3, 14, 0))]
            .into_iter()
            .flat_map(|version| {
                [false, true].into_iter().flat_map(move |given| {
                    let version = version.clone();
                    [false, true].map(move |borrowed| (version.clone(), given, borrowed))
                })
            })
    {
        let state = Arc::new(Mutex::new(State {
            allow_materializing: true,
            responses: VecDeque::from([Response::Documents(vec![])]),
            ..Default::default()
        }));
        let database = Database::with_backend(
            Box::new(RecordingBackend {
                state: Arc::clone(&state),
                version: version.clone(),
                given,
                commit: CommitBehavior::Success,
            }),
            "versionless-read",
        );
        let transaction = if borrowed {
            Some(database.transaction_context(TxType::Read).await.unwrap())
        } else {
            None
        };
        let target = transaction
            .as_ref()
            .map_or(QueryTarget::Database(&database), QueryTarget::Transaction);
        let invocation = || {
            ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default())
        };
        let executor = ProjectedManagerFilterExecutor::new(&installed);
        let explanation = executor
            .explain_on_target(
                target,
                &filter,
                ProjectedManagerReadTerminal::All,
                invocation(),
            )
            .unwrap();
        assert!(state.lock().unwrap().calls.is_empty());
        assert!(
            executor
                .all_on_target(target, &filter, invocation())
                .await
                .unwrap()
                .is_empty()
        );
        let type_bridge_orm::execution_program::ExplainedStep::Bound { plan, .. } =
            &explanation.steps[0]
        else {
            panic!("bound read");
        };
        {
            let state = state.lock().unwrap();
            assert_eq!(state.calls.len(), 1);
            assert_eq!(state.calls[0].1.rows.is_empty(), !given);
            assert_eq!(plan.given.row_count, usize::from(given));
            if given {
                assert_eq!(
                    plan.statements.as_slice(),
                    std::slice::from_ref(&state.calls[0].0)
                );
            }
        }
        if !borrowed {
            for first in [false, true] {
                let explanation = if first {
                    executor.explain_on_target(
                        target,
                        &iid,
                        ProjectedManagerReadTerminal::First,
                        invocation(),
                    )
                } else {
                    executor.explain_compatibility_on_target(
                        target,
                        &model,
                        &keyword,
                        type_bridge_orm::MatchMode::Exact,
                        ProjectedManagerReadTerminal::All,
                        invocation(),
                    )
                }
                .unwrap();
                {
                    let mut state = state.lock().unwrap();
                    state.calls.clear();
                    state.responses.push_back(Response::Documents(vec![]));
                }
                if first {
                    assert!(
                        executor
                            .first_on_target(target, &iid, invocation())
                            .await
                            .unwrap()
                            .is_none()
                    );
                } else {
                    assert!(
                        executor
                            .compatibility_all_on_target(target, &model, &keyword, invocation())
                            .await
                            .unwrap()
                            .is_empty()
                    );
                }
                let type_bridge_orm::execution_program::ExplainedStep::Bound { plan, .. } =
                    &explanation.steps[0]
                else {
                    panic!("bound compatibility read");
                };
                let state = state.lock().unwrap();
                assert_eq!(state.calls.len(), 1);
                assert_eq!(plan.given.row_count, state.calls[0].1.rows.len());
                if first {
                    assert_eq!(
                        plan.statements,
                        [state.calls[0].0.replace("iid 0x10;", "iid {root_iid_0};")]
                    );
                } else if given && version.is_some() {
                    assert_eq!(
                        plan.statements.as_slice(),
                        std::slice::from_ref(&state.calls[0].0)
                    );
                }
            }
        }
        if let Some(transaction) = transaction {
            transaction.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn native_single_inspection_matches_request_byte_admission() {
    let installed = installed();
    for given in [false, true] {
        let executor = type_bridge_orm::ProjectedCrudExecutor::new(&installed);
        let batch = executor
            .single_controlled_write_batch(
                &type_id(TypeKind::Entity, "person"),
                ProjectedBatchOperation::Insert,
                ProjectedBatchRow::Create(person_create(&installed, "byte-budget")),
                &control(),
            )
            .unwrap();
        let invocation = || {
            ProjectedBatchInvocationControl::capture(
                QueryExecutionResourceLimits {
                    bytes: batch.resource_measure().bytes() + 1,
                    ..Default::default()
                },
                Default::default(),
            )
        };
        let (database, state) = fixture(
            vec![],
            Version::new(3, 14, 0),
            given,
            CommitBehavior::Success,
        );
        let inspected = executor.explain_single_write_on_target(
            type_bridge_orm::QueryTarget::Database(&database),
            &batch,
            invocation(),
        );
        let executed = executor
            .execute_single_write_on_target(
                type_bridge_orm::QueryTarget::Database(&database),
                &batch,
                invocation(),
                |_| Ok(()),
            )
            .await
            .unwrap_err()
            .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write);
        assert_eq!(
            executed.code().as_str(),
            type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT.as_str()
        );
        assert_eq!(
            inspected
                .unwrap_err()
                .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write),
            executed
        );
        let state = state.lock().unwrap();
        assert!(state.opens.is_empty());
        assert!(state.calls.is_empty());
    }
}

#[tokio::test]
async fn native_filtered_inspection_matches_request_byte_admission() {
    use type_bridge_contract::projection::ProjectedTokenIdentity;
    use type_bridge_orm::{
        ProjectedManagerComparison, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    let installed = installed_for_manager_reads();
    let model = type_id(TypeKind::Entity, "person");
    let filter_value = "x".repeat(16384);
    let filter = ProjectedManagerFilter::try_new(&installed, model.clone())
        .unwrap()
        .try_and(
            &installed,
            &ProjectedTokenIdentity::Field {
                owner: model.clone(),
                field: field(&model, "identifier"),
            },
            ProjectedManagerComparison::Eq,
            &string_value(&installed, "identifier", &filter_value),
        )
        .unwrap();
    // General filtered execution retains its capability-aware admission; it has
    // no extra batch-provider floor, even on a custom older backend.
    for (update, version) in [false, true].into_iter().flat_map(|update| {
        [Version::new(3, 11, 0), Version::new(3, 14, 0)].map(move |version| (update, version))
    }) {
        let replacement = person_create(&installed, "after");
        let bytes = filter.resource_measure().bytes() as u64
            + if update {
                replacement.resource_measure().bytes() as u64
            } else {
                0
            }
            + 1;
        let invocation = || {
            ProjectedManagerFilterInvocationControl::capture(
                QueryExecutionResourceLimits {
                    bytes,
                    ..Default::default()
                },
                Default::default(),
            )
        };
        let (database, state) = fixture(vec![], version.clone(), true, CommitBehavior::Success);
        let target = QueryTarget::Database(&database);
        let executor = ProjectedManagerFilterExecutor::new(&installed);
        let (inspected, executed) = if update {
            (
                executor.explain_update_on_target(
                    target,
                    &filter,
                    replacement.clone(),
                    invocation(),
                ),
                executor
                    .update_on_target(target, &filter, replacement, invocation())
                    .await
                    .map(|_| ()),
            )
        } else {
            (
                executor.explain_delete_on_target(target, &filter, invocation()),
                executor
                    .delete_on_target(target, &filter, invocation())
                    .await,
            )
        };
        let executed = executed
            .unwrap_err()
            .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write);
        assert_eq!(
            executed.code().as_str(),
            type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT.as_str()
        );
        if version == Version::new(3, 14, 0) {
            use type_bridge_contract::sdk_diagnostic::{
                SdkDiagnosticDetailValue, SdkDiagnosticName,
            };
            let Some(SdkDiagnosticDetailValue::ByteCount(actual)) = executed
                .details()
                .get(&SdkDiagnosticName::new("actual").unwrap())
            else {
                panic!("request size")
            };
            assert!(
                *actual >= bytes - 1 + filter_value.len() as u64,
                "typed filter input and dispatched Given row must both be counted: {executed:?}"
            );
        }
        assert_eq!(
            inspected
                .unwrap_err()
                .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write),
            executed,
            "update={update}"
        );
        assert!(state.lock().unwrap().calls.is_empty());
    }
}

#[tokio::test]
async fn batch_inspection_keeps_transaction_type_before_provider_floor() {
    use type_bridge_orm::QueryTarget;
    let installed = installed();
    let model = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        model,
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(
            &installed,
            "two-errors",
        ))],
    )
    .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 11, 0),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Read).await.unwrap();
    let executor = ProjectedBatchExecutor::new(&installed);
    let inspected = executor
        .explain_on_target(QueryTarget::Transaction(&transaction), &batch, control())
        .unwrap_err();
    let executed = executor
        .execute_in_transaction(&transaction, &batch, control())
        .await
        .unwrap_err();
    assert_eq!(inspected.code().as_str(), "transaction_type_mismatch");
    assert_eq!(inspected, executed);
    assert!(state.lock().unwrap().calls.is_empty());
    transaction.close().await.unwrap();
}

#[tokio::test]
async fn native_single_write_explanation_preserves_inline_delete_refusal() {
    use type_bridge_orm::{ProjectedCrudExecutor, QueryTarget};
    let installed = installed();
    let executor = ProjectedCrudExecutor::new(&installed);
    let batch = ProjectedBatch::try_single_delete(
        &installed,
        type_id(TypeKind::Entity, "person"),
        "0x10".into(),
        &control(),
    )
    .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 14, 0),
        true,
        CommitBehavior::Success,
    );
    let target = QueryTarget::Database(&database);
    let operation = type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write;
    let inspected = executor
        .explain_single_write_on_target(target, &batch, control())
        .unwrap_err()
        .into_diagnostic(operation);
    let executed = executor
        .execute_single_write_on_target(target, &batch, control(), Ok)
        .await
        .unwrap_err()
        .into_diagnostic(operation);
    assert_eq!(
        executed.code().as_str(),
        "projected_crud_batch_result_invalid"
    );
    assert_eq!(inspected, executed);
    assert!(state.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn single_inspection_keeps_transaction_kind_before_request_bytes() {
    use type_bridge_orm::{ProjectedCrudExecutor, QueryTarget};
    let operation = type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write;
    let installed = installed();
    let executor = ProjectedCrudExecutor::new(&installed);
    let batch = executor
        .single_controlled_write_batch(
            &type_id(TypeKind::Entity, "person"),
            ProjectedBatchOperation::Insert,
            ProjectedBatchRow::Create(person_create(&installed, "two-errors")),
            &control(),
        )
        .unwrap();
    let (database, state) = fixture(
        vec![],
        Version::new(3, 14, 0),
        true,
        CommitBehavior::Success,
    );
    let transaction = database.transaction_context(TxType::Read).await.unwrap();
    let target = QueryTarget::Transaction(&transaction);
    let invocation = || {
        ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits {
                bytes: batch.resource_measure().bytes() + 1,
                ..Default::default()
            },
            Default::default(),
        )
    };
    let inspected = executor
        .explain_single_write_on_target(target, &batch, invocation())
        .unwrap_err()
        .into_diagnostic(operation);
    let executed = executor
        .execute_single_write_on_target(target, &batch, invocation(), Ok)
        .await
        .unwrap_err()
        .into_diagnostic(operation);
    assert_eq!(inspected.code().as_str(), "transaction_type_mismatch");
    assert_eq!(inspected, executed);
    let target_error = executor
        .explain_single_write_on_target(target, &batch, control())
        .unwrap_err()
        .into_diagnostic(operation);
    assert_eq!(target_error.code().as_str(), "transaction_type_mismatch");
    let executed_target_error = executor
        .execute_single_write_on_target(target, &batch, control(), Ok)
        .await
        .unwrap_err()
        .into_diagnostic(operation);
    assert_eq!(target_error, executed_target_error);
    {
        let state = state.lock().unwrap();
        assert_eq!(state.opens, [TxType::Read]);
        assert!(state.calls.is_empty());
    }
    transaction.close().await.unwrap();
}

#[tokio::test]
async fn execution_diagnostic_matrix() {
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_orm::{
        ProjectedCrudExecutor, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, QueryTarget,
    };

    let installed = installed();
    let model = type_id(TypeKind::Entity, "person");
    let single = ProjectedCrudExecutor::new(&installed)
        .single_controlled_write_batch(
            &model,
            ProjectedBatchOperation::Insert,
            ProjectedBatchRow::Create(person_create(&installed, "matrix")),
            &control(),
        )
        .unwrap();
    for version in [Version::new(3, 11, 0), Version::new(3, 14, 0)] {
        for given in [false, true] {
            for kind in [TxType::Read, TxType::Schema, TxType::Write] {
                for low_budget in [false, true] {
                    if kind == TxType::Write && version == Version::new(3, 14, 0) && !low_budget {
                        continue;
                    }
                    let (database, state) = fixture(
                        vec![Response::Error("matrix refusal")],
                        version.clone(),
                        given,
                        CommitBehavior::Success,
                    );
                    let transaction = database.transaction_context(kind).await.unwrap();
                    let target = QueryTarget::Transaction(&transaction);
                    let limits = if low_budget {
                        QueryExecutionResourceLimits {
                            bytes: single.resource_measure().bytes() + 1,
                            statements: Some(1),
                            items: 1,
                            ..Default::default()
                        }
                    } else {
                        Default::default()
                    };
                    let single_result = ProjectedCrudExecutor::new(&installed)
                        .execute_single_write_on_target(
                            target,
                            &single,
                            ProjectedBatchInvocationControl::capture(limits, Default::default()),
                            Ok,
                        )
                        .await;
                    let error = single_result
                        .unwrap_err()
                        .into_diagnostic(SdkProviderOperation::Write);
                    let code = error.code().as_str();
                    let expected = if kind != TxType::Write {
                        "transaction_type_mismatch"
                    } else if version == Version::new(3, 11, 0) {
                        "projected_batch_transport_unsupported"
                    } else {
                        type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT.as_str()
                    };
                    assert_eq!(code, expected);
                    {
                        let state = state.lock().unwrap();
                        assert!(state.calls.is_empty());
                        assert_eq!(state.opens, [kind]);
                        println!(
                            "matrix single {version:?} {given} {kind:?} {low_budget}: {} queries={} opens={}",
                            code,
                            state.calls.len(),
                            state.opens.len() - 1,
                        );
                    }
                    transaction.close().await.unwrap();
                }
            }
            let (database, state) = fixture(
                vec![Response::Error("matrix refusal")],
                version.clone(),
                given,
                CommitBehavior::Success,
            );
            let transaction = database.transaction_context(TxType::Schema).await.unwrap();
            let error = ProjectedManagerFilterExecutor::new(&installed)
                .compatibility_all_on_target(
                    QueryTarget::Transaction(&transaction),
                    &model,
                    &[],
                    ProjectedManagerFilterInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .await
                .unwrap_err()
                .into_diagnostic(SdkProviderOperation::Read);
            {
                let state = state.lock().unwrap();
                assert_eq!(error.code().as_str(), "transaction_state_invalid");
                assert!(state.calls.is_empty());
                assert_eq!(state.opens, [TxType::Schema]);
                println!(
                    "matrix keyword {version:?} {given} Schema: {} queries={} opens={}",
                    error.code().as_str(),
                    state.calls.len(),
                    state.opens.len() - 1,
                );
            }
            transaction.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn execution_diagnostic_matrix_additional_paths() {
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_orm::{
        ProjectedManagerFilter, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    let installed = installed();
    let model = type_id(TypeKind::Entity, "person");
    let filter = ProjectedManagerFilter::try_new(&installed, model.clone()).unwrap();
    for version in [
        None,
        Some(Version::new(3, 11, 0)),
        Some(Version::new(3, 14, 0)),
    ] {
        for given in [false, true] {
            for kind in [
                None,
                Some(TxType::Read),
                Some(TxType::Schema),
                Some(TxType::Write),
            ] {
                for case in [
                    "batch-empty",
                    "batch-bytes",
                    "filter-delete-bytes",
                    "filter-update-bytes",
                    "keyword-bytes",
                ] {
                    let state = Arc::new(Mutex::new(State::default()));
                    let database = Database::with_backend(
                        Box::new(RecordingBackend {
                            state: Arc::clone(&state),
                            version: version.clone(),
                            given,
                            commit: CommitBehavior::Success,
                        }),
                        "diagnostic-matrix",
                    );
                    let transaction = match kind {
                        Some(kind) => Some(database.transaction_context(kind).await.unwrap()),
                        None => None,
                    };
                    let target = transaction
                        .as_ref()
                        .map_or(QueryTarget::Database(&database), QueryTarget::Transaction);
                    let limits = QueryExecutionResourceLimits {
                        bytes: 1,
                        ..Default::default()
                    };
                    let filter_control = || {
                        ProjectedManagerFilterInvocationControl::capture(limits, Default::default())
                    };
                    let manager = ProjectedManagerFilterExecutor::new(&installed);
                    let result = match case {
                        "batch-empty" | "batch-bytes" => {
                            let rows = if case == "batch-empty" {
                                vec![]
                            } else {
                                vec![ProjectedBatchRow::Create(person_create(
                                    &installed, "matrix",
                                ))]
                            };
                            let batch = ProjectedBatch::try_new(
                                &installed,
                                model.clone(),
                                ProjectedBatchOperation::Insert,
                                rows,
                            )
                            .unwrap();
                            ProjectedBatchExecutor::new(&installed)
                                .execute_on_target_mapped(
                                    target,
                                    &batch,
                                    ProjectedBatchInvocationControl::capture(
                                        limits,
                                        Default::default(),
                                    ),
                                    (),
                                    |_| Ok(()),
                                )
                                .await
                        }
                        "filter-delete-bytes" => {
                            manager
                                .delete_on_target(target, &filter, filter_control())
                                .await
                        }
                        "filter-update-bytes" => manager
                            .update_on_target(
                                target,
                                &filter,
                                person_create(&installed, "matrix"),
                                filter_control(),
                            )
                            .await
                            .map(|_| ()),
                        "keyword-bytes" => manager
                            .compatibility_all_on_target(target, &model, &[], filter_control())
                            .await
                            .map(|_| ()),
                        _ => unreachable!(),
                    };
                    let error = result
                        .err()
                        .map(|error| error.into_diagnostic(SdkProviderOperation::Write));
                    let expected = match case {
                        "batch-empty" => "ok",
                        _ => {
                            type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT.as_str()
                        }
                    };
                    assert_eq!(
                        error.as_ref().map_or("ok", |error| error.code().as_str()),
                        expected
                    );
                    {
                        let state = state.lock().unwrap();
                        println!(
                            "matrix {case} {version:?} {given} {kind:?}: {} queries={} opens={}",
                            error.as_ref().map_or("ok", |error| error.code().as_str()),
                            state.calls.len(),
                            state.opens.len() - usize::from(kind.is_some()),
                        );
                        assert!(state.calls.is_empty());
                        assert_eq!(state.opens.len(), usize::from(kind.is_some()));
                    }
                    if let Some(transaction) = transaction {
                        transaction.close().await.unwrap();
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn execution_diagnostic_matrix_native_budgets() {
    let mut actual = Vec::new();
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_orm::{
        ProjectedCrudExecutor, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    let installed = installed_for_manager_reads();
    let model = type_id(TypeKind::Entity, "person");
    let filter = ProjectedManagerFilter::try_new(&installed, model.clone()).unwrap();
    let crud = ProjectedCrudExecutor::new(&installed);
    let manager = ProjectedManagerFilterExecutor::new(&installed);
    let cases = [
        "inline-insert",
        "inline-update",
        "inline-delete",
        "batch-insert",
        "batch-update",
        "batch-delete",
        "returning-delete",
        "filter-update",
        "filter-delete",
        "typed-all",
        "keyword-all",
    ];
    for case in cases {
        let replacement = || person_create(&installed, "budget-key");
        let (operation, row) = match case {
            "inline-update" | "batch-update" => (
                ProjectedBatchOperation::Update,
                ProjectedBatchRow::Update {
                    iid: "0x10".into(),
                    replacement: replacement(),
                },
            ),
            "inline-delete" | "batch-delete" | "returning-delete" => (
                ProjectedBatchOperation::Delete,
                ProjectedBatchRow::Delete { iid: "0x10".into() },
            ),
            _ => (
                ProjectedBatchOperation::Insert,
                ProjectedBatchRow::Create(replacement()),
            ),
        };
        let batch = if matches!(case, "inline-insert" | "inline-update") {
            crud.single_controlled_write_batch(&model, operation, row, &control())
                .unwrap()
        } else {
            ProjectedBatch::try_new(&installed, model.clone(), operation, vec![row]).unwrap()
        };
        let executor = if case == "returning-delete" {
            ProjectedBatchExecutor::new(&installed).returning_deleted()
        } else {
            ProjectedBatchExecutor::new(&installed)
        };
        for (label, limits) in [
            (
                "statement",
                QueryExecutionResourceLimits {
                    statements: Some(0),
                    ..Default::default()
                },
            ),
            (
                "request-byte",
                QueryExecutionResourceLimits {
                    bytes: batch.resource_measure().bytes() + 1,
                    ..Default::default()
                },
            ),
            (
                "reply-byte",
                QueryExecutionResourceLimits {
                    bytes: 16_384,
                    ..Default::default()
                },
            ),
            (
                "reply-item",
                QueryExecutionResourceLimits {
                    items: 1,
                    ..Default::default()
                },
            ),
        ] {
            for (version, kind, given) in [
                (Some(Version::new(3, 14, 0)), None, true),
                (Some(Version::new(3, 14, 0)), Some(TxType::Read), true),
                (Some(Version::new(3, 14, 0)), Some(TxType::Schema), false),
                (Some(Version::new(3, 11, 0)), Some(TxType::Write), true),
                (None, Some(TxType::Write), false),
            ] {
                let key = if label == "reply-byte" {
                    "b".repeat(32_768)
                } else {
                    "budget-key".into()
                };
                let documents = vec![
                    person_document(0, "0x10", &key),
                    person_document(1, "0x11", &key),
                ];
                let mut responses = VecDeque::new();
                for _ in 0..8 {
                    responses.push_back(Response::Documents(documents.clone()));
                }
                let state = Arc::new(Mutex::new(State {
                    responses,
                    allow_materializing: true,
                    ..Default::default()
                }));
                let database = Database::with_backend(
                    Box::new(RecordingBackend {
                        state: Arc::clone(&state),
                        version: version.clone(),
                        given,
                        commit: CommitBehavior::Success,
                    }),
                    "budget-matrix",
                );
                let transaction = match kind {
                    Some(kind) => Some(database.transaction_context(kind).await.unwrap()),
                    None => None,
                };
                let target = transaction
                    .as_ref()
                    .map_or(QueryTarget::Database(&database), QueryTarget::Transaction);
                let batch_control =
                    || ProjectedBatchInvocationControl::capture(limits, Default::default());
                let filter_control =
                    || ProjectedManagerFilterInvocationControl::capture(limits, Default::default());
                let result = match case {
                    "inline-insert" | "inline-update" => crud
                        .execute_single_write_on_target(target, &batch, batch_control(), Ok)
                        .await
                        .map(|_| ()),
                    "inline-delete" => match transaction.as_ref() {
                        Some(transaction) => {
                            crud.delete_entity_by_iid_in_transaction_controlled_with_control(
                                transaction,
                                &model,
                                "0x10",
                                batch_control(),
                            )
                            .await
                        }
                        None => {
                            crud.delete_entity_by_iid_controlled_with_control(
                                &database,
                                &model,
                                "0x10",
                                batch_control(),
                            )
                            .await
                        }
                    }
                    .map_err(Into::into),
                    "batch-insert" | "batch-update" | "batch-delete" | "returning-delete" => {
                        executor
                            .execute_on_target_mapped(target, &batch, batch_control(), (), |_| {
                                Ok(())
                            })
                            .await
                    }
                    "filter-update" => manager
                        .update_on_target(target, &filter, replacement(), filter_control())
                        .await
                        .map(|_| ()),
                    "filter-delete" => {
                        manager
                            .delete_on_target(target, &filter, filter_control())
                            .await
                    }
                    "typed-all" => manager
                        .all_on_target(target, &filter, filter_control())
                        .await
                        .map(|_| ()),
                    "keyword-all" => manager
                        .compatibility_all_on_target(target, &model, &[], filter_control())
                        .await
                        .map(|_| ()),
                    _ => unreachable!(),
                };
                let operation = if matches!(case, "typed-all" | "keyword-all") {
                    SdkProviderOperation::Read
                } else {
                    SdkProviderOperation::Write
                };
                let error = result.err().map(|error| error.into_diagnostic(operation));
                {
                    let state = state.lock().unwrap();
                    let version = version.map_or_else(|| "none".to_owned(), |v| v.to_string());
                    let row = format!(
                        "matrix native {case} {label} {version} {kind:?} {given}: {} queries={} opens={}",
                        error.as_ref().map_or("ok", |error| error.code().as_str()),
                        state.calls.len(),
                        state.opens.len() - usize::from(kind.is_some()),
                    );
                    println!("{row}");
                    actual.push(row);
                }
                if let Some(transaction) = transaction {
                    transaction.close().await.unwrap();
                }
            }
        }
    }
    // Recorded from execution at db17b0bc. Changing a row changes the recorded
    // execution contract and requires review. To regenerate, port this test and
    // its recording fixture into a clean db17b0bc checkout, then run there from
    // type-bridge-core (capture stdout even if comparing with an older snapshot):
    // cargo test -p type-bridge-orm --test projected_batch_executor execution_diagnostic_matrix_native_budgets -- --nocapture | grep '^matrix native '
    // Use only baseline output. These native rows reflect fixture answers:
    // owned inline insert/update and filter-update reply-item: migration_assertion_result_value_malformed;
    // inline-delete reply-byte: projected_crud_batch_result_invalid;
    // batch-delete reply-byte: projected_batch_ordinal_invalid.
    // A matched delete answers one server-counted row since 12.2, so the
    // inline/filter-delete reply-item and filter-delete request-byte rows
    // follow that one row rather than the fixture's streamed rows.
    assert_eq!(
        actual.join("\n") + "\n",
        include_str!("support/execution_diagnostic_native_budgets.txt")
    );
}

fn expected_call_limit(code: ErrorCode, actual: u64, maximum: u64) -> SdkExecutionDiagnostic {
    let (dimension, message) = match code {
        ErrorCode::REQUEST_BYTE_LIMIT | ErrorCode::RESPONSE_BYTE_LIMIT => (
            "bytes",
            "Projected batch cumulative bytes exceed the captured ceiling",
        ),
        ErrorCode::STATEMENT_COUNT_LIMIT => (
            "statements",
            "Raise the provider statement count ceiling to admit this batch",
        ),
        ErrorCode::PROCESSED_ITEM_LIMIT => (
            "items",
            "Projected batch cumulative provider answers exceed the item ceiling",
        ),
        _ => unreachable!(),
    };
    let (actual_name, maximum_name, detail): (_, _, fn(u64) -> SdkDiagnosticDetailValue) =
        if dimension == "bytes" {
            ("actual", "maximum", SdkDiagnosticDetailValue::ByteCount)
        } else {
            ("actual", "maximum", SdkDiagnosticDetailValue::Count)
        };
    SdkExecutionDiagnostic::new(code, SdkDiagnosticMessage::new(message).unwrap())
        .try_at(SdkDiagnosticPathSegment::Argument(
            SdkDiagnosticName::new("limits").unwrap(),
        ))
        .unwrap()
        .try_at(SdkDiagnosticPathSegment::Argument(
            SdkDiagnosticName::new(dimension).unwrap(),
        ))
        .unwrap()
        .try_with_detail(
            SdkDiagnosticName::new("scope").unwrap(),
            SdkDiagnosticDetailValue::QueryIdentity(
                type_bridge_contract::sdk_diagnostic::SdkQueryDiagnosticIdentity::new(
                    "batch_execution",
                )
                .unwrap(),
            ),
        )
        .unwrap()
        .try_with_detail(SdkDiagnosticName::new(actual_name).unwrap(), detail(actual))
        .unwrap()
        .try_with_detail(
            SdkDiagnosticName::new(maximum_name).unwrap(),
            detail(maximum),
        )
        .unwrap()
}

fn expected_meter_limit(code: ErrorCode, actual: u64, maximum: u64) -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::from_code(code)
        .try_at(SdkDiagnosticPathSegment::Query(
            SdkQueryDiagnosticPathKind::ProviderEvidence,
        ))
        .unwrap()
        .try_at(SdkDiagnosticPathSegment::Type(type_id(
            TypeKind::Entity,
            "person",
        )))
        .unwrap()
        .try_with_detail(
            SdkDiagnosticName::new("scope").unwrap(),
            SdkDiagnosticDetailValue::QueryIdentity(
                type_bridge_contract::sdk_diagnostic::SdkQueryDiagnosticIdentity::new(
                    "answer_stream",
                )
                .unwrap(),
            ),
        )
        .unwrap()
        .try_with_detail(
            SdkDiagnosticName::new("actual").unwrap(),
            type_bridge_contract::execution_limits::measurement_value(code.as_str(), actual)
                .unwrap(),
        )
        .unwrap()
        .try_with_detail(
            SdkDiagnosticName::new("maximum").unwrap(),
            type_bridge_contract::execution_limits::measurement_value(code.as_str(), maximum)
                .unwrap(),
        )
        .unwrap()
}

#[tokio::test]
async fn batch_ledger_refuses_backend_stats_above_dispatched_limits() {
    let installed = installed();
    let batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Insert,
        vec![ProjectedBatchRow::Create(person_create(&installed, "key"))],
    )
    .unwrap();
    let limits = QueryExecutionResourceLimits::default();
    for (stats, code, maximum) in [
        (
            BoundedAnswerStats {
                response_bytes: u64::MAX,
                ..Default::default()
            },
            type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT,
            limits.bytes,
        ),
        (
            BoundedAnswerStats {
                processed_items: u64::MAX,
                ..Default::default()
            },
            type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT,
            limits.items,
        ),
    ] {
        let (db, state) = fixture(
            vec![Response::ReportedStats(stats)],
            Version::new(3, 14, 0),
            true,
            CommitBehavior::Success,
        );
        let err = ProjectedBatchExecutor::new(&installed)
            .execute(&db, &batch, control())
            .await
            .unwrap_err();
        assert_eq!(err, expected_call_limit(code, u64::MAX, maximum));
        assert_owned_atomic_failure(&state, 1);
    }
}

#[tokio::test]
async fn conditional_batch_proof_request_and_reply_exact_byte_boundaries() {
    let installed = installed();
    let batch = ProjectedBatch::try_new(
        &installed,
        type_id(TypeKind::Entity, "person"),
        ProjectedBatchOperation::Update,
        (0..2)
            .map(|i| ProjectedBatchRow::Update {
                iid: format!("0x1{i}"),
                replacement: person_create(&installed, &format!("key-{i}")),
            })
            .collect(),
    )
    .unwrap();
    let executor = ProjectedBatchExecutor::new(&installed);
    // A large returned attribute places the proof boundary beyond the independent
    // allocation floor. Only the second update misses and requires a proof.
    let provider = || {
        let mut returned = person_document(0, "0x10", "key-0");
        returned["attributes"]["tag"] = json!([{"value":"x".repeat(32768)}]);
        fixture(
            vec![
                Response::Documents(vec![returned]),
                Response::Documents(vec![json!({"ordinal":1})]),
            ],
            Version::new(3, 14, 0),
            true,
            CommitBehavior::Success,
        )
    };
    let invocation = |bytes| {
        ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits {
                bytes,
                ..Default::default()
            },
            Default::default(),
        )
    };
    let (db, state) = provider();
    let ceiling = QueryExecutionResourceLimits::default().bytes;
    executor
        .execute(&db, &batch, invocation(ceiling))
        .await
        .unwrap();
    let (request_end, reply_bytes) = {
        let state = state.lock().unwrap();
        assert_eq!(state.calls.len(), 2);
        let proof = native_batch::FixtureSource::new(&state.calls[1].0).item(json!({"ordinal":1}));
        let type_bridge_orm::session::backend::AnswerItem::Row(row) = proof else {
            panic!("proof row")
        };
        (
            ceiling - state.dispatched_limits[1].1,
            serde_json::to_vec(&row).unwrap().len() as u64,
        )
    };
    for bytes in [
        request_end - 1,
        request_end,
        request_end + 1,
        request_end + reply_bytes - 1,
        request_end + reply_bytes,
        request_end + reply_bytes + 1,
    ] {
        let (db, state) = provider();
        let result = executor.execute(&db, &batch, invocation(bytes)).await;
        let state = state.lock().unwrap();
        if bytes < request_end {
            assert_eq!(
                result.unwrap_err(),
                expected_call_limit(
                    type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT,
                    request_end,
                    bytes
                )
            );
            assert_eq!(state.calls.len(), 1);
        } else if bytes < request_end + reply_bytes {
            assert_eq!(
                result.unwrap_err(),
                expected_meter_limit(
                    type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT,
                    reply_bytes,
                    bytes - request_end
                )
            );
            assert_eq!(state.calls.len(), 2);
        } else {
            result.unwrap();
            assert_eq!(state.calls.len(), 2);
        }
        assert_eq!(
            state.rollbacks,
            usize::from(bytes < request_end + reply_bytes)
        );
    }
}

#[tokio::test]
async fn conditional_key_proofs_charge_the_actual_chunk_count() {
    let installed = installed();
    let model = type_id(TypeKind::Entity, "person");
    let batch = ProjectedBatch::try_new(
        &installed,
        model,
        ProjectedBatchOperation::Update,
        (0..65)
            .map(|ordinal| ProjectedBatchRow::Update {
                iid: format!("0x{:04x}", ordinal + 16),
                replacement: person_create(&installed, &format!("key-{ordinal}")),
            })
            .collect(),
    )
    .unwrap();
    let documents = |start, end| {
        (start..end)
            .map(|ordinal| {
                person_document(
                    ordinal,
                    &format!("0x{:04x}", ordinal + 16),
                    &format!("key-{ordinal}"),
                )
            })
            .collect()
    };
    let (db, state) = fixture(
        vec![
            Response::Documents(documents(0, 64)),
            Response::Documents(documents(64, 65)),
        ],
        Version::new(3, 14, 0),
        true,
        CommitBehavior::Success,
    );
    let body_only = QueryExecutionResourceLimits {
        statements: Some(2),
        ..Default::default()
    };
    ProjectedBatchExecutor::new(&installed)
        .execute(
            &db,
            &batch,
            ProjectedBatchInvocationControl::capture(body_only, Default::default()),
        )
        .await
        .unwrap();
    assert_eq!(state.lock().unwrap().calls.len(), 2);

    for (statements, borrowed) in [(3, false), (3, true), (4, false), (5, false)] {
        let invocation = || {
            ProjectedBatchInvocationControl::capture(
                QueryExecutionResourceLimits {
                    statements: Some(statements),
                    ..Default::default()
                },
                Default::default(),
            )
        };
        let (db, state) = fixture(
            vec![
                Response::Documents(vec![]),
                Response::Documents(vec![]),
                Response::Documents((0..64).map(|ordinal| json!({"ordinal":ordinal})).collect()),
                Response::Documents(vec![json!({"ordinal":64})]),
            ],
            Version::new(3, 14, 0),
            true,
            CommitBehavior::Success,
        );
        let executor = ProjectedBatchExecutor::new(&installed);
        let explanation = executor
            .explain_on_target(
                type_bridge_orm::QueryTarget::Database(&db),
                &batch,
                invocation(),
            )
            .unwrap();
        assert_eq!(
            serde_json::to_value(explanation)
                .unwrap()
                .get("possible_statement_limit_refusal")
                .is_some(),
            statements < 4
        );
        let tx = if borrowed {
            Some(db.transaction_context(TxType::Write).await.unwrap())
        } else {
            None
        };
        let result = if let Some(tx) = &tx {
            executor
                .execute_in_transaction(tx, &batch, invocation())
                .await
        } else {
            executor.execute(&db, &batch, invocation()).await
        };
        if statements < 4 {
            let err = result.unwrap_err();
            assert_eq!(
                err,
                expected_call_limit(
                    type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
                    4,
                    statements as u64
                )
            );
            assert_eq!(state.lock().unwrap().calls.len(), 2);
            if let Some(tx) = tx {
                assert_eq!(tx.rollback_only_cause().await, Some(err));
                tx.rollback().await.unwrap();
            } else {
                assert_eq!(state.lock().unwrap().rollbacks, 1);
            }
        } else {
            result.unwrap();
            let state = state.lock().unwrap();
            assert_eq!(state.calls.len(), 4);
            let [(first_items, first_bytes), (last_items, last_bytes)] =
                state.dispatched_limits[2..]
            else {
                panic!("two proof reads")
            };
            assert_eq!(last_items, first_items - 64);
            assert!(last_bytes < first_bytes - state.calls[3].0.len() as u64);
        }
    }
    // The final proof has only one item left. A second provider row must
    // hit the cumulative limit before ordinal validation.
    let (db, state) = fixture(
        vec![
            Response::Documents(vec![]),
            Response::Documents(vec![]),
            Response::Documents((0..64).map(|ordinal| json!({"ordinal":ordinal})).collect()),
            Response::Documents(vec![json!({"ordinal":64}), json!({"ordinal":64})]),
        ],
        Version::new(3, 14, 0),
        true,
        CommitBehavior::Success,
    );
    let limits = QueryExecutionResourceLimits {
        items: 65,
        ..Default::default()
    };
    let result = ProjectedBatchExecutor::new(&installed)
        .execute(
            &db,
            &batch,
            ProjectedBatchInvocationControl::capture(limits, Default::default()),
        )
        .await;
    assert_eq!(
        result.unwrap_err(),
        expected_meter_limit(
            type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT,
            2,
            1
        )
    );
    let state = state.lock().unwrap();
    assert_eq!(state.calls.len(), 4);
    assert_eq!(state.rollbacks, 1);
}

#[tokio::test]
async fn conditional_inline_and_filtered_key_reads_add_to_the_write() {
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_orm::{
        ProjectedCrudExecutor, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
        ProjectedManagerFilterInvocationControl, QueryTarget,
    };
    let installed = installed_for_manager_reads();
    let model = type_id(TypeKind::Entity, "person");
    let filter = ProjectedManagerFilter::try_new(&installed, model.clone()).unwrap();
    let crud = ProjectedCrudExecutor::new(&installed);
    let manager = ProjectedManagerFilterExecutor::new(&installed);
    for filtered in [false, true] {
        for (statements, matched, borrowed) in [
            (1, false, false),
            (1, false, true),
            (2, false, false),
            (1, true, false),
        ] {
            let doc = json!({"_iid":"0x10","_type":"person","attributes":{"identifier":"key"}});
            let (db, state) = fixture(
                vec![
                    Response::Documents(if matched { vec![doc] } else { vec![] }),
                    Response::Rows(vec![]),
                ],
                Version::new(3, 14, 0),
                true,
                CommitBehavior::Success,
            );
            state.lock().unwrap().allow_materializing = true;
            let limits = QueryExecutionResourceLimits {
                statements: Some(statements),
                ..Default::default()
            };
            let tx = if borrowed {
                Some(db.transaction_context(TxType::Write).await.unwrap())
            } else {
                None
            };
            let target = tx
                .as_ref()
                .map_or(QueryTarget::Database(&db), QueryTarget::Transaction);
            let (inspected, result) = if filtered {
                let control =
                    || ProjectedManagerFilterInvocationControl::capture(limits, Default::default());
                (
                    manager.explain_update_on_target(
                        target,
                        &filter,
                        person_create(&installed, "key"),
                        control(),
                    ),
                    manager
                        .update_on_target(
                            target,
                            &filter,
                            person_create(&installed, "key"),
                            control(),
                        )
                        .await
                        .map(|_| ()),
                )
            } else {
                let control =
                    || ProjectedBatchInvocationControl::capture(limits, Default::default());
                let batch = crud
                    .single_controlled_write_batch(
                        &model,
                        ProjectedBatchOperation::Update,
                        ProjectedBatchRow::Update {
                            iid: "0x10".into(),
                            replacement: person_create(&installed, "key"),
                        },
                        &control(),
                    )
                    .unwrap();
                (
                    crud.explain_single_write_on_target(target, &batch, control()),
                    crud.execute_single_write_on_target(target, &batch, control(), Ok)
                        .await
                        .map(|_| ()),
                )
            };
            assert_eq!(
                serde_json::to_value(inspected.unwrap())
                    .unwrap()
                    .get("possible_statement_limit_refusal")
                    .is_some(),
                statements == 1
            );
            if !matched && statements == 1 {
                let error = result
                    .unwrap_err()
                    .into_diagnostic(SdkProviderOperation::Write);
                assert_eq!(
                    error,
                    expected_call_limit(
                        type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
                        2,
                        1
                    )
                );
                if let Some(tx) = tx {
                    assert_eq!(tx.rollback_only_cause().await, Some(error));
                    assert_eq!(
                        tx.commit_sdk().await.unwrap_err().code().as_str(),
                        "transaction_rollback_only"
                    );
                } else {
                    assert_eq!(state.lock().unwrap().rollbacks, 1);
                }
            } else {
                result.unwrap();
            }
            assert_eq!(
                state.lock().unwrap().calls.len(),
                if matched || statements == 1 { 1 } else { 2 }
            );
        }
    }
}
