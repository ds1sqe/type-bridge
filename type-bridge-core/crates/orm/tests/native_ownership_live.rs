//! Opt-in ownership and optional-pattern plan semantics against a live
//! TypeDB server.
#![cfg(feature = "typedb")]
use std::sync::Arc;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::PlanBuilder;
use type_bridge_contract::query_plan::QueryOperand;
use type_bridge_contract::schema::{DocumentId, OwnsFactId};
use type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint;
use type_bridge_contract::value::CanonicalValue;
use type_bridge_orm::session::backend::QueryResult;
use type_bridge_orm::session::staged::{PlanAnswer, TransactionOptions};
use type_bridge_orm::{ConnectOptions, Database, TxType};
use type_bridge_schema_compat::typeql_to_declared;

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn selective_unlink_keeps_other_values_and_shared_attribute() {
    let db = database("").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text =
                "define attribute score, value integer; entity account, owns score @card(0..);";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa account, has score 1, has score 2; $b isa account, has score 1;",
                TxType::Write,
            )
            .await
            .unwrap();
            let schema = typeql_to_declared(
                DocumentId::new("ownership-live.typeql").unwrap(),
                schema_text,
            )
            .unwrap();
            let owner_type = TypeId::new(TypeKind::Entity, "account").unwrap();
            let attribute = AttributeId::new("score").unwrap();
            let mut builder = PlanBuilder::new();
            let owner = builder.exact(owner_type.clone());
            let value = builder.field(owner, attribute.clone());
            let marker = builder.field(owner, attribute.clone());
            builder.compare(
                QueryOperand::Binding { binding: value },
                ValueComparator::Equal,
                QueryOperand::Literal {
                    value: CanonicalValue::Long(1),
                },
            );
            builder.compare(
                QueryOperand::Binding { binding: marker },
                ValueComparator::Equal,
                QueryOperand::Literal {
                    value: CanonicalValue::Long(2),
                },
            );
            builder.delete_field_value(
                owner,
                OwnsFactId::new(owner_type, attribute).unwrap(),
                value,
            );
            let plan = builder
                .build(
                    &schema,
                    ManagedSemanticSchemaFingerprint::compute(
                        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                        b"native-ownership-live",
                    )
                    .unwrap(),
                )
                .unwrap();
            assert_eq!(plan.statement_counts(), (0, 1));
            let mut tx = db.transaction(TransactionOptions::default());
            let answer = tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            assert_eq!(*answer.get().unwrap(), PlanAnswer::Matched(1));
            for (query, expected) in [
                ("match $a isa account, has score 2; select $a;", 1),
                ("match $a isa account, has score 1; select $a;", 1),
                (
                    "match $a isa account, has score 1, has score 2; select $a;",
                    0,
                ),
                ("match $v isa score; select $v;", 2),
            ] {
                let QueryResult::Rows(rows) = db.execute_raw(query, TxType::Read).await.unwrap()
                else {
                    panic!("rows");
                };
                assert_eq!(rows.len(), expected, "{query}");
            }
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

