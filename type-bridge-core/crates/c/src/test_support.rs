//! Schema packages, direct database fixtures and diagnostics for C ABI tests.

#[path = "../tests/support/purchase_package.rs"]
pub(crate) mod purchase_package;
pub(crate) mod query;

use crate::abi::TypeBridgeByteView;
use crate::abi::TypeBridgeStatus;
use crate::execution_diagnostic::TypeBridgeExecutionDiagnostics;
use crate::projected_model::TypeBridgeProjectedCreate;
use crate::projected_token::TypeBridgeProjectedTokenV1;
use crate::runtime::TypeBridgeDatabase;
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
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use type_bridge_contract::capability::{CapabilityId, CapabilitySet};
use type_bridge_contract::codec::to_canonical_json;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::projection::{
    BindingTarget, CSymbolPrefix, ProjectedTokenIdentity, ProjectedTokenKind, ProjectionConfig,
    TYPE_BRIDGE_PROJECTED_TOKEN_VERSION,
};
use type_bridge_contract::schema::{DocumentId, OwnsFactId, encode_declared_schema};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_core_lib::version::Version;
use type_bridge_orm::session::backend::{
    AnswerConsumer, AnswerControl, AnswerItem, BoundedAnswerLimits, BoundedAnswerReader,
    BoundedAnswerStats, BoxFuture, DriverBackend, GivenRowsSpec, QueryResult, TransactionOps,
};
use type_bridge_orm::{
    ClassifiedCommitError, CommitFailureCertainty, OrmError, ProjectedAttributeValue,
    ProjectedCreate, TxType,
};
use type_bridge_schema::{
    BUILTIN_SCHEMA_CAPABILITY_IDS, ManagedDeltaContext, SchemaDocumentSet, build_schema_authority,
    encode_schema_authority, normalize_documents, project, resolve,
};
use type_bridge_schema_codegen::CEmitter;

use crate::abi::{
    ABI_MAJOR, ABI_MINOR, TypeBridgeSchemaPackage, TypeBridgeSchemaPackageDescriptorV1,
};
use crate::execution_diagnostic::{
    TypeBridgeExecutionDiagnosticCategory, TypeBridgeExecutionDiagnosticViewV1,
    type_bridge_execution_diagnostics_close, type_bridge_execution_diagnostics_get_v1,
};
const SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  department: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
      department: { card: { min: 0, max: 1 } }
  organization:
    owns:
      identifier: { key: true }
relations:
  event: {}
  membership:
    relates:
      member: { card: 1 }
plays:
  person:
    membership: [member]
  event:
    membership: [member]
functions:
  identity-string:
    parameters:
      - { name: input, type: string }
    returns: { scalar: string }
    body: { typeql: "match let $output = $input; return first $output;" }
  person-identifier:
    parameters:
      - { name: person, type: person }
    returns: { scalar: string }
    body: { typeql: "match $person has identifier $identifier; return first $identifier;" }
"#;

pub(crate) const COMMIT_SUCCESS: u8 = 0;
pub(crate) const COMMIT_ABORTED: u8 = 1;
pub(crate) const COMMIT_UNKNOWN: u8 = 2;
pub(crate) const COMMIT_PANIC: u8 = 3;
/// A definite rejection whose redacted description carries a typed failure.
pub(crate) const COMMIT_CONFLICT: u8 = 4;
pub(crate) const COMMIT_CONFLICT_MESSAGE: &str =
    "[STC2] TypeDB commit rejected: exclusive lock conflict";

pub(crate) enum Response {
    Result(QueryResult),
    Error,
    Panic,
    Pending,
    Delayed(QueryResult),
}

pub(crate) struct FakeState {
    responses: Mutex<VecDeque<Response>>,
    opens: Mutex<Vec<TxType>>,
    queries: Mutex<Vec<String>>,
    pub(crate) commits: AtomicUsize,
    pub(crate) rollbacks: AtomicUsize,
    pub(crate) closes: AtomicUsize,
    pub(crate) drops: AtomicUsize,
    commit: AtomicU8,
}

impl FakeState {
    pub(crate) fn new(responses: Vec<Response>, commit: u8) -> Arc<Self> {
        Arc::new(Self {
            responses: Mutex::new(responses.into()),
            opens: Mutex::new(Vec::new()),
            queries: Mutex::new(Vec::new()),
            commits: AtomicUsize::new(0),
            rollbacks: AtomicUsize::new(0),
            closes: AtomicUsize::new(0),
            drops: AtomicUsize::new(0),
            commit: AtomicU8::new(commit),
        })
    }

