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
            let tags = post.field(AttributeId::new("tag").unwrap());
            let both = post
                .and(tags.compare(ValueComparator::Equal, &tag("red")))
                .and(tags.compare(ValueComparator::Equal, &tag("sale")));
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
