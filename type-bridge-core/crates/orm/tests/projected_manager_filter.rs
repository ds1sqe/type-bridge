mod common;

use type_bridge_contract::error_code::ErrorCategory;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::projection::{
    BindingTarget, ProjectedTokenIdentity, ProjectionConfig, ProjectionHandler,
};
use type_bridge_contract::schema::{DocumentId, OwnsFactId};
use type_bridge_contract::value::{CanonicalDouble, CanonicalString, CanonicalValue, DecimalValue};
use type_bridge_orm::{
    AnswerCancellation, ComparisonOp, Database, InstalledRuntimeProjection,
    ProjectedAttributeValue, ProjectedManagerComparison, ProjectedManagerFilter,
    ProjectedManagerFilterExecutor, QueryExecutionResourceLimits, SessionHandle,
};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

use common::MockBackend;

const SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  tenant: { value: string }
  external__id: { value: string }
  age: { value: integer }
  ratio: { value: double }
  enabled: { value: boolean }
  birthday: { value: date }
  observed-at: { value: datetime }
  zoned-at: { value: datetime-tz }
  amount: { value: decimal }
  elapsed: { value: duration }
entities:
  person:
    owns:
      identifier: { key: true }
      external__id: { card: { min: 0 } }
      age: { card: { min: 0 } }
      ratio: { card: { min: 0 } }
      enabled: { card: { min: 0 } }
      birthday: { card: { min: 0 } }
      observed-at: { card: { min: 0 } }
      zoned-at: { card: { min: 0 } }
      amount: { card: { min: 0 } }
      elapsed: { card: { min: 0 } }
  employee: { sub: person }
  membership:
    owns:
      tenant: { key: true }
      identifier: { key: true }
  unkeyed:
    owns:
      identifier: { unique: true, card: { min: 0 } }
  duration-keyed:
    owns:
      elapsed: { key: true }
"#;

fn installed(target: BindingTarget) -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("projected-manager-filter.yaml").unwrap(),
        SCHEMA,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let (config, handler) = match target {
        BindingTarget::Python => (ProjectionConfig::python(), ProjectionHandler::python_v1()),
        BindingTarget::Rust => (ProjectionConfig::rust(), ProjectionHandler::rust_v1()),
        _ => panic!("focused manager fixture uses Python or Rust"),
    };
    InstalledRuntimeProjection::try_new(
        project(&resolved, target, &config, &[handler], &[]).unwrap(),
    )
    .unwrap()
}

fn type_id(kind: TypeKind, label: &str) -> TypeId {
    TypeId::new(kind, label).unwrap()
}

fn field(owner: &TypeId, attribute: &str) -> OwnsFactId {
    OwnsFactId::new(owner.clone(), AttributeId::new(attribute).unwrap()).unwrap()
}

