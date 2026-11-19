//! Dynamic transaction-bound manager integration tests against TypeDB.
//!

use std::collections::BTreeSet;
use std::env;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::dynamic_crud::*;
use crate::common::typedb::connect_options_from_env;
use crate::internal::*;
use tokio::sync::Notify;
use type_bridge_core_lib::ast::{
    TypedFetchRows, TypedHydrateThings, TypedPageRematch, TypedRootScan,
};
use type_bridge_orm::session::backend::{
    AnswerCancellation, AnswerConsumer, AnswerControl, AnswerLimits, BoundedAnswerLimits,
    BoundedAnswerStats, BoxFuture, DriverBackend, GivenRowsSpec, QueryResult, TransactionOps,
};
use type_bridge_orm::session::real_driver::RealBackend;
use type_bridge_orm::*;

#[derive(Default)]
struct LifecycleCounts {
    opens: AtomicUsize,
    closes: AtomicUsize,
    commits: AtomicUsize,
    rollbacks: AtomicUsize,
}

#[derive(Clone)]
struct PageReadBarrier {
    page_ready: Arc<Notify>,
    writer_finished: Arc<Notify>,
    events: Arc<Mutex<Vec<SnapshotEvent>>>,
}

impl PageReadBarrier {
    fn is_page_statement(typeql: &str) -> bool {
        typeql.split(';').any(|stage| stage.trim() == "limit 10")
            && typeql
                .split(';')
                .any(|stage| stage.trim_start().starts_with("fetch {"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SnapshotEvent {
    ReadStarted(String),
    ReadFinished(String),
    WriterCommitted,
}

struct ObservedRealBackend {
    inner: RealBackend,
    lifecycle: Arc<LifecycleCounts>,
    page_read_barrier: Option<PageReadBarrier>,
}

impl DriverBackend for ObservedRealBackend {
    fn match_capabilities(&self) -> CapabilitySet {
        self.inner.match_capabilities()
    }

    fn open_transaction(
        &self,
        database: &str,
        tx_type: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>>> {
        let database = database.to_owned();
        let lifecycle = Arc::clone(&self.lifecycle);
        let page_read_barrier = self.page_read_barrier.clone();
        Box::pin(async move {
            let inner = self.inner.open_transaction(&database, tx_type).await?;
            lifecycle.opens.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(ObservedRealTransaction {
                inner,
                lifecycle,
                page_read_barrier,
                paused: false,
            }) as Box<dyn TransactionOps>)
        })
    }

    fn is_open(&self) -> bool {
        self.inner.is_open()
    }

    fn server_version(&self) -> Option<type_bridge_core_lib::version::Version> {
        self.inner.server_version()
    }
}

struct ObservedRealTransaction {
    inner: Box<dyn TransactionOps>,
    lifecycle: Arc<LifecycleCounts>,
    page_read_barrier: Option<PageReadBarrier>,
    paused: bool,
}

impl TransactionOps for ObservedRealTransaction {
    fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult>> {
        self.inner.query(typeql)
    }

    fn query_bounded<'a>(
        &'a mut self,
        typeql: &'a str,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats>> {
        self.inner.query_bounded(typeql, limits, consumer)
    }

    fn query_typed_bounded<'a>(
        &'a mut self,
        query: &'a TypedFetchRows,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats>> {
        self.inner.query_typed_bounded(query, limits, consumer)
    }

    fn supports_exactly_one_tuple_proof(&self) -> bool {
        self.inner.supports_exactly_one_tuple_proof()
    }

    fn query_tuple_typed_bounded<'a>(
        &'a mut self,
        query: &'a TypedFetchRows,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats>> {
        // This decorator explicitly forwards the real driver's opted-in tuple
        // proof and its raw-row normalization. Decorators that do not opt in
        // retain the released full-scan path instead.
        self.inner
            .query_tuple_typed_bounded(query, limits, consumer)
    }

    fn query_root_typed_bounded<'a>(
        &'a mut self,
        query: &'a TypedRootScan,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats>> {
        self.inner.query_root_typed_bounded(query, limits, consumer)
    }

    fn query_materialized_bounded<'a>(
        &'a mut self,
        typeql: &'a str,
        rows: Option<GivenRowsSpec>,
        limits: AnswerLimits,
        canonical: bool,
        statement_display: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryResult>> {
        Box::pin(async move {
            if !self.paused
                && PageReadBarrier::is_page_statement(typeql)
                && let Some(barrier) = &self.page_read_barrier
            {
                self.paused = true;
                barrier.page_ready.notify_one();
                barrier.writer_finished.notified().await;
            }
            if let Some(barrier) = &self.page_read_barrier {
                barrier
                    .events
                    .lock()
                    .unwrap()
                    .push(SnapshotEvent::ReadStarted(typeql.to_owned()));
            }
            let result = self
                .inner
                .query_materialized_bounded(typeql, rows, limits, canonical, statement_display)
                .await;
            if let Some(barrier) = &self.page_read_barrier {
                barrier
                    .events
                    .lock()
                    .unwrap()
                    .push(SnapshotEvent::ReadFinished(typeql.to_owned()));
            }
            result
        })
    }