async fn database(suffix: &str) -> Arc<Database> {
    let name = format!(
        "{}{suffix}",
        std::env::var("TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE").unwrap()
    );
    let db = Arc::new(
        Database::connect_with_options(
            &std::env::var("TYPEDB_ADDRESS").unwrap(),
            &name,
            "admin",
            "password",
            {
                let mut options = ConnectOptions::default();
                options.http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap().parse().unwrap();
                options
            },
        )
        .await
        .unwrap(),
    );
    db.create_database().await.unwrap();
    db
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn explicit_isa_matches_abstract_attributes_owned_only_by_an_owner_subtype() {
    use type_bridge_contract::query_plan::TypeMatchMode;
    let db = database("_mode").await;
    let result = tokio::spawn({ let db = Arc::clone(&db); async move {
        let schema_text = "define attribute original @abstract, value string; attribute specialised, sub original; entity base; entity child, sub base, owns specialised;";
        db.execute_raw(schema_text, TxType::Schema).await.unwrap();
        db.execute_raw("insert $c isa child, has specialised \"value\";", TxType::Write).await.unwrap();
        let schema = typeql_to_declared(DocumentId::new("ownership-mode-live.typeql").unwrap(), schema_text).unwrap();
        for mode in [TypeMatchMode::Isa, TypeMatchMode::IsaExact] {
            let mut builder = PlanBuilder::new();
            let owner = builder.subtypes(TypeId::new(TypeKind::Entity, "base").unwrap());
            let value = builder.field_with_mode(owner, AttributeId::new("original").unwrap(), mode);
            builder.returning(vec![value]);
            let plan = builder.build(&schema, ManagedSemanticSchemaFingerprint::compute(SemanticProfileId::new("typedb-3.13.6/v1").unwrap(), b"ownership-mode-live").unwrap());
            if mode == TypeMatchMode::IsaExact {
                assert_eq!(plan.unwrap_err().code().as_str(), "query_plan_abstract_exact_ownership");
                continue;
            }
            let plan = plan.unwrap();
            assert_eq!(plan.statement_counts(), (1,0));
            let mut tx = db.transaction(TransactionOptions::default());
            let answer = tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            let PlanAnswer::Rows(rows) = &*answer.get().unwrap() else { panic!("rows"); };
            assert_eq!(rows.len(), 1);
            let QueryResult::Rows(direct) = db.execute_raw("match $o isa base, has original $v; select $v;", TxType::Read).await.unwrap() else { panic!("direct rows"); };
            assert_eq!(direct.len(), rows.len());
        }
    }}).await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn optional_bindings_answer_absent_when_their_pattern_does_not_match() {
    use type_bridge_contract::id::RoleId;
    let db = database("_optional").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text = "define attribute name, value string; entity account, owns name @key, plays membership:member; relation membership, relates member;";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa account, has name \"a\"; $b isa account, has name \"b\"; (member: $a) isa membership;",
                TxType::Write,
            )
            .await
            .unwrap();
            let schema = typeql_to_declared(
                DocumentId::new("optional-live.typeql").unwrap(),
                schema_text,
            )
            .unwrap();
            let mut builder = PlanBuilder::new();
            let account = builder.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
            let name = builder.field(account, AttributeId::new("name").unwrap());
            builder.optional();
            let membership = builder.exact(TypeId::new(TypeKind::Relation, "membership").unwrap());
            builder
                .links(membership, RoleId::new("membership", "member").unwrap(), account)
                .end()
                .returning(vec![name, membership]);
            let plan = builder
                .build(
                    &schema,
                    ManagedSemanticSchemaFingerprint::compute(
                        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                        b"optional-live",
                    )
                    .unwrap(),
                )
                .unwrap();
            let mut tx = db.transaction(TransactionOptions::default());
            let answer = tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            let PlanAnswer::Rows(rows) = &*answer.get().unwrap() else {
                panic!("rows");
            };
            // An absent optional binding is an explicit null column.
            let mut present: Vec<_> = rows
                .iter()
                .map(|row| {
                    let name = row["account_name"]["value"].as_str().unwrap().to_owned();
                    (name, row.get("membership").map(|cell| !cell.is_null()))
                })
                .collect();
            present.sort();
            assert_eq!(
                present,
                [("a".to_owned(), Some(true)), ("b".to_owned(), Some(false))]
            );
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn a_subtyped_relation_reached_through_links_matches_its_subtypes() {
    use type_bridge_contract::id::RoleId;
    use type_bridge_contract::query_steps::{Thing, plan};
    use type_bridge_orm::step_program::StepProgram;
    let db = database("_subtyped_links").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text = "define attribute name, value string; entity account, owns name @key, plays purchase:buyer; \
                relation purchase, relates buyer; relation rush sub purchase;";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            // Alice bought a purchase, Danial a rush, Noor nothing.
            db.execute_raw(
                "insert $alice isa account, has name \"alice\"; $danial isa account, has name \"danial\"; $noor isa account, has name \"noor\"; \
                 (buyer: $alice) isa purchase; (buyer: $danial) isa rush;",
                TxType::Write,
            )
            .await
            .unwrap();
            let schema = typeql_to_declared(
                DocumentId::new("subtyped-links-live.typeql").unwrap(),
                schema_text,
            )
            .unwrap();
            let account_t = TypeId::new(TypeKind::Entity, "account").unwrap();
            let purchase_t = TypeId::new(TypeKind::Relation, "purchase").unwrap();
            let name_a = AttributeId::new("name").unwrap();
            let buyer = RoleId::new("purchase", "buyer").unwrap();
            let semantics = ManagedSemanticSchemaFingerprint::compute(
                SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                b"subtyped-links-live",
            )
            .unwrap();
            let run = |builder: PlanBuilder| {
                let db = Arc::clone(&db);
                let plan = builder.build(&schema, semantics.clone()).unwrap();
                async move {
                    let mut tx = db.transaction(TransactionOptions::default());
                    let answer = tx.stage_plan(&plan).unwrap();
                    tx.commit().await.unwrap();
                    (*answer.get().unwrap()).clone()
                }
            };
            let names = |rows: &[serde_json::Value], column: Option<&str>| {
                let mut names: Vec<_> = rows
                    .iter()
                    .map(|row| {
                        let name = row["account_name"]["value"].as_str().unwrap().to_owned();
                        (name, column.map(|column| !row[column].is_null()))
                    })
                    .collect();
                names.sort();
                names
            };

            // Required: both buyers, the rush one included.
            let mut builder = PlanBuilder::new();
            let account = builder.exact(account_t.clone());
            let name = builder.field(account, name_a.clone());
            let purchase = builder.subtypes(purchase_t.clone());
            builder
                .links(purchase, buyer.clone(), account)
                .returning(vec![name]);
            let PlanAnswer::Rows(rows) = run(builder).await else {
                panic!("rows");
            };
            assert_eq!(
                names(&rows, None),
                [("alice".to_owned(), None), ("danial".to_owned(), None)]
            );

            // Optional: Danial's rush is present, only Noor has none.
            let mut builder = PlanBuilder::new();
            let account = builder.exact(account_t.clone());
            let name = builder.field(account, name_a.clone());
            builder.optional();
            let purchase = builder.subtypes(purchase_t.clone());
            builder
                .links(purchase, buyer.clone(), account)
                .end()
                .returning(vec![name, purchase]);
            let PlanAnswer::Rows(rows) = run(builder).await else {
                panic!("rows");
            };
            assert_eq!(
                names(&rows, Some("purchase")),
                [
                    ("alice".to_owned(), Some(true)),
                    ("danial".to_owned(), Some(true)),
                    ("noor".to_owned(), Some(false))
                ]
            );

            // Negated, with the relation matched outside the negation: of the
            // six purchase-account pairs, only the two linked ones drop.
            let mut builder = PlanBuilder::new();
            let account = builder.exact(account_t.clone());
            let purchase = builder.subtypes(purchase_t.clone());
            builder
                .cross(account, purchase)
                .not()
                .links(purchase, buyer.clone(), account)
                .end()
                .count();
            assert_eq!(run(builder).await, PlanAnswer::Count(4));

            // A fetched subtyped relation collects its players and keeps its type.
            let mut builder = PlanBuilder::new();
            let account = builder.exact(account_t.clone());
            let purchase = builder.subtypes(purchase_t.clone());
            builder
                .links(purchase, buyer.clone(), account)
                .fetch(purchase, vec![buyer.clone()]);
            let PlanAnswer::Documents(documents) = run(builder).await else {
                panic!("documents");
            };
            let mut types: Vec<_> = documents
                .iter()
                .map(|document| {
                    (
                        document["_type"].as_str().unwrap().to_owned(),
                        document["_role_0_players"].as_array().map_or(0, Vec::len),
                    )
                })
                .collect();
            types.sort();
            assert_eq!(types, [("purchase".to_owned(), 1), ("rush".to_owned(), 1)], "{documents:?}");

            // The step core records the same shape.
            let authority = type_bridge_orm::plan_authority::QueryAuthority::from_declared_bytes(
                &type_bridge_contract::schema::encode_declared_schema(&schema).unwrap(),
                "subtyped-links-live",
                "typedb-3.13.6/v1",
            )
            .unwrap();
            let count = |steps| {
                let db = Arc::clone(&db);
                let program = StepProgram::without_models(&authority, steps).unwrap();
                async move {
                    db.read_step(&program, Default::default())
                        .await
                        .unwrap()
                        .to_json()["value"]
                        .clone()
                }
            };
            let account = Thing::exact(account_t);
            let purchase = Thing::subtypes(purchase_t);
            let bought = purchase.and(purchase.links(buyer.clone(), &account));
            assert_eq!(
                count(plan(&[bought.step(), account.step()]).count().record().unwrap()).await,
                2
            );
            // Only Noor bought nothing, not even a rush.
            let unlinked = account.and(purchase.links(buyer, &account).not());
            assert_eq!(count(unlinked.step().count().record().unwrap()).await, 1);
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn step_columns_of_a_subtyped_relation_answer_its_subtypes() {
    use type_bridge_contract::id::RoleId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::query_plan::OrderDirection;
    use type_bridge_contract::query_steps::{Column, Thing, select};
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
    let db = database("_subtyped_columns").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            db.execute_raw(
                "define attribute name, value string; entity account, owns name @key, plays purchase:buyer, \
                 plays purchase:seller; relation purchase, relates buyer, relates seller; relation rush sub purchase;",
                TxType::Schema,
            )
            .await
            .unwrap();
            // Alice bought a purchase, Danial a rush, Noor nothing.
            db.execute_raw(
                "insert $alice isa account, has name \"alice\"; $danial isa account, has name \"danial\"; $noor isa account, has name \"noor\"; \
                 (buyer: $alice) isa purchase; (buyer: $danial) isa rush;",
                TxType::Write,
            )
            .await
            .unwrap();
            let documents = SchemaDocumentSet::parse([(
                DocumentId::new("subtyped-columns.yaml").unwrap(),
                "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n\
                 entities:\n  account:\n    owns:\n      name: { key: true }\n\
                 relations:\n  purchase:\n    relates: { buyer: {}, seller: {} }\n  rush: { sub: purchase }\n\
                 plays:\n  account:\n    purchase:\n      buyer: {}\n      seller: {}\n",
            )])
            .unwrap();
            let resolved = resolve(
                &normalize_documents(&documents).unwrap(),
                &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            )
            .unwrap();
            let installed = type_bridge_orm::InstalledRuntimeProjection::try_new(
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
            let registry = installed.manager_registry().unwrap();
            let account = Thing::exact(TypeId::new(TypeKind::Entity, "account").unwrap());
            let purchase_t = TypeId::new(TypeKind::Relation, "purchase").unwrap();
            let buyer = RoleId::new("purchase", "buyer").unwrap();
            let bought = Thing::subtypes(purchase_t.clone());
            let bought = bought.and(bought.links(buyer.clone(), &account));
            let listed = Thing::subtypes(purchase_t);
            let listed = listed.and(listed.links(buyer, &account));
            let read = |columns: Vec<Column>| {
                let registry = Arc::clone(&registry);
                let db = Arc::clone(&db);
                let read = select(columns).sort(vec![(
                    account.field(AttributeId::new("name").unwrap()),
                    OrderDirection::Ascending,
                )]);
                async move {
                    let program = StepProgram::new(registry, read.record().unwrap()).unwrap();
                    let outcome = db.read_step(&program, Default::default()).await.unwrap();
                    let StepOutcome::Models(models) = outcome else {
                        panic!("rows of models, not {outcome:?}");
                    };
                    // Per row: the optional and the collected members.
                    (0..models.row_count())
                        .map(|row| {
                            (
                                models.optionals().first().map(|column| column.members(row).len()),
                                models.collections().first().map(|column| column.members(row).len()),
                            )
                        })
                        .collect::<Vec<_>>()
                }
            };
            // Required: Danial's rush keeps its row.
            assert_eq!(
                read(vec![Column::Model(account.clone()), Column::Model(bought.clone())]).await,
                [(None, None), (None, None)]
            );
            // Optional: Danial's rush is present; only Noor has none.
            assert_eq!(
                read(vec![Column::Model(account.clone()), Column::Optional(bought)]).await,
                [(Some(1), None), (Some(1), None), (Some(0), None)]
            );
            // Collected: Danial collects his rush; only Noor collects none.
            assert_eq!(
                read(vec![Column::Model(account.clone()), Column::Collect(listed)]).await,
                [(None, Some(1)), (None, Some(1)), (None, Some(0))]
            );
            // Read back after a write: making Noor every purchase's seller
            // answers the rush as a rush beside the purchase.
            let any = Thing::subtypes(TypeId::new(TypeKind::Relation, "purchase").unwrap());
            let noor = Thing::get(
                TypeId::new(TypeKind::Entity, "account").unwrap(),
                AttributeId::new("name").unwrap(),
                type_bridge_contract::query_steps::Value::literal(
                    type_bridge_contract::value::CanonicalValue::String(
                        type_bridge_contract::value::CanonicalString::new("noor").unwrap(),
                    ),
                ),
            );
            let linked = type_bridge_contract::query_steps::plan(&[
                any.step().link(&any, RoleId::new("purchase", "seller").unwrap(), &noor, false),
                select(vec![Column::Model(any.clone()), Column::Model(noor)]),
            ]);
            let program = StepProgram::new(Arc::clone(&registry), linked.record().unwrap()).unwrap();
            let outcome = db.write_step(&program, Default::default()).await.unwrap();
            let rows = type_bridge_orm::step_rows::step_rows(
                &program,
                &outcome,
                Some(type_bridge_orm::step_rows::RowModels {
                    installed: &installed,
                    registry: &registry,
                    origin: type_bridge_orm::ProjectedQueryOrigin::for_database(&db),
                }),
            )
            .unwrap()["rows"]
                .clone();
            let mut labels: Vec<String> = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[0][0].as_str().unwrap().to_owned())
                .collect();
            labels.sort();
            assert_eq!(labels, ["purchase", "rush"]);
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn a_count_over_several_input_rows_counts_each_row() {
    use type_bridge_contract::value::{CanonicalString, ValueTypeTag};
    let db = database("_rows").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text = "define attribute name, value string; entity account, owns name;";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa account, has name \"a\"; $b isa account, has name \"b\";",
                TxType::Write,
            )
            .await
            .unwrap();
            let schema =
                typeql_to_declared(DocumentId::new("rows-live.typeql").unwrap(), schema_text)
                    .unwrap();
            let mut builder = PlanBuilder::new();
            let floor = builder.input("floor", ValueTypeTag::String, false);
            let account = builder.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
            let name = builder.field(account, AttributeId::new("name").unwrap());
            builder.compare(
                QueryOperand::Binding { binding: name },
                ValueComparator::GreaterOrEqual,
                QueryOperand::Input { column: floor },
            );
            for floor in ["a", "b"] {
                builder.row(vec![Some(CanonicalValue::String(
                    CanonicalString::new(floor).unwrap(),
                ))]);
            }
            builder.count();
            let plan = builder
                .build(
                    &schema,
                    ManagedSemanticSchemaFingerprint::compute(
                        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                        b"rows-live",
                    )
                    .unwrap(),
                )
                .unwrap();
            let mut tx = db.transaction(TransactionOptions::default());
            let answer = tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            // "a" matches a and b, "b" matches b: three rows, as streamed.
            assert_eq!(*answer.get().unwrap(), PlanAnswer::Count(3));
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn a_window_before_an_update_writes_only_its_rows_and_counts_them() {
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm};
    let db = database("_window").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text = "define attribute sku, value string; attribute stock, value integer; entity item, owns sku @key, owns stock;";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa item, has sku \"a\", has stock 0; $b isa item, has sku \"b\", has stock 0; $c isa item, has sku \"c\", has stock 5;",
                TxType::Write,
            )
            .await
            .unwrap();
            let schema =
                typeql_to_declared(DocumentId::new("window-live.typeql").unwrap(), schema_text)
                    .unwrap();
            let item = TypeId::new(TypeKind::Entity, "item").unwrap();
            let mut builder = PlanBuilder::new();
            let thing = builder.exact(item.clone());
            let sku = builder.field(thing, AttributeId::new("sku").unwrap());
            let stock = builder.field(thing, AttributeId::new("stock").unwrap());
            // Item.where(stock == 0).sort(sku).limit(1).set(stock=10).count()
            builder
                .compare(
                    QueryOperand::Binding { binding: stock },
                    ValueComparator::Equal,
                    QueryOperand::Literal {
                        value: CanonicalValue::Long(0),
                    },
                )
                .sort(vec![OrderTerm::new(sku, OrderDirection::Ascending)])
                .limit(1)
                .update(
                    thing,
                    OwnsFactId::new(item, AttributeId::new("stock").unwrap()).unwrap(),
                    QueryOperand::Literal {
                        value: CanonicalValue::Long(10),
                    },
                )
                .count();
            let plan = builder
                .build(
                    &schema,
                    ManagedSemanticSchemaFingerprint::compute(
                        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                        b"window-live",
                    )
                    .unwrap(),
                )
                .unwrap();
            let mut tx = db.transaction(TransactionOptions::default());
            let answer = tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            // One row was in the window; the server counted it.
            assert_eq!(*answer.get().unwrap(), PlanAnswer::Matched(1));
            for (query, expected) in [
                ("match $i isa item, has sku \"a\", has stock 10; select $i;", 1),
                ("match $i isa item, has sku \"b\", has stock 0; select $i;", 1),
                ("match $i isa item, has stock 10; select $i;", 1),
            ] {
                let QueryResult::Rows(rows) = db.execute_raw(query, TxType::Read).await.unwrap()
                else {
                    panic!("rows");
                };
                assert_eq!(rows.len(), expected, "{query}");
            }
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn step_comparisons_of_a_multi_valued_attribute_read_two_values() {
    use type_bridge_contract::query_steps::{Thing, Value};
    use type_bridge_contract::value::CanonicalString;
    use type_bridge_orm::step_program::{StepOutcome, StepProgram};
    let db = database("_steps_tags").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text =
                "define attribute name, value string; attribute tag, value string; entity post, owns name @key, owns tag @card(0..);";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa post, has name \"both\", has tag \"red\", has tag \"sale\"; $b isa post, has name \"red\", has tag \"red\";",
                TxType::Write,
            )
            .await
            .unwrap();
            let declared =
                typeql_to_declared(DocumentId::new("steps-tags.typeql").unwrap(), schema_text)
                    .unwrap();
            let authority = type_bridge_orm::plan_authority::QueryAuthority::from_declared_bytes(
                &type_bridge_contract::schema::encode_declared_schema(&declared).unwrap(),
                "steps-tags",
                "typedb-3.13.6/v1",
            )
            .unwrap();
            let tag = |value: &str| {
                Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()))
            };
            let post = Thing::exact(TypeId::new(TypeKind::Entity, "post").unwrap());
            // One handle is one value; each comparison takes its own.
            let tags = || post.field(AttributeId::new("tag").unwrap());
            let both = post
                .and(tags().compare(ValueComparator::Equal, &tag("red")))
                .and(tags().compare(ValueComparator::Equal, &tag("sale")));
            let program =
                StepProgram::without_models(&authority, both.step().count().record().unwrap())
                    .unwrap();
            let outcome = db
                .read_step(&program, Default::default())
                .await
                .unwrap();
            // Only the post tagged both red and sale.
            assert!(matches!(outcome, StepOutcome::Count(1)), "{outcome:?}");
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn step_reduces_count_rows_and_writes_run_once_per_match() {
    use type_bridge_contract::id::RoleId;
    use type_bridge_contract::query_plan::Reducer;
    use type_bridge_contract::query_steps::{Step, Thing, Value, plan};
    use type_bridge_contract::value::CanonicalString;
    use type_bridge_orm::step_program::StepProgram;
    let db = database("_steps_counts").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text = "define attribute id, value string; attribute tag, value string; attribute hits, value integer; \
                entity account, owns id @key, owns tag @card(0..), owns hits, plays purchase:buyer; \
                entity item, owns id @key, plays purchase:item; relation purchase, relates buyer, relates item;";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa account, has id \"alice\", has tag \"gold\", has tag \"student\", has tag \"newsletter\"; \
                 $b isa account, has id \"danial\"; \
                 $i isa item, has id \"pen\"; $j isa item, has id \"mug\"; $k isa item, has id \"coke\"; \
                 (buyer: $a, item: $i) isa purchase; (buyer: $a, item: $j) isa purchase; (buyer: $a, item: $k) isa purchase; \
                 (buyer: $b, item: $i) isa purchase;",
                TxType::Write,
            )
            .await
            .unwrap();
            let declared =
                typeql_to_declared(DocumentId::new("steps-counts.typeql").unwrap(), schema_text)
                    .unwrap();
            let authority = type_bridge_orm::plan_authority::QueryAuthority::from_declared_bytes(
                &type_bridge_contract::schema::encode_declared_schema(&declared).unwrap(),
                "steps-counts",
                "typedb-3.13.6/v1",
            )
            .unwrap();
            let text = |value: &str| {
                Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()))
            };
            let account_t = TypeId::new(TypeKind::Entity, "account").unwrap();
            let account = Thing::exact(account_t.clone());
            let paid = Thing::exact(TypeId::new(TypeKind::Relation, "purchase").unwrap());
            let paid = paid.and(paid.links(RoleId::new("purchase", "buyer").unwrap(), &account));
            let id = account.field(AttributeId::new("id").unwrap());
            let run = |step: Step, write: bool| {
                let db = Arc::clone(&db);
                let program =
                    StepProgram::without_models(&authority, step.record().unwrap()).unwrap();
                async move {
                    let outcome = if write {
                        db.write_step(&program, Default::default()).await
                    } else {
                        db.read_step(&program, Default::default()).await
                    };
                    outcome.unwrap().to_json()
                }
            };
            // Purchases per account: Alice bought a pen, a mug and a coke,
            // Danial a pen.
            let per_account = run(
                paid.step()
                    .reduce(vec![id.clone()], vec![(Reducer::Count, None)]),
                false,
            )
            .await;
            let mut counts = per_account["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row.to_string())
                .collect::<Vec<_>>();
            counts.sort();
            assert_eq!(counts.len(), 2, "{per_account}");
            assert!(
                counts.iter().any(|row| row.contains("\"alice\"") && row.contains('3'))
                    && counts.iter().any(|row| row.contains("\"danial\"") && row.contains('1')),
                "{per_account}"
            );
            // A count and a count reduce of the same step agree: a row per
            // purchase, four.
            let buyers = plan(&[paid.step(), account.step()]);
            assert_eq!(run(buyers.count(), false).await["value"], 4);
            let reduced = run(buyers.reduce(vec![], vec![(Reducer::Count, None)]), false).await;
            assert!(reduced["rows"][0].to_string().contains("4"), "{reduced}");
            let alice = Thing::get(
                account_t.clone(),
                AttributeId::new("id").unwrap(),
                text("alice"),
            );
            let tag = || alice.field(AttributeId::new("tag").unwrap());
            let tagged = alice
                .and(tag().compare(ValueComparator::NotEqual, &text("banned")))
                .and(tag().compare(ValueComparator::NotEqual, &text("closed")));
            let hits = vec![(
                OwnsFactId::new(account_t, AttributeId::new("hits").unwrap()).unwrap(),
                Value::literal(CanonicalValue::Long(0)),
            )];
            // Each handle reads its own tag of Alice's three, so her one
            // account is 3 x 3 = nine rows, and the set runs on each.
            assert_eq!(run(tagged.step().count(), false).await["value"], 9);
            assert_eq!(run(tagged.set(hits).count(), true).await["value"], 9);
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn step_writes_run_once_per_match_of_what_they_read_through_windows() {
    use type_bridge_contract::id::RoleId;
    use type_bridge_contract::query_steps::{Step, Thing, Value, insert, plan};
    use type_bridge_contract::value::CanonicalString;
    use type_bridge_orm::step_program::StepProgram;
    let db = database("_steps_windows").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text = "define attribute id, value string; attribute tag, value string; attribute hits, value integer; attribute note-id, value string; \
                entity account, owns id @key, owns tag @card(0..), owns hits, plays membership:member, plays note:owner; \
                relation membership, relates member; relation note, relates owner, owns note-id; entity log, owns note-id;";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa account, has id \"alice\", has tag \"gold\", has tag \"student\", has tag \"newsletter\"; $b isa account, has id \"danial\"; \
                 (member: $a) isa membership; (member: $a) isa membership; (member: $a) isa membership; (member: $b) isa membership;",
                TxType::Write,
            )
            .await
            .unwrap();
            let declared =
                typeql_to_declared(DocumentId::new("steps-windows.typeql").unwrap(), schema_text)
                    .unwrap();
            let authority = type_bridge_orm::plan_authority::QueryAuthority::from_declared_bytes(
                &type_bridge_contract::schema::encode_declared_schema(&declared).unwrap(),
                "steps-windows",
                "typedb-3.13.6/v1",
            )
            .unwrap();
            let text = |value: &str| {
                Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()))
            };
            let account_t = TypeId::new(TypeKind::Entity, "account").unwrap();
            let membership = Thing::exact(TypeId::new(TypeKind::Relation, "membership").unwrap());
            let member = RoleId::new("membership", "member").unwrap();
            let write = |step: Step| {
                let db = Arc::clone(&db);
                let program =
                    StepProgram::without_models(&authority, step.record().unwrap()).unwrap();
                async move {
                    db.write_step(&program, Default::default())
                        .await
                        .unwrap()
                        .to_json()
                }
            };
            let count = |query: &'static str| {
                let db = Arc::clone(&db);
                async move {
                    match db.execute_raw(query, TxType::Read).await.unwrap() {
                        QueryResult::Rows(rows) => rows.len(),
                        other => panic!("rows: {other:?}"),
                    }
                }
            };
            // Alice is in three memberships: the set runs once per row, and
            // the window of five and the count see the three rows, as TypeDB
            // answers them.
            let alice = Thing::get(
                account_t.clone(),
                AttributeId::new("id").unwrap(),
                text("alice"),
            );
            let alice = alice.and(membership.links(member.clone(), &alice));
            let hits = vec![(
                OwnsFactId::new(account_t.clone(), AttributeId::new("hits").unwrap()).unwrap(),
                Value::literal(CanonicalValue::Long(7)),
            )];
            assert_eq!(write(alice.set(hits).limit(5).count()).await["value"], 3);
            // One note per member account row: Alice, in three memberships,
            // gets three notes and Danial one.
            let account = Thing::exact(account_t.clone());
            let member_account = account.and(membership.links(member, &account));
            let (noted, _) = insert(
                TypeId::new(TypeKind::Relation, "note").unwrap(),
                vec![],
                vec![(RoleId::new("note", "owner").unwrap(), account.clone())],
            );
            assert_eq!(
                write(plan(&[member_account.step(), noted]).limit(5).count()).await["value"],
                4
            );
            assert_eq!(count("match $n isa note; select $n;").await, 4);
            // An insert that reads no matched thing runs once per row: once
            // per tag of Alice that is not "banned", three logs.
            let tagged = Thing::get(account_t, AttributeId::new("id").unwrap(), text("alice"));
            let tagged = tagged.and(
                tagged
                    .field(AttributeId::new("tag").unwrap())
                    .compare(ValueComparator::NotEqual, &text("banned")),
            );
            let (logged, _) = insert(
                TypeId::new(TypeKind::Entity, "log").unwrap(),
                vec![(
                    OwnsFactId::new(
                        TypeId::new(TypeKind::Entity, "log").unwrap(),
                        AttributeId::new("note-id").unwrap(),
                    )
                    .unwrap(),
                    text("tag-review"),
                )],
                vec![],
            );
            assert_eq!(write(plan(&[tagged.step(), logged]).count()).await["value"], 3);
            assert_eq!(count("match $l isa log; select $l;").await, 3);
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}