    pub(crate) fn query_texts(&self) -> Vec<String> {
        self.queries.lock().unwrap().clone()
    }

    pub(crate) fn query_count(&self) -> usize {
        self.queries.lock().unwrap().len()
    }

    pub(crate) fn opened_transactions(&self) -> Vec<TxType> {
        self.opens.lock().unwrap().clone()
    }
}

pub(crate) struct FakeBackend {
    pub(crate) state: Arc<FakeState>,
}

impl DriverBackend for FakeBackend {
    fn match_capabilities(&self) -> type_bridge_orm::CapabilitySet {
        type_bridge_orm::CapabilitySet::all()
    }

    fn open_transaction(
        &self,
        _database: &str,
        tx_type: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        self.state.opens.lock().unwrap().push(tx_type);
        let state = Arc::clone(&self.state);
        Box::pin(async move { Ok(Box::new(FakeTransaction { state }) as Box<dyn TransactionOps>) })
    }

    fn is_open(&self) -> bool {
        true
    }

    fn server_version(&self) -> Option<Version> {
        Some(Version::new(3, 13, 6))
    }

    fn supports_given_rows(&self) -> bool {
        true
    }
}

struct FakeTransaction {
    state: Arc<FakeState>,
}

impl Drop for FakeTransaction {
    fn drop(&mut self) {
        self.state.drops.fetch_add(1, Ordering::AcqRel);
    }
}
impl TransactionOps for FakeTransaction {
    fn supports_given_rows(&self) -> bool {
        true
    }

    fn query(&mut self, _typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        panic!("entity CRUD must use canonical query execution")
    }

    fn query_canonical(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.state.queries.lock().unwrap().push(typeql.to_owned());
        let response = self
            .state
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("the C entity CRUD test issued an unexpected provider query");
        let source = typeql.to_owned();
        match response {
            Response::Result(value) => {
                Box::pin(async move { Ok(native_batch::result(&source, value)) })
            }
            Response::Error => Box::pin(async {
                Err(OrmError::QueryExecution(
                    "provider-secret-query-shape".to_owned(),
                ))
            }),
            Response::Panic => panic!("fake provider query panic"),
            Response::Pending => Box::pin(std::future::pending()),
            Response::Delayed(value) => Box::pin(async move {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                Ok(native_batch::result(&source, value))
            }),
        }
    }

    fn query_with_rows(
        &mut self,
        typeql: &str,
        _rows: GivenRowsSpec,
    ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.state.queries.lock().unwrap().push(typeql.to_owned());
        let response = self
            .state
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("the C entity CRUD test issued an unexpected provider query");
        let source = typeql.to_owned();
        match response {
            Response::Result(value) => {
                Box::pin(async move { Ok(native_batch::result(&source, value)) })
            }
            Response::Error => Box::pin(async {
                Err(OrmError::QueryExecution(
                    "provider-secret-query-shape".to_owned(),
                ))
            }),
            Response::Panic => panic!("fake provider query panic"),
            Response::Pending => Box::pin(std::future::pending()),
            Response::Delayed(value) => Box::pin(async move {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                Ok(native_batch::result(&source, value))
            }),
        }
    }

    // Mirror real_driver.rs:396-422 by polling the supplied deadline and cancellation while waiting for the provider.
    fn query_materialized_bounded<'a>(
        &'a mut self,
        text: &'a str,
        rows: Option<GivenRowsSpec>,
        limits: type_bridge_orm::session::backend::AnswerLimits,
        canonical: bool,
        statement_display: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryResult, OrmError>> {
        Box::pin(async move {
            let policy = limits.answer;
            let mut reader = BoundedAnswerReader::new(policy.clone());
            reader.check_before_read()?;
            if let Some(statement) = statement_display {
                tracing::trace!(target:"type_bridge.io",statement,"type_bridge.io.provider.statement");
            }
            let response = match rows {
                Some(rows) => self.query_with_rows(text, rows),
                None if canonical => self.query_canonical(text),
                None => self.query(text),
            };
            let deadline = async {
                if let Some(end) = policy.deadline {
                    tokio::time::sleep_until(end.into()).await;
                } else {
                    std::future::pending().await
                }
            };
            let result = tokio::select! {
                result=response=>result?,
                ()=policy.cancellation.cancelled()=>{reader.check_before_read()?; unreachable!()},
                ()=deadline=>{reader.check_before_read()?; unreachable!()},
            };
            reader.check_before_read()?;
            let mut accept = |_: AnswerItem| Ok(AnswerControl::Continue);
            match &result {
                QueryResult::Rows(rows) => {
                    for row in rows {
                        reader.accept(AnswerItem::Row(row.clone()), &mut accept)?;
                    }
                }
                QueryResult::Documents(rows) => {
                    for row in rows {
                        reader.accept(AnswerItem::Document(row.clone()), &mut accept)?;
                    }
                }
                QueryResult::Ok => {}
            }
            Ok(result)
        })
    }