    fn rematch_page_typed_bounded<'a>(
        &'a mut self,
        query: &'a TypedPageRematch,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats>> {
        self.inner
            .rematch_page_typed_bounded(query, limits, consumer)
    }

    fn hydrate_typed_bounded<'a>(
        &'a mut self,
        query: &'a TypedHydrateThings,
        limits: BoundedAnswerLimits,
        consumer: &'a mut dyn AnswerConsumer,
    ) -> BoxFuture<'a, Result<BoundedAnswerStats>> {
        self.inner.hydrate_typed_bounded(query, limits, consumer)
    }

    fn commit(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.lifecycle.commits.fetch_add(1, Ordering::SeqCst);
            self.inner.commit().await
        })
    }

    fn rollback(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.lifecycle.rollbacks.fetch_add(1, Ordering::SeqCst);
            self.inner.rollback().await
        })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.lifecycle.closes.fetch_add(1, Ordering::SeqCst);
            self.inner.close().await
        })
    }
}

async fn observed_database(
    database_name: &str,
    page_read_barrier: Option<PageReadBarrier>,
) -> (Database, Arc<LifecycleCounts>) {
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".to_owned());
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());
    let inner = RealBackend::connect(&address, &username, &password, connect_options_from_env())
        .await
        .expect("observed real backend should connect");
    let lifecycle = Arc::new(LifecycleCounts::default());
    let database = Database::with_backend(
        Box::new(ObservedRealBackend {
            inner,
            lifecycle: Arc::clone(&lifecycle),
            page_read_barrier,
        }),
        database_name,
    );
    (database, lifecycle)
}

fn selected_person_request(
    registry: &DescriptorRegistry,
    schema: &DynamicCrudSchema,
) -> ValidatedMatchRequest {
    let root = BindingId::new(0);
    validate_match_request(
        registry,
        MatchRequest::v1(
            MatchPlan {
                bindings: vec![MatchBinding {
                    id: root,
                    descriptor: registry.descriptor_id(&schema.person_type).unwrap(),
                    thing_kind: ThingKind::Entity,
                    match_mode: MatchMode::Exact,
                }],
                predicate: None,
                allowed_cross_joins: BTreeSet::new(),
            },
            MatchOperation::FetchRows {
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One { binding: root }],
                },
                order: Vec::new(),
                window: Window {
                    offset: 0,
                    limit: 1,
                },
                cardinality: RowCardinality::ExactlyOne,
            },
        ),
    )
    .expect("selected person request should validate")
}

fn selected_person_string_predicate_request(
    registry: &DescriptorRegistry,
    schema: &DynamicCrudSchema,
) -> ValidatedMatchRequest {
    let root = BindingId::new(0);
    let person = registry.descriptor_id(&schema.person_type).unwrap();
    let name = BoundFieldId::new(root, registry.field_id(&person, "name").unwrap());
    validate_match_request(
        registry,
        MatchRequest::v1(
            MatchPlan {
                bindings: vec![MatchBinding {
                    id: root,
                    descriptor: person,
                    thing_kind: ThingKind::Entity,
                    match_mode: MatchMode::Exact,
                }],
                predicate: Some(MatchExpr::And {
                    expressions: vec![
                        MatchExpr::FieldValue {
                            field: name.clone(),
                            operator: ComparisonOp::StartsWith,
                            value: AttributeValue::String("Al".into()),
                        },
                        MatchExpr::FieldValue {
                            field: name.clone(),
                            operator: ComparisonOp::Contains,
                            value: AttributeValue::String("LIC".into()),
                        },
                        MatchExpr::FieldValue {
                            field: name.clone(),
                            operator: ComparisonOp::EndsWith,
                            value: AttributeValue::String("ice".into()),
                        },
                        MatchExpr::FieldValue {
                            field: name,
                            operator: ComparisonOp::Regex,
                            value: AttributeValue::String("^A.*e$".into()),
                        },
                    ],
                }),
                allowed_cross_joins: BTreeSet::new(),
            },
            MatchOperation::FetchRows {
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One { binding: root }],
                },
                order: Vec::new(),
                window: Window {
                    offset: 0,
                    limit: 1,
                },
                cardinality: RowCardinality::ExactlyOne,
            },
        ),
    )
    .expect("selected string-predicate request should validate")
}

fn adversarial_limits() -> Vec<(
    &'static str,
    MatchExecutionLimits,
    MatchErrorCategory,
    &'static str,
)> {
    let cancellation = AnswerCancellation::default();
    cancellation.cancel();
    vec![
        (
            "pre-cancelled",
            MatchExecutionLimits::tightened(100, 64 * 1024, Duration::from_secs(5), cancellation),
            MatchErrorCategory::Cancelled,
            "provider_cancelled",
        ),
        (
            // A zero timeout means no deadline; an elapsed token is explicit.
            "expired-deadline",
            MatchExecutionLimits::tightened(
                100,
                64 * 1024,
                Duration::from_secs(5),
                AnswerCancellation::default(),
            )
            .with_absolute_deadline(QueryExecutionDeadline::expired()),
            MatchErrorCategory::ResourceLimit,
            "transaction_deadline_exceeded",
        ),
        (
            "response-byte-limit",
            MatchExecutionLimits::tightened(
                100,
                1,
                Duration::from_secs(5),
                AnswerCancellation::default(),
            ),
            MatchErrorCategory::ResourceLimit,
            type_bridge_contract::execution_limits::RESPONSE_BYTE_LIMIT,
        ),
    ]
}