fn token(owner: &TypeId, attribute: &str) -> ProjectedTokenIdentity {
    ProjectedTokenIdentity::Field {
        owner: owner.clone(),
        field: field(owner, attribute),
    }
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

fn long_value(
    installed: &InstalledRuntimeProjection,
    attribute: &str,
    value: i64,
) -> ProjectedAttributeValue {
    ProjectedAttributeValue::try_new(
        installed,
        type_id(TypeKind::Attribute, attribute),
        CanonicalValue::Long(value),
    )
    .unwrap()
}

fn boolean_value(
    installed: &InstalledRuntimeProjection,
    attribute: &str,
    value: bool,
) -> ProjectedAttributeValue {
    ProjectedAttributeValue::try_new(
        installed,
        type_id(TypeKind::Attribute, attribute),
        CanonicalValue::Boolean(value),
    )
    .unwrap()
}

fn projected_value(
    installed: &InstalledRuntimeProjection,
    attribute: &str,
    value: CanonicalValue,
) -> ProjectedAttributeValue {
    ProjectedAttributeValue::try_new(installed, type_id(TypeKind::Attribute, attribute), value)
        .unwrap()
}

#[test]
fn filters_are_persistent_and_admit_the_closed_scalar_operators() {
    let installed = installed(BindingTarget::Python);
    let person = type_id(TypeKind::Entity, "person");
    let empty = ProjectedManagerFilter::try_new(&installed, person.clone()).unwrap();
    assert!(empty.is_empty());

    let mut current = empty.clone();
    for comparison in [
        ProjectedManagerComparison::Eq,
        ProjectedManagerComparison::Ne,
        ProjectedManagerComparison::Lt,
        ProjectedManagerComparison::Le,
        ProjectedManagerComparison::Gt,
        ProjectedManagerComparison::Ge,
    ] {
        current = current
            .try_and(
                &installed,
                &token(&person, "age"),
                comparison,
                &long_value(&installed, "age", 42),
            )
            .unwrap();
    }

    assert!(empty.is_empty());
    assert_eq!(current.len(), 6);
    assert_eq!(current.resource_measure().items(), 6);
    assert_eq!(current.resource_measure().attribute_values(), 6);
    assert!(current.resource_measure().bytes() > 6);

    let sibling = empty
        .try_and(
            &installed,
            &token(&person, "external__id"),
            ProjectedManagerComparison::Eq,
            &string_value(&installed, "external__id", "literal__value"),
        )
        .unwrap();
    assert_eq!(sibling.len(), 1);
    assert_eq!(sibling.model(), &person);
}

#[test]
fn equality_covers_all_nine_domains_and_ordering_covers_every_ordered_domain() {
    let installed = installed(BindingTarget::Python);
    let person = type_id(TypeKind::Entity, "person");
    let empty = ProjectedManagerFilter::try_new(&installed, person.clone()).unwrap();
    let domains = [
        (
            "identifier",
            CanonicalValue::String(CanonicalString::new("data-ada").unwrap()),
            true,
        ),
        ("age", CanonicalValue::Long(42), true),
        (
            "ratio",
            CanonicalValue::Double(CanonicalDouble::new(1.5).unwrap()),
            true,
        ),
        ("enabled", CanonicalValue::Boolean(true), false),
        (
            "birthday",
            CanonicalValue::Date("1815-12-10".parse().unwrap()),
            true,
        ),
        (
            "observed-at",
            CanonicalValue::DateTime("2026-08-14T12:34:56".parse().unwrap()),
            true,
        ),
        (
            "zoned-at",
            CanonicalValue::DateTimeTz("2026-08-14T12:34:56Z".parse().unwrap()),
            true,
        ),
        (
            "amount",
            CanonicalValue::Decimal(DecimalValue::new("12.50").unwrap()),
            true,
        ),
        (
            "elapsed",
            CanonicalValue::Duration("P1DT2S".parse().unwrap()),
            true,
        ),
    ];

    for (attribute, canonical, ordered) in domains {
        let value = projected_value(&installed, attribute, canonical);
        for comparison in [
            ProjectedManagerComparison::Eq,
            ProjectedManagerComparison::Ne,
        ] {
            empty
                .try_and(&installed, &token(&person, attribute), comparison, &value)
                .unwrap();
        }
        if ordered {
            for comparison in [
                ProjectedManagerComparison::Lt,
                ProjectedManagerComparison::Le,
                ProjectedManagerComparison::Gt,
                ProjectedManagerComparison::Ge,
            ] {
                empty
                    .try_and(&installed, &token(&person, attribute), comparison, &value)
                    .unwrap();
            }
        }
    }
}

#[test]
fn token_package_owner_domain_and_boolean_order_fail_with_frozen_categories() {
    let python = installed(BindingTarget::Python);
    let rust = installed(BindingTarget::Rust);
    let person = type_id(TypeKind::Entity, "person");
    let membership = type_id(TypeKind::Entity, "membership");
    let filter = ProjectedManagerFilter::try_new(&python, person.clone()).unwrap();

    let wrong_owner = filter
        .try_and(
            &python,
            &token(&membership, "identifier"),
            ProjectedManagerComparison::Eq,
            &string_value(&python, "identifier", "ada"),
        )
        .unwrap_err();
    assert_eq!(wrong_owner.category(), ErrorCategory::InvalidInput);
    assert_eq!(wrong_owner.code().as_str(), "field_owner_mismatch");

    let wrong_domain = filter
        .try_and(
            &python,
            &token(&person, "identifier"),
            ProjectedManagerComparison::Eq,
            &long_value(&python, "age", 42),
        )
        .unwrap_err();
    assert_eq!(wrong_domain.category(), ErrorCategory::InvalidInput);
    assert_eq!(wrong_domain.code().as_str(), "wrong_scalar_domain");
    assert!(
        wrong_domain
            .message()
            .as_str()
            .contains("same scalar value type")
    );
    assert!(
        wrong_domain
            .message()
            .as_str()
            .contains("generic Plan builder or raw TypeQL")
    );

    let wrong_package = filter
        .try_and(
            &python,
            &token(&person, "identifier"),
            ProjectedManagerComparison::Eq,
            &string_value(&rust, "identifier", "ada"),
        )
        .unwrap_err();
    assert_eq!(wrong_package.category(), ErrorCategory::Integrity);
    assert_eq!(
        wrong_package.code().as_str(),
        "generated_token_package_mismatch"
    );

    let boolean_order = filter
        .try_and(
            &python,
            &token(&person, "enabled"),
            ProjectedManagerComparison::Gt,
            &boolean_value(&python, "enabled", false),
        )
        .unwrap_err();
    assert_eq!(boolean_order.category(), ErrorCategory::InvalidPlan);
    assert_eq!(boolean_order.code().as_str(), "invalid_operator_for_type");
}

#[tokio::test]
async fn first_requires_every_effective_key_before_opening_a_transaction() {
    let installed = installed(BindingTarget::Python);
    let membership = type_id(TypeKind::Entity, "membership");
    let unkeyed = type_id(TypeKind::Entity, "unkeyed");
    let backend = MockBackend::new(Vec::new());
    let queries = backend.queries.clone();
    let database = Database::with_backend(Box::new(backend), "manager-filter");
    let executor = ProjectedManagerFilterExecutor::new(&installed);

    let partial = ProjectedManagerFilter::try_new(&installed, membership.clone())
        .unwrap()
        .try_and(
            &installed,
            &token(&membership, "identifier"),
            ProjectedManagerComparison::Eq,
            &string_value(&installed, "identifier", "ada"),
        )
        .unwrap();
    let error = executor
        .first(
            &database,
            &partial,
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.category(), ErrorCategory::InvalidInput);
    assert_eq!(error.code().as_str(), "manager_first_requires_identity");

    let no_keys = ProjectedManagerFilter::try_new(&installed, unkeyed).unwrap();
    let error = executor
        .first(
            &database,
            &no_keys,
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code().as_str(), "manager_first_requires_identity");
    assert!(queries.lock().unwrap().is_empty());
}

#[tokio::test]
async fn all_admits_a_model_without_a_stable_key() {
    // `unkeyed` owns only an optional unique attribute, so it has no field a
    // bounded window could order by. `all` is a complete fetch and needs
    // none: the request is admitted and stops at the mock's capabilities.
    let installed = installed(BindingTarget::Python);
    let filter =
        ProjectedManagerFilter::try_new(&installed, type_id(TypeKind::Entity, "unkeyed")).unwrap();
    let backend = MockBackend::new(Vec::new());
    let queries = backend.queries.clone();
    let database = Database::with_backend(Box::new(backend), "manager-filter");
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .all(
            &database,
            &filter,
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.category(), ErrorCategory::UnsupportedCapability);
    assert_eq!(error.code().as_str(), "missing_provider_capability");
    assert!(queries.lock().unwrap().is_empty());
}

#[tokio::test]
async fn first_accepts_repeated_semantically_equal_duration_key_evidence() {
    let installed = installed(BindingTarget::Python);
    let duration_keyed = type_id(TypeKind::Entity, "duration-keyed");
    let duration = projected_value(
        &installed,
        "elapsed",
        CanonicalValue::Duration("P1DT2S".parse().unwrap()),
    );
    let filter = ProjectedManagerFilter::try_new(&installed, duration_keyed.clone())
        .unwrap()
        .try_and(
            &installed,
            &token(&duration_keyed, "elapsed"),
            ProjectedManagerComparison::Eq,
            &duration,
        )
        .unwrap()
        .try_and(
            &installed,
            &token(&duration_keyed, "elapsed"),
            ProjectedManagerComparison::Eq,
            &duration,
        )
        .unwrap();
    let backend = MockBackend::new(Vec::new());
    let queries = backend.queries.clone();
    let database = Database::with_backend(Box::new(backend), "manager-filter");
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .first(
            &database,
            &filter,
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.category(), ErrorCategory::UnsupportedCapability);
    assert_eq!(error.code().as_str(), "missing_provider_capability");
    assert!(queries.lock().unwrap().is_empty());
}

#[test]
fn validated_exact_count_query_converts_but_richer_predicates_do_not() {
    let installed = installed(BindingTarget::Python);
    let person = type_id(TypeKind::Entity, "person");
    let registry = std::sync::Arc::new(installed.match_registry().unwrap());
    let session = SessionHandle::new(registry);
    let root = session.exact("person").unwrap();
    let shape = session.positional([root.one()]).unwrap();
    let base = session.query(shape).unwrap();
    let identifier = root.field("identifier").unwrap();
    let exact = base
        .where_predicate(identifier.compare_value(
            ComparisonOp::Equal,
            type_bridge_orm::AttributeValue::String("ada".into()),
        ))
        .unwrap()
        .where_predicate(identifier.compare_value(
            ComparisonOp::NotEqual,
            type_bridge_orm::AttributeValue::String("grace".into()),
        ))
        .unwrap()
        .validate_count_by(&root)
        .unwrap();
    let converted =
        ProjectedManagerFilter::try_from_validated_exact_query(&installed, &exact).unwrap();
    assert_eq!(converted.model(), &person);
    assert_eq!(converted.len(), 2);

    let nested = base
        .where_predicate(identifier.compare_value(
            ComparisonOp::Equal,
            type_bridge_orm::AttributeValue::String("ada".into()),
        ))
        .unwrap()
        .where_predicate(identifier.compare_value(
            ComparisonOp::NotEqual,
            type_bridge_orm::AttributeValue::String("grace".into()),
        ))
        .unwrap()
        .where_predicate(identifier.compare_value(
            ComparisonOp::GreaterThanOrEqual,
            type_bridge_orm::AttributeValue::String("ada".into()),
        ))
        .unwrap()
        .validate_count_by(&root)
        .unwrap();
    let converted =
        ProjectedManagerFilter::try_from_validated_exact_query(&installed, &nested).unwrap();
    assert_eq!(converted.model(), &person);
    assert_eq!(converted.len(), 3);

    let rich = base
        .where_predicate(identifier.compare_value(
            ComparisonOp::Contains,
            type_bridge_orm::AttributeValue::String("a".into()),
        ))
        .unwrap()
        .validate_count_by(&root)
        .unwrap();
    let error =
        ProjectedManagerFilter::try_from_validated_exact_query(&installed, &rich).unwrap_err();
    assert_eq!(error.category(), ErrorCategory::InvalidPlan);
    assert_eq!(error.code().as_str(), "manager_filter_query_shape_invalid");
}

#[test]
fn manager_query_validation_flattens_the_full_boolean_term_ceiling() {
    let installed = installed(BindingTarget::Python);
    let registry = std::sync::Arc::new(installed.match_registry().unwrap());
    let session = SessionHandle::new(registry);
    let root = session.exact("person").unwrap();
    let shape = session.positional([root.one()]).unwrap();
    let mut query = session.query(shape).unwrap();
    let identifier = root.field("identifier").unwrap();
    for index in 0..type_bridge_contract::limits::MAX_BOOLEAN_TERMS {
        query = query
            .where_predicate(identifier.compare_value(
                ComparisonOp::NotEqual,
                type_bridge_orm::AttributeValue::String(format!("excluded-{index}")),
            ))
            .unwrap();
    }
    let validated = query.validate_count_by(&root).unwrap();
    let converted =
        ProjectedManagerFilter::try_from_validated_exact_query(&installed, &validated).unwrap();
    assert_eq!(
        converted.len(),
        type_bridge_contract::limits::MAX_BOOLEAN_TERMS
    );

    let over_limit = query
        .where_predicate(identifier.compare_value(
            ComparisonOp::NotEqual,
            type_bridge_orm::AttributeValue::String("one-too-many".into()),
        ))
        .unwrap()
        .validate_count_by(&root)
        .unwrap_err();
    assert!(over_limit.to_string().contains("structural_limit_exceeded"));
}

#[tokio::test]
async fn filtered_delete_dispatches_once_and_keeps_borrowed_failures_rollback_only() {
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_orm::session::backend::QueryResult;
    use type_bridge_orm::{ProjectedManagerFilterInvocationControl, QueryTarget, TxType};
    let installed = installed(BindingTarget::Rust);
    let person = type_id(TypeKind::Entity, "person");
    let filter = ProjectedManagerFilter::try_new(&installed, person.clone())
        .unwrap()
        .try_and(
            &installed,
            &token(&person, "age"),
            ProjectedManagerComparison::Ge,
            &long_value(&installed, "age", 18),
        )
        .unwrap();
    let control =
        || ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default());
    for borrowed in [false, true] {
        // The server counts the two deleted rows.
        let backend = MockBackend::new(vec![QueryResult::Rows(vec![serde_json::json!({
            "PlanCount": {"category": "Value", "value_type": "integer", "value": 2}
        })])]);
        let queries = backend.queries.clone();
        let db = Database::with_backend(Box::new(backend), "filtered-delete");
        let transaction = db.transaction_context(TxType::Write).await.unwrap();
        let target = if borrowed {
            QueryTarget::Transaction(&transaction)
        } else {
            QueryTarget::Database(&db)
        };
        ProjectedManagerFilterExecutor::new(&installed)
            .delete_on_target(target, &filter, control())
            .await
            .unwrap();
        {
            let recorded = queries.lock().unwrap();
            assert_eq!(recorded.len(), 1);
            assert!(recorded[0].contains("delete"));
            assert!(recorded[0].contains("18"));
            assert!(!recorded[0].contains("limit"));
        }
        if borrowed {
            transaction.commit_sdk().await.unwrap();
        } else {
            transaction.rollback().await.unwrap();
        }
    }
    let backend = MockBackend::new(vec![]);
    let queries = backend.queries.clone();
    let db = Database::with_backend(Box::new(backend), "filtered-delete-refusal");
    let read = db.transaction_context(TxType::Read).await.unwrap();
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .delete_on_target(QueryTarget::Transaction(&read), &filter, control())
        .await
        .unwrap_err();
    assert_eq!(
        error
            .into_diagnostic(SdkProviderOperation::Write)
            .code()
            .as_str(),
        "transaction_type_mismatch"
    );
    read.close().await.unwrap();
    let cancellation = AnswerCancellation::default();
    cancellation.cancel();
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .delete_on_target(
            QueryTarget::Database(&db),
            &filter,
            ProjectedManagerFilterInvocationControl::capture(Default::default(), cancellation),
        )
        .await
        .unwrap_err();
    assert_eq!(
        error
            .into_diagnostic(SdkProviderOperation::Write)
            .code()
            .as_str(),
        "provider_cancelled"
    );
    assert!(queries.lock().unwrap().is_empty());
    let backend = MockBackend::new(vec![QueryResult::Documents(vec![serde_json::json!({})])]);
    let queries = backend.queries.clone();
    let db = Database::with_backend(Box::new(backend), "filtered-delete-failure");
    let transaction = db.transaction_context(TxType::Write).await.unwrap();
    let cause = ProjectedManagerFilterExecutor::new(&installed)
        .delete_on_target(QueryTarget::Transaction(&transaction), &filter, control())
        .await
        .unwrap_err()
        .into_diagnostic(SdkProviderOperation::Write);
    let empty = ProjectedManagerFilter::try_new(&installed, person)
        .unwrap()
        .try_and_iids(&installed, &[])
        .unwrap();
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let target = QueryTarget::Transaction(&transaction);
    for next in [&filter, &empty] {
        let explanation = executor
            .explain_on_target(
                target,
                next,
                type_bridge_orm::ProjectedManagerReadTerminal::Count,
                control(),
            )
            .unwrap_err();
        assert_eq!(
            explanation.into_diagnostic(SdkProviderOperation::Read),
            cause
        );
        let read = executor
            .count_on_target(target, next, control())
            .await
            .unwrap_err();
        assert_eq!(read.into_diagnostic(SdkProviderOperation::Read), cause);
        let write = executor
            .delete_on_target(target, next, control())
            .await
            .unwrap_err();
        assert_eq!(write.into_diagnostic(SdkProviderOperation::Write), cause);
    }
    assert_eq!(transaction.commit_sdk().await.unwrap_err(), cause);
    assert_eq!(queries.lock().unwrap().len(), 1);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn filtered_update_hydrates_all_matches_and_refuses_input_limits_before_io() {
    use type_bridge_orm::session::backend::QueryResult;
    use type_bridge_orm::{
        ProjectedCreate, ProjectedManagerFilterInvocationControl, QueryTarget, TxType,
    };
    let installed = installed(BindingTarget::Rust);
    let person = type_id(TypeKind::Entity, "person");
    let filter = ProjectedManagerFilter::try_new(&installed, person.clone())
        .unwrap()
        .try_and(
            &installed,
            &token(&person, "age"),
            ProjectedManagerComparison::Ge,
            &long_value(&installed, "age", 18),
        )
        .unwrap();
    let replacement = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![
            (
                field(&person, "identifier"),
                vec![string_value(&installed, "identifier", "unused-key")],
            ),
            (
                field(&person, "age"),
                vec![long_value(&installed, "age", 40)],
            ),
        ],
        vec![],
    )
    .unwrap();
    let control =
        || ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default());
    let documents = vec![
        serde_json::json!({"_iid":"0x10", "_type":"person", "attributes":{"identifier":"Ada", "age":[40]}}),
        serde_json::json!({"_iid":"0x20", "_type":"person", "attributes":{"identifier":"Bob", "age":[40]}}),
    ];
    let backend = MockBackend::new(vec![QueryResult::Documents(documents.clone())]);
    let queries = backend.queries.clone();
    let db = Database::with_backend(Box::new(backend), "filtered-update");
    let result = ProjectedManagerFilterExecutor::new(&installed)
        .update_on_target(
            QueryTarget::Database(&db),
            &filter,
            replacement.clone(),
            control(),
        )
        .await
        .unwrap();
    assert_eq!(result.count(), 2);
    assert_eq!(queries.lock().unwrap().len(), 1);
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .update_on_target(
            QueryTarget::Database(&db),
            &filter,
            replacement.clone(),
            ProjectedManagerFilterInvocationControl::capture(
                QueryExecutionResourceLimits {
                    attribute_values: 1,
                    ..Default::default()
                },
                Default::default(),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(
        error
            .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write)
            .category(),
        ErrorCategory::ResourceLimit
    );
    assert_eq!(queries.lock().unwrap().len(), 1);
    let backend = MockBackend::new(vec![QueryResult::Documents(documents)]);
    let db = Database::with_backend(Box::new(backend), "filtered-update-identity");
    let transaction = db.transaction_context(TxType::Write).await.unwrap();
    let iid_filter = ProjectedManagerFilter::try_new(&installed, person)
        .unwrap()
        .try_and_iids(
            &installed,
            &[type_bridge_contract::id::Iid::new("0x10").unwrap()],
        )
        .unwrap();
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .update_on_target(
            QueryTarget::Transaction(&transaction),
            &iid_filter,
            replacement.clone(),
            control(),
        )
        .await
        .unwrap_err();
    let cause =
        error.into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write);
    assert_eq!(
        cause.code().as_str(),
        "projected_batch_update_identity_changed"
    );
    assert_eq!(transaction.commit_sdk().await.unwrap_err(), cause);
    transaction.rollback().await.unwrap();
    let backend = MockBackend::new(vec![QueryResult::Documents(vec![
        serde_json::json!({"_iid":"0x10", "_type":"person", "attributes":{"identifier":"Ada", "age":[40]}}),
    ])]);
    let db = Database::with_backend(Box::new(backend), "filtered-update-mapper");
    let transaction = db.transaction_context(TxType::Write).await.unwrap();
    let error = ProjectedManagerFilterExecutor::new(&installed)
        .update_on_target_mapped(
            QueryTarget::Transaction(&transaction),
            &filter,
            replacement.clone(),
            control(),
            |_| {
                Err::<(), _>(
                    type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic::internal_failure(
                    ),
                )
            },
        )
        .await
        .unwrap_err();
    let cause =
        error.into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write);
    assert_eq!(cause.code().as_str(), "internal_failure");
    assert_eq!(transaction.commit_sdk().await.unwrap_err(), cause);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn empty_iid_sets_are_match_none_without_opening_a_provider_transaction() {
    use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, TransactionOps};
    use type_bridge_orm::{
        OrmError, ProjectedCreate, ProjectedManagerFilterInvocationControl, QueryTarget, TxType,
    };
    struct NeverOpen;
    impl DriverBackend for NeverOpen {
        fn open_transaction(
            &self,
            _: &str,
            _: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            panic!("empty IID filters must not open a provider transaction");
        }
        fn is_open(&self) -> bool {
            true
        }
    }
    let installed = installed(BindingTarget::Rust);
    let person = type_id(TypeKind::Entity, "person");
    let empty = ProjectedManagerFilter::try_new(&installed, person.clone())
        .unwrap()
        .try_and_iids(&installed, &[])
        .unwrap();
    let mixed = empty
        .try_and(
            &installed,
            &token(&person, "age"),
            ProjectedManagerComparison::Ge,
            &long_value(&installed, "age", 18),
        )
        .unwrap();
    let replacement = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![(
            field(&person, "identifier"),
            vec![string_value(&installed, "identifier", "unused")],
        )],
        vec![],
    )
    .unwrap();
    let db = Database::with_backend(Box::new(NeverOpen), "match-none");
    let target = QueryTarget::Database(&db);
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let control =
        || ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default());
    for filter in [&empty, &mixed] {
        assert!(
            executor
                .all_on_target(target, filter, control())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            executor
                .first_on_target(target, filter, control())
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            executor
                .count_on_target(target, filter, control())
                .await
                .unwrap(),
            0
        );
        assert!(
            !executor
                .exists_on_target(target, filter, control())
                .await
                .unwrap()
        );
        executor
            .delete_on_target(target, filter, control())
            .await
            .unwrap();
        assert_eq!(
            executor
                .update_on_target(target, filter, replacement.clone(), control())
                .await
                .unwrap()
                .count(),
            0
        );
    }
}