    fn query_bounded<'a>(
        &'a mut self,
        typeql: &'a str,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
        Box::pin(async move {
            let mut reader = BoundedAnswerReader::new(limits);
            reader.check_before_read()?;
            let items = match self.query_canonical(typeql).await? {
                QueryResult::Ok => Vec::new(),
                QueryResult::Rows(rows) => rows.into_iter().map(AnswerItem::Row).collect(),
                QueryResult::Documents(documents) => {
                    documents.into_iter().map(AnswerItem::Document).collect()
                }
            };
            for item in items {
                if reader.accept(item, consumer)? == AnswerControl::Stop {
                    break;
                }
            }
            Ok(reader.stats())
        })
    }

    fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { panic!("entity CRUD must use classified commit") })
    }

    fn commit_classified(&mut self) -> BoxFuture<'_, Result<(), ClassifiedCommitError>> {
        self.state.commits.fetch_add(1, Ordering::AcqRel);
        let behavior = self.state.commit.load(Ordering::Acquire);
        Box::pin(async move {
            match behavior {
                COMMIT_SUCCESS => Ok(()),
                COMMIT_ABORTED => Err(ClassifiedCommitError::Driver {
                    certainty: CommitFailureCertainty::DefinitelyAborted,
                    message: "provider-secret-aborted".to_owned(),
                }),
                COMMIT_UNKNOWN => Err(ClassifiedCommitError::Driver {
                    certainty: CommitFailureCertainty::Unknown,
                    message: "provider-secret-unknown".to_owned(),
                }),
                COMMIT_PANIC => panic!("fake provider commit panic"),
                COMMIT_CONFLICT => Err(ClassifiedCommitError::Driver {
                    certainty: CommitFailureCertainty::DefinitelyAborted,
                    message: COMMIT_CONFLICT_MESSAGE.to_owned(),
                }),
                value => panic!("unknown fake commit behavior {value}"),
            }
        })
    }

    fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.rollbacks.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.state.closes.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }
}

struct PackageEvidence {
    authority: Vec<u8>,
    declared: Vec<u8>,
    projection: Vec<u8>,
    semantic: Vec<u8>,
    binding: Vec<u8>,
    scope: Vec<u8>,
    profile: Vec<u8>,
}

impl PackageEvidence {
    fn descriptor(&self) -> TypeBridgeSchemaPackageDescriptorV1 {
        TypeBridgeSchemaPackageDescriptorV1 {
            struct_size: size_of::<TypeBridgeSchemaPackageDescriptorV1>() as u32,
            abi_major: ABI_MAJOR,
            abi_minor: ABI_MINOR,
            schema_authority_json: byte_view(&self.authority),
            declared_schema_json: byte_view(&self.declared),
            runtime_projection_json: byte_view(&self.projection),
            semantic_fingerprint_json: byte_view(&self.semantic),
            binding_fingerprint_json: byte_view(&self.binding),
            managed_scope: byte_view(&self.scope),
            semantic_profile: byte_view(&self.profile),
            reserved: [0; 4],
        }
    }
}

pub(crate) fn byte_view(value: &[u8]) -> TypeBridgeByteView {
    TypeBridgeByteView {
        data: value.as_ptr(),
        length: value.len(),
    }
}

pub(crate) fn package(prefix: &str) -> TypeBridgeSchemaPackage {
    package_from_source(prefix, SCHEMA)
}

pub(crate) fn ordered_package(prefix: &str) -> TypeBridgeSchemaPackage {
    let source = SCHEMA.replace(
        "department: { card: { min: 0, max: 1 } }",
        "department:\n        card: { min: 0, max: 3 }\n        ordered: true",
    );
    assert_ne!(source, SCHEMA);
    package_from_source(prefix, &source)
}