fn assert_bounded_execution_error(
    error: OrmError,
    expected_category: MatchErrorCategory,
    expected_code: &str,
) {
    // Deadline and cancellation refusals carry the invocation timeline as a
    // phase-decorated execution diagnostic; other limits stay match errors.
    if let OrmError::ExecutionDiagnostic(diagnostic) = &error
        && matches!(
            expected_code,
            "transaction_deadline_exceeded" | "provider_cancelled"
        )
    {
        use type_bridge_contract::sdk_diagnostic::SdkDiagnosticCategory;
        let category = match expected_category {
            MatchErrorCategory::Cancelled => SdkDiagnosticCategory::Cancelled,
            MatchErrorCategory::ResourceLimit => SdkDiagnosticCategory::ResourceLimit,
            other => panic!("{other:?} refusals are not phase-decorated"),
        };
        assert_eq!(diagnostic.category(), category);
        assert_eq!(diagnostic.code().as_str(), expected_code);
        assert!(
            diagnostic
                .details()
                .keys()
                .any(|key| key.as_str() == "execution_phase"),
            "a decorated refusal names its execution phase"
        );
        return;
    }
    let OrmError::Match(error) = error else {
        panic!("expected canonical match error, got {error}")
    };
    assert_eq!(error.category(), expected_category);
    assert_eq!(error.code().as_str(), expected_code);
    assert_eq!(
        error.path().segments(),
        &[MatchErrorPathSegment::ProviderEvidence]
    );
}

fn assert_selected_person(result: &ValidatedMatchResult, expected_iid: &str) {
    let MatchResult::Rows { rows } = result.result() else {
        panic!("expected selected rows result")
    };
    assert_eq!(rows.len(), 1);
    let SlotValue::One(person) = &rows[0].slots()[0] else {
        panic!("expected singular selected person")
    };
    assert_eq!(person.concept_id().as_str(), expected_iid);
}

#[tokio::test]
async fn dynamic_entity_transaction_commit_and_rollback_against_typedb() {
    let _guard = crate::common::integration_test_guard().await;
    let (db, schema) = setup_dynamic_database("tx").await;
    let descriptor = schema.person_descriptor();
    let db_manager =
        DynamicEntityManager::from_registry(&db, schema.registry(), descriptor.clone());

    let rollback_tx = db
        .transaction_context(TxType::Write)
        .await
        .expect("write transaction should open");
    let rollback_manager = DynamicEntityManager::with_registry_transaction(
        rollback_tx.clone(),
        schema.registry(),
        descriptor.clone(),
    );
    rollback_manager
        .insert(&schema.person_attrs("Rollback", 20))
        .await
        .expect("transaction-bound insert should succeed")
        .item()
        .expect("one written root")
        .iid
        .clone()
        .unwrap();
    assert_eq!(
        rollback_manager
            .count_with_filters(&[Filter::string_eq(&schema.name_attr, "Rollback")])
            .await
            .expect("transaction-bound read should see uncommitted write"),
        1
    );
    rollback_tx
        .rollback()
        .await
        .expect("rollback should succeed");
    assert!(
        db_manager
            .get(&[Filter::string_eq(&schema.name_attr, "Rollback")])
            .await
            .expect("post-rollback lookup should succeed")
            .is_empty()
    );

    let commit_tx = db
        .transaction_context(TxType::Write)
        .await
        .expect("write transaction should open");
    let commit_manager = DynamicEntityManager::with_registry_transaction(
        commit_tx.clone(),
        schema.registry(),
        descriptor,
    );
    commit_manager
        .insert(&schema.person_attrs("Commit", 21))
        .await
        .expect("transaction-bound insert should succeed")
        .item()
        .expect("one written root")
        .iid
        .clone()
        .unwrap();
    commit_tx.commit().await.expect("commit should succeed");

    let committed = db_manager
        .get(&[Filter::string_eq(&schema.name_attr, "Commit")])
        .await
        .expect("post-commit lookup should succeed");
    assert_eq!(committed.len(), 1);
}