#[tokio::test]
async fn subtype_iid_filter_preserves_lookup_bytes_and_concrete_identity() {
    use type_bridge_contract::id::Iid;
    use type_bridge_orm::session::backend::QueryResult;
    use type_bridge_orm::{ProjectedManagerFilterInvocationControl, QueryTarget};
    let installed = installed(BindingTarget::Rust);
    let person = type_id(TypeKind::Entity, "person");
    let document =
        serde_json::json!({"_iid":"0x10", "_type":"employee", "attributes":{"identifier":"Ada"}});
    let backend = MockBackend::new(vec![
        QueryResult::Documents(vec![document.clone()]),
        QueryResult::Documents(vec![document]),
    ]);
    let queries = backend.queries.clone();
    let db = Database::with_backend(Box::new(backend), "subtype-filter");
    let target = QueryTarget::Database(&db);
    let control =
        || ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default());
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let original = executor
        .get_by_iid_including_subtypes_on_target(target, &person, "0x10", control())
        .await
        .unwrap()
        .unwrap();
    let filter = ProjectedManagerFilter::try_new(&installed, person)
        .unwrap()
        .including_subtypes()
        .try_and_iid(&installed, &Iid::new("0x10").unwrap())
        .unwrap();
    let filtered = executor
        .first_on_target(target, &filter, control())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(filtered.type_id(), &type_id(TypeKind::Entity, "employee"));
    assert_eq!(original.type_id(), filtered.type_id());
    assert_eq!(original.iid(), filtered.iid());
    let observed = queries.lock().unwrap();
    assert_eq!(observed.len(), 2);
    assert_eq!(observed[0], observed[1]);
    assert!(observed[0].contains(" isa person"));
    assert!(!observed[0].contains(" isa! person"));
}