pub(crate) fn package_from_source(prefix: &str, source: &str) -> TypeBridgeSchemaPackage {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("entity-crud.yaml").unwrap(), source)]).unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
    let resolved = resolve(&declared, &profile).unwrap();
    let available: CapabilitySet = BUILTIN_SCHEMA_CAPABILITY_IDS
        .iter()
        .map(|value| CapabilityId::new(*value).unwrap())
        .collect();
    let scope = ManagedScopeId::new(format!("c-entity-crud-{prefix}")).unwrap();
    let context = ManagedDeltaContext::new(scope.clone(), profile.clone(), available);
    let authority =
        build_schema_authority(&declared, declared.required_capabilities(), &context).unwrap();
    let emitter = CEmitter::new();
    let handlers = emitter.generator_handlers_for(&resolved);
    let resources = emitter.code_resources_for(&resolved).unwrap();
    let projection = project(
        &resolved,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new(prefix).unwrap()),
        &handlers,
        &resources,
    )
    .unwrap();
    let evidence = PackageEvidence {
        authority: encode_schema_authority(&authority),
        declared: encode_declared_schema(&declared).unwrap(),
        projection: to_canonical_json(&projection).unwrap(),
        semantic: to_canonical_json(projection.semantic_fingerprint()).unwrap(),
        binding: to_canonical_json(projection.projection_fingerprint()).unwrap(),
        scope: scope.as_str().as_bytes().to_vec(),
        profile: profile.as_str().as_bytes().to_vec(),
    };
    crate::schema_package::open(evidence.descriptor()).unwrap()
}

pub(crate) fn model_token(
    package: &TypeBridgeSchemaPackage,
    type_id: TypeId,
) -> TypeBridgeProjectedTokenV1 {
    let identity = ProjectedTokenIdentity::Model(type_id);
    let ordinal = package
        .state
        ._projection
        .projected_token_ordinal(&identity)
        .unwrap();
    TypeBridgeProjectedTokenV1 {
        struct_size: size_of::<TypeBridgeProjectedTokenV1>() as u32,
        version: TYPE_BRIDGE_PROJECTED_TOKEN_VERSION,
        kind: ProjectedTokenKind::Model.as_u32(),
        ordinal,
        projection_digest: package
            .state
            ._projection
            .projection_fingerprint()
            .as_fingerprint()
            .digest()
            .bytes(),
        reserved: [0; 4],
    }
}

pub(crate) fn person_create(package: &TypeBridgeSchemaPackage) -> Box<TypeBridgeProjectedCreate> {
    entity_create(package, "person")
}

pub(crate) fn entity_create(
    package: &TypeBridgeSchemaPackage,
    entity: &str,
) -> Box<TypeBridgeProjectedCreate> {
    let person = TypeId::new(TypeKind::Entity, entity).unwrap();
    let attribute = TypeId::new(TypeKind::Attribute, "identifier").unwrap();
    let field = OwnsFactId::new(person.clone(), AttributeId::new("identifier").unwrap()).unwrap();
    let value = ProjectedAttributeValue::try_new(
        &package.state.installed_projection,
        attribute,
        CanonicalValue::String(CanonicalString::new("ada").unwrap()),
    )
    .unwrap();
    let value = ProjectedCreate::try_new(
        &package.state.installed_projection,
        person,
        vec![(field, vec![value])],
        vec![],
    )
    .unwrap();
    Box::new(TypeBridgeProjectedCreate {
        package: Arc::clone(&package.state),
        value,
    })
}

pub(crate) fn person_document(iid: &str) -> serde_json::Value {
    serde_json::json!({
        "_iid": iid,
        "_type": "person",
        "attributes": {"identifier": "ada"}
    })
}

pub(crate) fn documents(values: Vec<serde_json::Value>) -> Response {
    Response::Result(QueryResult::Documents(values))
}

pub(crate) struct Fixture {
    pub(crate) database: Box<TypeBridgeDatabase>,
    pub(crate) package: TypeBridgeSchemaPackage,
    pub(crate) token: TypeBridgeProjectedTokenV1,
    pub(crate) create: Box<TypeBridgeProjectedCreate>,
    pub(crate) state: Arc<FakeState>,
}