#[tokio::test]
async fn typed_string_predicates_execute_across_given_and_inline_provider_bands() {
    let _guard = crate::common::integration_test_guard().await;
    let (db, schema) = setup_dynamic_database("typed-string-parameters").await;
    let manager =
        DynamicEntityManager::from_registry(&db, schema.registry(), schema.person_descriptor());
    let alice_iid = manager
        .insert(&schema.person_attrs("Alice", 33))
        .await
        .expect("typed string-predicate fixture should commit")
        .item()
        .expect("one written root")
        .iid
        .clone()
        .unwrap();

    let registry = DescriptorRegistry::new();
    registry
        .register_entity(schema.person_descriptor().as_ref().clone())
        .expect("typed string-predicate descriptor should register");
    let request = selected_person_string_predicate_request(&registry, &schema);

    let given_feature_supported = db.server_version().is_some_and(|server| {
        type_bridge_core_lib::version::check_feature_supported(
            type_bridge_core_lib::version::Feature::GivenStage,
            &server,
        )
        .is_ok()
    });
    assert_eq!(db.supports_given_stage(), given_feature_supported);

    let result = db
        .execute_match(&registry, &request)
        .await
        .expect("typed string predicates should execute on the negotiated provider");
    assert_selected_person(&result, &alice_iid);
}

#[tokio::test]
async fn raw_bounded_stop_reports_early_without_claiming_server_release() {
    let _guard = crate::common::integration_test_guard().await;
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".to_owned());
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());
    let database_name = unique_schema_suffix("type-bridge", "terminal-close");
    let db = Database::connect_with_options(
        &address,
        &database_name,
        &username,
        &password,
        connect_options_from_env(),
    )
    .await
    .expect("terminal-close fixture should connect");
    db.create_database()
        .await
        .expect("terminal-close database should be created");

    let person = unique_schema_suffix("type-bridge", "terminal-close-person");
    db.execute_raw(&format!("define entity {person};"), TxType::Schema)
        .await
        .expect("terminal-close schema should be defined");
    db.execute_raw(
        &format!("insert $first isa {person}; $second isa {person}; $third isa {person};"),
        TxType::Write,
    )
    .await
    .expect("terminal-close rows should commit");

    let backend = RealBackend::connect(&address, &username, &password, connect_options_from_env())
        .await
        .expect("terminal-close backend should connect");
    let mut transaction = backend
        .open_transaction(&database_name, TxType::Read)
        .await
        .expect("terminal-close read transaction should open");
    let mut consumer = |_item| Ok(AnswerControl::Stop);
    let stats = transaction
        .query_bounded(
            &format!("match $person isa {person}; select $person;"),
            BoundedAnswerLimits::default(),
            &mut consumer,
        )
        .await
        .expect("bounded query should deliver its first row");
    assert_eq!(stats.processed_items, 1);
    assert!(stats.stopped_early);
    transaction
        .close()
        .await
        .expect("terminal close should complete");
    drop(transaction);

    // Raw AnswerControl::Stop is an intentionally low-level seam. TypeDB's
    // resumable stream protocol does not currently acknowledge server-side
    // release from transaction.close(), so this test asserts only the exposed
    // early-stop accounting. Semantic ORM operations must instead put their
    // bound in TypeQL and consume the resulting stream to EOF whenever their
    // public projection is exactly the provider's distinct projection.
    // Compatibility paths with hidden witness bindings retain released prefix
    // stopping. Keep explicit connection shutdown as cleanup until the
    // upstream terminal-close issue tracked by type-bridge#196 is resolved.
    backend
        .close_connection()
        .expect("raw-stop cleanup should close the provider connection");
    drop(backend);
    tokio::time::timeout(Duration::from_secs(10), db.delete_database())
        .await
        .expect("explicit provider shutdown must not leave deletion blocked")
        .expect("explicit provider shutdown must release the database");
    assert!(
        !db.database_exists()
            .await
            .expect("database lookup should work")
    );
    db.create_database()
        .await
        .expect("the same database name should be immediately reusable");
    assert!(
        db.database_exists()
            .await
            .expect("database lookup should work")
    );
    db.delete_database()
        .await
        .expect("terminal-close fixture should clean up");
}

#[derive(Clone, Copy, Debug)]
enum SemanticTerminalCase {
    ExactlyOneEmpty,
    ExactlyOneMultiple,
    Exists,
    FullPage,
}