/// A `select` drops the plan's inputs: a later stage reads them through a
/// forward the `select` keeps, the plan's own or one the lowering adds. A
/// re-match reads an IID input, from one given row or two, and a write
/// after the `select` reads its value through the plan's forward.
#[tokio::test]
#[ignore = "requires TYPE_BRIDGE_OWNERSHIP_LIVE_DATABASE and TYPEDB_ADDRESS"]
async fn inputs_after_a_select_are_read_through_a_forward() {
    use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
    use type_bridge_contract::query_plan::{
        Expr, InputColumn, InputColumnId, InputRow, Operation, Pattern, PlanSpec, QueryOutput,
        QueryPattern, QueryPlan, Set, Stage, WriteReturns,
    };
    use type_bridge_contract::value::{CanonicalString, ValueTypeTag};
    let db = database("_forwards").await;
    let result = tokio::spawn({
        let db = Arc::clone(&db);
        async move {
            let schema_text = "define attribute item-id, value string; attribute stock, value integer; \
                entity item, owns item-id @key, owns stock;";
            db.execute_raw(schema_text, TxType::Schema).await.unwrap();
            db.execute_raw(
                "insert $a isa item, has item-id \"I1\", has stock 1; $b isa item, has item-id \"I2\", has stock 1;",
                TxType::Write,
            )
            .await
            .unwrap();
            let declared =
                typeql_to_declared(DocumentId::new("forwards.typeql").unwrap(), schema_text)
                    .unwrap();
            let semantics = ManagedSemanticSchemaFingerprint::compute(
                SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                b"native-ownership-live",
            )
            .unwrap();
            let item = TypeId::new(TypeKind::Entity, "item").unwrap();
            let id = |n| BindingId::new(n).unwrap();
            let binding = |n, name: &str| AssertionBinding::new(id(n), QueryVariable::new(name).unwrap());
            let text = |value: &str| CanonicalValue::String(CanonicalString::new(value).unwrap());
            let isa = |n| {
                Pattern::Read(QueryPattern::Isa {
                    binding: id(n),
                    include_subtypes: false,
                    type_id: item.clone(),
                })
            };
            let iids = match db
                .execute_raw(
                    "match $i isa item; select $i;",
                    TxType::Read,
                )
                .await
                .unwrap()
            {
                QueryResult::Rows(rows) => {
                    let mut iids = rows
                        .iter()
                        .map(|row| row.to_string())
                        .map(|row| {
                            let start = row.find("0x").expect("an IID");
                            row[start..]
                                .chars()
                                .take_while(|c| c.is_ascii_hexdigit() || *c == 'x')
                                .collect::<String>()
                        })
                        .collect::<Vec<_>>();
                    iids.sort();
                    iids
                }
                other => panic!("rows: {other:?}"),
            };
            // An IID input in a re-match, with no forward in the plan.
            let rematch = |rows: Vec<&str>| {
                QueryPlan::new(
                    PlanSpec {
                        bindings: vec![binding(0, "i"), binding(1, "j")],
                        inputs: vec![InputColumn::new(
                            InputColumnId::new(0),
                            QueryVariable::new("p").unwrap(),
                            ValueTypeTag::String,
                            false,
                        )],
                        given_rows: Some(
                            rows.into_iter()
                                .map(|iid| InputRow::new(vec![Some(text(iid))]))
                                .collect(),
                        ),
                        operation: Operation::Rows,
                        pipeline: vec![
                            Stage::Match {
                                patterns: vec![isa(0)],
                            },
                            Stage::Select {
                                bindings: vec![id(0)],
                            },
                            Stage::Distinct,
                            Stage::Match {
                                patterns: vec![
                                    isa(1),
                                    Pattern::Read(QueryPattern::Iid {
                                        binding: id(1),
                                        iid: QueryOperand::Input {
                                            column: InputColumnId::new(0),
                                        },
                                    }),
                                ],
                            },
                            Stage::Select {
                                bindings: vec![id(1)],
                            },
                            Stage::Distinct,
                        ],
                        output: QueryOutput::Rows {
                            columns: vec![id(1)],
                        },
                        managed_semantics: semantics.clone(),
                        functions: vec![],
                    },
                    &declared,
                )
                .unwrap()
            };
            for (rows, expected) in [(vec![iids[0].as_str()], 1), (vec![&iids[0], &iids[1]], 2)] {
                let plan = rematch(rows);
                let mut tx = db.transaction(TransactionOptions::default());
                let answer = tx.stage_plan(&plan).unwrap();
                tx.commit().await.unwrap();
                match answer.get().unwrap().as_ref() {
                    PlanAnswer::Rows(rows) => assert_eq!(rows.len(), expected, "{rows:?}"),
                    other => panic!("rows: {other:?}"),
                }
            }
            // A write after the `select` reads its value through the plan's
            // own forward.
            let update = QueryPlan::new(
                PlanSpec {
                    bindings: vec![binding(0, "i"), binding(1, "key"), binding(2, "fwd")],
                    inputs: vec![InputColumn::new(
                        InputColumnId::new(0),
                        QueryVariable::new("level").unwrap(),
                        ValueTypeTag::Long,
                        false,
                    )],
                    given_rows: Some(vec![InputRow::new(vec![Some(CanonicalValue::Long(7))])]),
                    operation: Operation::Write {
                        returns: WriteReturns::Matched,
                    },
                    pipeline: vec![
                        Stage::Match {
                            patterns: vec![
                                isa(0),
                                Pattern::Read(QueryPattern::Has {
                                    owner: id(0),
                                    attribute: id(1),
                                    attribute_id: AttributeId::new("item-id").unwrap(),
                                }),
                                Pattern::Read(QueryPattern::Value {
                                    left: QueryOperand::Binding { binding: id(1) },
                                    comparator: ValueComparator::Equal,
                                    right: QueryOperand::Literal { value: text("I1") },
                                }),
                                Pattern::Let {
                                    binding: id(2),
                                    expr: Expr::Operand(QueryOperand::Input {
                                        column: InputColumnId::new(0),
                                    }),
                                },
                            ],
                        },
                        Stage::Select {
                            bindings: vec![id(0), id(2)],
                        },
                        Stage::Distinct,
                        Stage::Update {
                            sets: vec![Set::Field { optional: false,
                                owner: id(0),
                                field: OwnsFactId::new(item.clone(), AttributeId::new("stock").unwrap())
                                    .unwrap(),
                                operand: QueryOperand::Input {
                                    column: InputColumnId::new(0),
                                },
                            }],
                        },
                    ],
                    output: QueryOutput::Rows { columns: vec![] },
                    managed_semantics: semantics,
                    functions: vec![],
                },
                &declared,
            )
            .unwrap();
            let mut tx = db.transaction(TransactionOptions::default());
            let answer = tx.stage_plan(&update).unwrap();
            tx.commit().await.unwrap();
            assert_eq!(*answer.get().unwrap(), PlanAnswer::Matched(1));
            match db
                .execute_raw(
                    "match $i isa item, has item-id \"I1\", has stock 7; select $i;",
                    TxType::Read,
                )
                .await
                .unwrap()
            {
                QueryResult::Rows(rows) => assert_eq!(rows.len(), 1),
                other => panic!("rows: {other:?}"),
            }
        }
    })
    .await;
    db.delete_database().await.unwrap();
    result.unwrap();
}