pub(crate) fn fixture(responses: Vec<Response>, commit: u8) -> Fixture {
    fixture_with_answer_ceiling(responses, commit, None)
}

pub(crate) fn fixture_with_answer_ceiling(
    responses: Vec<Response>,
    commit: u8,
    answer_ceiling: Option<type_bridge_orm::QueryExecutionResourceLimits>,
) -> Fixture {
    fixture_on_package(package("entitycrud"), responses, commit, answer_ceiling)
}

/// A fixture over the schema `source`, which declares the `person`
/// entity with its `identifier` key.
pub(crate) fn fixture_from_source(source: &str, responses: Vec<Response>, commit: u8) -> Fixture {
    fixture_on_package(
        package_from_source("entitycrudsource", source),
        responses,
        commit,
        None,
    )
}

fn fixture_on_package(
    package: TypeBridgeSchemaPackage,
    responses: Vec<Response>,
    commit: u8,
    answer_ceiling: Option<type_bridge_orm::QueryExecutionResourceLimits>,
) -> Fixture {
    let token = model_token(&package, TypeId::new(TypeKind::Entity, "person").unwrap());
    let create = person_create(&package);
    let state = FakeState::new(responses, commit);
    let database = crate::runtime::test_orm_database(
        Box::new(FakeBackend {
            state: Arc::clone(&state),
        }),
        "sdk",
        answer_ceiling,
    );
    let database = Box::new(TypeBridgeDatabase::from_test_database(
        Arc::clone(&package.state),
        database,
    ));
    Fixture {
        database,
        package,
        token,
        create,
        state,
    }
}

fn copied(view: TypeBridgeByteView) -> Vec<u8> {
    if view.length == 0 {
        return Vec::new();
    }
    // SAFETY: diagnostic views remain borrowed from a live handle in every caller.
    unsafe { std::slice::from_raw_parts(view.data, view.length) }.to_vec()
}

pub(crate) fn diagnostic(
    diagnostics: *mut TypeBridgeExecutionDiagnostics,
) -> (TypeBridgeExecutionDiagnosticCategory, String, String) {
    assert!(!diagnostics.is_null());
    let mut view = TypeBridgeExecutionDiagnosticViewV1 {
        struct_size: 0,
        version: 0,
        category: TypeBridgeExecutionDiagnosticCategory::Internal,
        reserved0: 0,
        code: TypeBridgeByteView {
            data: ptr::null(),
            length: 0,
        },
        message: TypeBridgeByteView {
            data: ptr::null(),
            length: 0,
        },
        path_count: 0,
        detail_count: 0,
        reserved: [0; 4],
    };
    assert_eq!(
        // SAFETY: both pointers are valid for the duration of the borrow.
        unsafe { type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &mut view) },
        TypeBridgeStatus::Ok
    );
    (
        view.category,
        String::from_utf8(copied(view.code)).unwrap(),
        String::from_utf8(copied(view.message)).unwrap(),
    )
}

pub(crate) fn close_diagnostics(diagnostics: &mut *mut TypeBridgeExecutionDiagnostics) {
    assert_eq!(
        // SAFETY: the slot owns either null or one diagnostics handle.
        unsafe { type_bridge_execution_diagnostics_close(diagnostics) },
        TypeBridgeStatus::Ok
    );
    assert!(diagnostics.is_null());
}

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
))]
pub(crate) fn open_plan(
    package: &TypeBridgeSchemaPackage,
) -> *mut crate::plan_builder::TypeBridgePlanBuilder {
    let digest = type_bridge_contract::projection::c_view::CViewLayouts::for_projection(
        &package.state()._projection,
    )
    .unwrap()
    .digest();
    let (mut builder, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: the package and digest are retained and the two slots distinct.
    assert_eq!(
        unsafe {
            crate::plan_builder::context::type_bridge_plan_builder_new_with_layout(
                package,
                ptr::null(),
                byte_view(&digest),
                &mut builder,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::Ok
    );
    assert!(diagnostics.is_null());
    builder
}
pub(crate) fn names(count: usize) -> Response {
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};
    Response::Result(QueryResult::Rows(
        ["Ada", "Bob", "Cal"]
            .into_iter()
            .take(count)
            .map(|name| {
                let value = CanonicalValue::String(CanonicalString::new(name).unwrap());
                serde_json::json!({"person_identifier":{"kind":"value","value":value}})
            })
            .collect(),
    ))
}