async fn assert_semantic_terminal_case_releases_database(case: SemanticTerminalCase) {
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".to_owned());
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());
    let scope = format!("semantic-terminal-{case:?}").to_ascii_lowercase();
    let database_name = unique_schema_suffix("type-bridge", &scope);
    let db = Database::connect_with_options(
        &address,
        &database_name,
        &username,
        &password,
        connect_options_from_env(),
    )
    .await
    .expect("semantic-terminal fixture should connect");
    db.create_database()
        .await
        .expect("semantic-terminal database should be created");
    let person = unique_schema_suffix("type-bridge", &format!("{scope}-person"));
    let identity = unique_schema_suffix("type-bridge", &format!("{scope}-identity"));
    db.execute_raw(
        &format!(
            "define attribute {identity}, value string; entity {person}, owns {identity} @key;"
        ),
        TxType::Schema,
    )
    .await
    .expect("semantic-terminal schema should be defined");
    let row_count = match case {
        SemanticTerminalCase::ExactlyOneEmpty => 0,
        SemanticTerminalCase::ExactlyOneMultiple
        | SemanticTerminalCase::Exists
        | SemanticTerminalCase::FullPage => 3,
    };
    if row_count != 0 {
        let inserts = (0..row_count)
            .map(|index| format!("$p{index} isa {person}, has {identity} \"id-{index}\";"))
            .collect::<Vec<_>>()
            .join(" ");
        db.execute_raw(&format!("insert {inserts}"), TxType::Write)
            .await
            .expect("semantic-terminal rows should commit");
    }

    let registry = DescriptorRegistry::new();
    registry
        .register_entity(EntityDescriptor {
            type_name: person.clone(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: vec![OwnedAttributeDescriptor {
                field_name: "identity".into(),
                attr_name: identity,
                value_type: ValueType::String,
                annotations: vec![Annotation::Key],
                is_optional: false,
                is_ordered: false,
                doc: None,
                meta: Default::default(),
            }],
            doc: None,
            meta: Default::default(),
        })
        .expect("semantic-terminal descriptor should register");
    let root = BindingId::new(0);
    let plan = MatchPlan {
        bindings: vec![MatchBinding {
            id: root,
            descriptor: registry.descriptor_id(&person).unwrap(),
            thing_kind: ThingKind::Entity,
            match_mode: MatchMode::Exact,
        }],
        predicate: None,
        allowed_cross_joins: BTreeSet::new(),
    };
    let operation = match case {
        SemanticTerminalCase::ExactlyOneEmpty | SemanticTerminalCase::ExactlyOneMultiple => {
            MatchOperation::FetchRows {
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One { binding: root }],
                },
                order: Vec::new(),
                window: Window {
                    offset: 0,
                    limit: 1,
                },
                cardinality: RowCardinality::ExactlyOne,
            }
        }
        SemanticTerminalCase::Exists => MatchOperation::ExistsBy { root },
        SemanticTerminalCase::FullPage => MatchOperation::PageBy {
            root,
            output: FetchShape::Positional {
                slots: vec![FetchSlot::One { binding: root }],
            },
            order: Vec::new(),
            window: Window {
                offset: 0,
                limit: 2,
            },
            include_total: false,
        },
    };
    let validated = validate_match_request(&registry, MatchRequest::v1(plan, operation))
        .expect("semantic-terminal request should validate");
    let result = db.execute_match(&registry, &validated).await;
    match case {
        SemanticTerminalCase::ExactlyOneEmpty => {
            let OrmError::Match(error) = result.expect_err("empty exactly-one must fail") else {
                panic!("empty exactly-one must return a match error")
            };
            assert_eq!(error.code().as_str(), "no_result");
        }
        SemanticTerminalCase::ExactlyOneMultiple => {
            let OrmError::Match(error) = result.expect_err("multiple exactly-one must fail") else {
                panic!("multiple exactly-one must return a match error")
            };
            assert_eq!(error.code().as_str(), "not_unique");
        }
        SemanticTerminalCase::Exists => {
            assert!(matches!(
                result.expect("exists should execute").result(),
                MatchResult::Exists { value: true, .. }
            ));
        }
        SemanticTerminalCase::FullPage => {
            let result = result.expect("full page should execute");
            let MatchResult::Page { entries, .. } = result.result() else {
                panic!("full page should return page output")
            };
            assert_eq!(entries.len(), 2);
        }
    }

    tokio::time::timeout(Duration::from_secs(10), db.delete_database())
        .await
        .unwrap_or_else(|_| panic!("{case:?} left database deletion blocked"))
        .unwrap_or_else(|error| panic!("{case:?} database deletion failed: {error}"));
}

#[tokio::test]
async fn semantic_bounded_match_paths_release_database_immediately() {
    let _guard = crate::common::integration_test_guard().await;
    for case in [
        SemanticTerminalCase::ExactlyOneEmpty,
        SemanticTerminalCase::ExactlyOneMultiple,
        SemanticTerminalCase::Exists,
        SemanticTerminalCase::FullPage,
    ] {
        assert_semantic_terminal_case_releases_database(case).await;
    }
}