#[tokio::test]
async fn subtype_filters_refuse_mutations_without_provider_calls() {
    use type_bridge_orm::{ProjectedCreate, ProjectedManagerFilterInvocationControl, QueryTarget};
    let installed = installed(BindingTarget::Rust);
    let person = type_id(TypeKind::Entity, "person");
    let filter = ProjectedManagerFilter::try_new(&installed, person.clone())
        .unwrap()
        .including_subtypes();
    let backend = MockBackend::new(vec![]);
    let queries = backend.queries.clone();
    let db = Database::with_backend(Box::new(backend), "subtype-filter-refusal");
    let target = QueryTarget::Database(&db);
    let control =
        || ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default());
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let replacement = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![(
            field(&person, "identifier"),
            vec![string_value(&installed, "identifier", "unused")],
        )],
        vec![],
    )
    .unwrap();
    let errors = [
        executor
            .delete_on_target(target, &filter, control())
            .await
            .unwrap_err(),
        executor
            .update_on_target(target, &filter, replacement, control())
            .await
            .unwrap_err(),
    ];
    for error in errors {
        assert_eq!(
            error
                .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write)
                .code()
                .as_str(),
            "manager_filter_write_requires_exact_model"
        );
    }
    assert!(queries.lock().unwrap().is_empty());
}