#[tokio::test]
async fn repeated_driver_lifecycles_do_not_poison_terminal_close() {
    // Temporary explicit-shutdown regression and removal gate:
    // https://github.com/ds1sqe/type-bridge/issues/196
    let _guard = crate::common::integration_test_guard().await;
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".to_owned());
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());

    for iteration in 0..6 {
        let database_name =
            unique_schema_suffix("type-bridge", &format!("terminal-lifecycle-{iteration}"));
        let db = Database::connect_with_options(
            &address,
            &database_name,
            &username,
            &password,
            connect_options_from_env(),
        )
        .await
        .expect("terminal-lifecycle fixture should connect");
        db.create_database()
            .await
            .expect("terminal-lifecycle database should be created");

        let person = unique_schema_suffix(
            "type-bridge",
            &format!("terminal-lifecycle-person-{iteration}"),
        );
        db.execute_raw(&format!("define entity {person};"), TxType::Schema)
            .await
            .expect("terminal-lifecycle schema should be defined");
        db.execute_raw(
            &format!("insert $a isa {person}; $b isa {person}; $c isa {person};"),
            TxType::Write,
        )
        .await
        .expect("terminal-lifecycle rows should commit");

        let backend =
            RealBackend::connect(&address, &username, &password, connect_options_from_env())
                .await
                .expect("terminal-lifecycle backend should connect");
        let mut transaction = backend
            .open_transaction(&database_name, TxType::Read)
            .await
            .expect("terminal-lifecycle read transaction should open");
        for _ in 0..5 {
            let mut accepted = 0_u8;
            let mut consumer = |_item| {
                accepted += 1;
                Ok(if accepted == 2 {
                    AnswerControl::Stop
                } else {
                    AnswerControl::Continue
                })
            };
            let stats = transaction
                .query_bounded(
                    &format!("match $person isa {person}; select $person;"),
                    BoundedAnswerLimits::default(),
                    &mut consumer,
                )
                .await
                .expect("terminal-lifecycle query should deliver two rows");
            assert_eq!(stats.processed_items, 2);
            assert!(stats.stopped_early);
        }
        tokio::time::timeout(Duration::from_secs(10), transaction.close())
            .await
            .unwrap_or_else(|_| panic!("terminal close timed out in lifecycle {iteration}"))
            .expect("terminal-lifecycle close should succeed");
        drop(transaction);

        let mut cancelled_transaction = backend
            .open_transaction(&database_name, TxType::Read)
            .await
            .expect("a final read transaction should open before connection shutdown");
        let in_use = backend
            .close_connection()
            .expect_err("explicit driver shutdown must reject an active transaction");
        assert_eq!(
            in_use.to_string(),
            "resource_limit [resource_in_use] at provider_evidence: connection cannot close while a transaction is active"
        );
        assert!(backend.is_open());
        tokio::time::timeout(Duration::from_secs(10), cancelled_transaction.close())
            .await
            .unwrap_or_else(|_| panic!("post-shutdown close timed out in lifecycle {iteration}"))
            .expect("the retained transaction closes before connection shutdown");
        drop(cancelled_transaction);
        backend
            .close_connection()
            .expect("explicit driver shutdown should succeed after transaction close");
        assert!(!backend.is_open());
        backend
            .close_connection()
            .expect("explicit driver shutdown should be idempotent");
        let closed_error = backend
            .database_exists(&database_name)
            .await
            .expect_err("a closed connection must reject new operations");
        assert_eq!(
            closed_error.to_string(),
            "Connection error: TypeDB driver connection is closed"
        );

        tokio::time::timeout(Duration::from_secs(10), db.delete_database())
            .await
            .unwrap_or_else(|_| panic!("database delete timed out in lifecycle {iteration}"))
            .expect("terminal-lifecycle database should be released before delete");
        drop(backend);
        drop(db);
    }
}

#[tokio::test]
async fn selected_page_and_total_remain_on_one_read_snapshot_across_a_concurrent_commit() {
    let _guard = crate::common::integration_test_guard().await;
    let (db, schema) = setup_dynamic_database("selected-snapshot").await;
    let descriptor = schema.person_descriptor();
    let manager = DynamicEntityManager::from_registry(&db, schema.registry(), descriptor.clone());
    let selected_iid = manager
        .insert(&schema.person_attrs("BeforeSnapshot", 20))
        .await
        .expect("initial entity should commit")
        .item()
        .expect("one written root")
        .iid
        .clone()
        .unwrap();

    let registry = DescriptorRegistry::new();
    registry
        .register_entity(descriptor.as_ref().clone())
        .expect("integration descriptor should register");
    let root = BindingId::new(0);
    let plan = MatchPlan {
        bindings: vec![MatchBinding {
            id: root,
            descriptor: registry.descriptor_id(&schema.person_type).unwrap(),
            thing_kind: ThingKind::Entity,
            match_mode: MatchMode::Exact,
        }],
        predicate: None,
        allowed_cross_joins: BTreeSet::new(),
    };
    let page = validate_match_request(
        &registry,
        MatchRequest::v1(
            plan,
            MatchOperation::PageBy {
                root,
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One { binding: root }],
                },
                order: Vec::new(),
                window: Window {
                    offset: 0,
                    limit: 10,
                },
                include_total: true,
            },
        ),
    )
    .expect("page request should validate");

    let page_ready = Arc::new(Notify::new());
    let writer_finished = Arc::new(Notify::new());
    let events = Arc::new(Mutex::new(Vec::new()));
    let (barrier_db, lifecycle) = observed_database(
        db.database_name(),
        Some(PageReadBarrier {
            page_ready: Arc::clone(&page_ready),
            writer_finished: Arc::clone(&writer_finished),
            events: Arc::clone(&events),
        }),
    )
    .await;

    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        tokio::join!(
            async {
                barrier_db
                    .execute_match(&registry, &page)
                    .await
                    .expect("barrier page should execute")
            },
            async {
                page_ready.notified().await;
                manager
                    .update(
                        Some(&selected_iid),
                        &schema.person_attrs("BeforeSnapshot", 99),
                    )
                    .await
                    .expect("inter-stage writer should commit");
                events.lock().unwrap().push(SnapshotEvent::WriterCommitted);
                writer_finished.notify_one();
            },
        )
    })
    .await
    .expect("inter-stage snapshot barrier should not deadlock");
    let MatchResult::Page { entries, total, .. } = result.result() else {
        panic!("expected page result")
    };
    assert_eq!(entries.len(), 1);
    assert_eq!(*total, Some(1));
    assert_eq!(lifecycle.opens.load(Ordering::SeqCst), 1);
    assert_eq!(lifecycle.closes.load(Ordering::SeqCst), 1);
    let SlotValue::One(thing) = &entries[0].slots()[0] else {
        panic!("expected one singular hydrated root")
    };
    let snapshot_age = thing
        .attributes()
        .iter()
        .find(|attribute| attribute.field().name == "age")
        .expect("snapshot root should include age");
    assert_eq!(snapshot_age.values(), &[AttributeValue::Long(20)]);

    let events = events.lock().unwrap().clone();
    eprintln!("snapshot statement sequence: {events:#?}");
    let [
        SnapshotEvent::ReadStarted(count),
        SnapshotEvent::ReadFinished(count_finished),
        SnapshotEvent::WriterCommitted,
        SnapshotEvent::ReadStarted(page_statement),
        SnapshotEvent::ReadFinished(page_finished),
    ] = events.as_slice()
    else {
        panic!("count must finish before the writer commits, then the page must run: {events:#?}");
    };
    assert_eq!(count, count_finished);
    assert!(
        count.split(';').any(|stage| {
            stage.trim_start().starts_with("reduce ") && stage.trim_end().ends_with("= count")
        }),
        "expected total statement: {count}"
    );
    assert_eq!(page_statement, page_finished);
    assert!(PageReadBarrier::is_page_statement(page_statement));

    let fresh = manager
        .get_by_iid(&selected_iid)
        .await
        .expect("fresh read should execute")
        .expect("updated root should still exist");
    assert_eq!(
        attr_value(&fresh, &schema.age_attr),
        Some(&AttributeValue::Long(99))
    );
}

#[tokio::test]
async fn staged_reads_in_one_write_transaction_see_earlier_writes_with_consistent_pages() {
    use type_bridge_orm::session::staged::{
        PendingError, StagedQuery, TransactionKind, TransactionOptions,
    };
    let _guard = crate::common::integration_test_guard().await;
    let (db, schema) = setup_dynamic_database("staged-read-write-read").await;
    let descriptor = schema.person_descriptor();
    let manager = DynamicEntityManager::from_registry(&db, schema.registry(), descriptor.clone());
    manager
        .insert(&schema.person_attrs("StagedBefore", 20))
        .await
        .expect("initial entity should commit")
        .item()
        .expect("one written root")
        .iid
        .clone()
        .unwrap();
    let registry = DescriptorRegistry::new();
    registry
        .register_entity(descriptor.as_ref().clone())
        .expect("integration descriptor should register");
    let root = BindingId::new(0);
    let page = || {
        validate_match_request(
            &registry,
            MatchRequest::v1(
                MatchPlan {
                    bindings: vec![MatchBinding {
                        id: root,
                        descriptor: registry.descriptor_id(&schema.person_type).unwrap(),
                        thing_kind: ThingKind::Entity,
                        match_mode: MatchMode::Exact,
                    }],
                    predicate: None,
                    allowed_cross_joins: BTreeSet::new(),
                },
                MatchOperation::PageBy {
                    root,
                    output: FetchShape::Positional {
                        slots: vec![FetchSlot::One { binding: root }],
                    },
                    order: Vec::new(),
                    window: Window {
                        offset: 0,
                        limit: 10,
                    },
                    include_total: true,
                },
            ),
        )
        .expect("page request should validate")
    };
    let page_shape = |pending: &type_bridge_orm::session::staged::Pending<ValidatedMatchResult>| {
        let result = pending
            .get()
            .expect("staged page should resolve after commit");
        let MatchResult::Page { entries, total, .. } = result.result() else {
            panic!("expected page result")
        };
        (entries.len(), *total)
    };

    let mut tx = db.transaction(TransactionOptions::default().with_kind(TransactionKind::Write));
    let before = tx.stage_match(&registry, page()).unwrap();
    tx.stage(StagedQuery::new(
        format!(
            "insert $p isa {}, has {} \"StagedAfter\", has {} 31;",
            schema.person_type, schema.name_attr, schema.age_attr
        ),
        true,
    ))
    .unwrap();
    let after = tx.stage_match(&registry, page()).unwrap();
    assert!(matches!(after.get(), Err(PendingError::NotCommitted)));
    tx.commit()
        .await
        .expect("staged read-write-read should commit");
    assert_eq!(page_shape(&before), (1, Some(1)));
    assert_eq!(page_shape(&after), (2, Some(2)));
    let committed = db
        .execute_match(&registry, &page())
        .await
        .expect("fresh read should execute");
    let MatchResult::Page { total, .. } = committed.result() else {
        panic!("expected page result")
    };
    assert_eq!(*total, Some(2));

    let mut schema_tx =
        db.transaction(TransactionOptions::default().with_kind(TransactionKind::Schema));
    let Err(PendingError::NotAllowedInKind(diagnostic)) = schema_tx.stage_match(&registry, page())
    else {
        panic!("schema transactions refuse staged typed reads")
    };
    assert_eq!(diagnostic.code().as_str(), "borrowed_target_not_read_only");
}