#[tokio::test]
async fn canonical_reads_refuse_schema_targets_even_for_empty_iid_filters() {
    use type_bridge_contract::id::Iid;
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_orm::{ProjectedManagerFilterInvocationControl, QueryTarget, TxType};
    let installed = installed(BindingTarget::Rust);
    let base =
        ProjectedManagerFilter::try_new(&installed, type_id(TypeKind::Entity, "person")).unwrap();
    let backend = MockBackend::new(vec![]);
    let queries = backend.queries.clone();
    let db = Database::with_backend(Box::new(backend), "schema-filter-refusal");
    let transaction = db.transaction_context(TxType::Schema).await.unwrap();
    let target = QueryTarget::Transaction(&transaction);
    let executor = ProjectedManagerFilterExecutor::new(&installed);
    let control =
        || ProjectedManagerFilterInvocationControl::capture(Default::default(), Default::default());
    for filter in [
        base.try_and_iid(&installed, &Iid::new("0xa1").unwrap())
            .unwrap(),
        base.try_and_iids(&installed, &[]).unwrap(),
    ] {
        for result in [
            executor
                .all_on_target(target, &filter, control())
                .await
                .map(|_| ()),
            executor
                .first_on_target(target, &filter, control())
                .await
                .map(|_| ()),
            executor
                .count_on_target(target, &filter, control())
                .await
                .map(|_| ()),
            executor
                .exists_on_target(target, &filter, control())
                .await
                .map(|_| ()),
        ] {
            assert_eq!(
                result
                    .unwrap_err()
                    .into_diagnostic(SdkProviderOperation::Read)
                    .code()
                    .as_str(),
                "borrowed_target_not_read_only"
            );
        }
    }
    assert!(queries.lock().unwrap().is_empty());
    transaction.close().await.unwrap();
}