#[tokio::test]
async fn selected_owned_execution_recovers_after_real_resource_failures() {
    let _guard = crate::common::integration_test_guard().await;
    let (db, schema) = setup_dynamic_database("selected-owned-resource").await;
    let descriptor = schema.person_descriptor();
    let manager = DynamicEntityManager::from_registry(&db, schema.registry(), descriptor.clone());
    let selected_iid = manager
        .insert(&schema.person_attrs("OwnedResource", 31))
        .await
        .expect("owned resource fixture should commit")
        .item()
        .expect("one written root")
        .iid
        .clone()
        .unwrap();
    let registry = DescriptorRegistry::new();
    registry
        .register_entity(descriptor.as_ref().clone())
        .expect("owned resource descriptor should register");
    let validated = selected_person_request(&registry, &schema);
    let (observed, lifecycle) = observed_database(db.database_name(), None).await;

    for (case, limits, expected_category, expected_code) in adversarial_limits() {
        let opens_before_failure = lifecycle.opens.load(Ordering::SeqCst);
        let closes_before_failure = lifecycle.closes.load(Ordering::SeqCst);
        let error = match observed
            .execute_match_with_limits(&registry, &validated, limits)
            .await
        {
            Ok(_) => panic!("{case} execution must not expose a partial result"),
            Err(error) => error,
        };
        assert_bounded_execution_error(error, expected_category, expected_code);
        let failure_transactions = usize::from(case == "response-byte-limit");
        assert_eq!(
            lifecycle.opens.load(Ordering::SeqCst),
            opens_before_failure + failure_transactions,
            "{case} opened an unexpected transaction"
        );
        assert_eq!(
            lifecycle.closes.load(Ordering::SeqCst),
            closes_before_failure + failure_transactions,
            "{case} closed an unexpected transaction"
        );

        let fresh = observed
            .execute_match(&registry, &validated)
            .await
            .unwrap_or_else(|error| panic!("fresh execution after {case} must succeed: {error}"));
        assert_selected_person(&fresh, &selected_iid);
    }

    // Pre-cancelled and already-expired operations fail before opening a
    // transaction. The byte-limit failure opens and closes one, and every
    // recovery probe owns one more: 1 + 3 = 4 total.
    assert_eq!(lifecycle.opens.load(Ordering::SeqCst), 4);
    assert_eq!(lifecycle.closes.load(Ordering::SeqCst), 4);
    assert_eq!(lifecycle.commits.load(Ordering::SeqCst), 0);
    assert_eq!(lifecycle.rollbacks.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn selected_borrowed_context_survives_real_resource_failures_until_caller_close() {
    let _guard = crate::common::integration_test_guard().await;
    let (db, schema) = setup_dynamic_database("selected-borrowed-resource").await;
    let descriptor = schema.person_descriptor();
    let manager = DynamicEntityManager::from_registry(&db, schema.registry(), descriptor.clone());
    let selected_iid = manager
        .insert(&schema.person_attrs("BorrowedResource", 32))
        .await
        .expect("borrowed resource fixture should commit")
        .item()
        .expect("one written root")
        .iid
        .clone()
        .unwrap();
    let registry = DescriptorRegistry::new();
    registry
        .register_entity(descriptor.as_ref().clone())
        .expect("borrowed resource descriptor should register");
    let validated = selected_person_request(&registry, &schema);
    let (observed, lifecycle) = observed_database(db.database_name(), None).await;
    let context = observed
        .transaction_context(TxType::Read)
        .await
        .expect("borrowed read context should open");

    for (case, limits, expected_category, expected_code) in adversarial_limits() {
        let error = match context
            .execute_match_with_limits(&registry, &validated, limits)
            .await
        {
            Ok(_) => panic!("borrowed {case} must not expose a partial result"),
            Err(error) => error,
        };
        assert_bounded_execution_error(error, expected_category, expected_code);

        let fresh = context
            .execute_match(&registry, &validated)
            .await
            .unwrap_or_else(|error| {
                panic!("borrowed context must remain reusable after {case}: {error}")
            });
        assert_selected_person(&fresh, &selected_iid);
    }

    assert_eq!(lifecycle.opens.load(Ordering::SeqCst), 1);
    assert_eq!(lifecycle.closes.load(Ordering::SeqCst), 0);
    assert_eq!(lifecycle.commits.load(Ordering::SeqCst), 0);
    assert_eq!(lifecycle.rollbacks.load(Ordering::SeqCst), 0);

    context
        .close()
        .await
        .expect("caller should retain authority to close the borrowed context");
    assert_eq!(lifecycle.closes.load(Ordering::SeqCst), 1);
    assert_eq!(lifecycle.commits.load(Ordering::SeqCst), 0);
    assert_eq!(lifecycle.rollbacks.load(Ordering::SeqCst), 0);
}
