//! Read and write the same subtype family directly and through the staged route.
use super::{LivePolicy, STEP_SCOPE, TxType, staged_live};
use futures::FutureExt;
use serde_json::{Value as Json, json};
use type_bridge_contract::{
    fingerprint::SemanticProfileId,
    id::{AttributeId, TypeId, TypeKind},
    projection::{BindingTarget, ProjectionConfig, ProjectionHandler},
    query_plan::OrderDirection,
    query_steps::{Column, Step, Thing, select},
    schema::DocumentId,
};
use type_bridge_orm::{
    InstalledRuntimeProjection, ProjectedQueryOrigin,
    session::{
        database::Database,
        staged::{TransactionKind, TransactionOptions},
    },
    step_program::{StepError, StepProgram},
    step_rows::{RowModels, step_rows},
};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

const YAML: &str = "format: typebridge.schema/v2
attributes:
  code: {value: string}
  name: {value: string}
  score: {value: integer}
  nick: {value: string}
entities:
  party: {abstract: true, owns: {name: {}}}
  person: {sub: party, owns: {code: {key: true}, score: {}}}
  employee: {sub: person, owns: {nick: {}}}
  company: {sub: party}
";
const DEFINE: &str = "define attribute code, value string; attribute name, value string;
attribute score, value integer; attribute nick, value string; entity party @abstract, owns name;
entity person sub party, owns code @key, owns score; entity employee sub person, owns nick;
entity company sub party;";
const SEED: &str = r#"insert $a isa person, has code "A"; $b isa person, has code "B", has score 1;
$c isa employee, has code "C", has score 2; $d isa company;"#;

fn ty(name: &str) -> TypeId {
    TypeId::new(TypeKind::Entity, name).unwrap()
}
fn attr(name: &str) -> AttributeId {
    AttributeId::new(name).unwrap()
}

struct Route<'a> {
    db: &'a Database,
    proxy: Option<&'a staged_live::Proxy>,
    installed: &'a InstalledRuntimeProjection,
}

impl Route<'_> {
    fn transaction(&self, kind: TransactionKind) -> type_bridge_orm::session::staged::Transaction {
        let options = TransactionOptions::default().with_kind(kind);
        match self.proxy {
            Some(proxy) => proxy.transaction(options),
            None => self.db.transaction(options),
        }
    }

    async fn run(&self, step: Step, kind: TransactionKind) -> Result<Json, String> {
        let registry = self.installed.shared_match_registry().unwrap();
        let program = step
            .record()
            .and_then(|r| StepProgram::new(registry.clone(), r))
            .map_err(|d| d.code().as_str().to_owned())?;
        let mut tx = self.transaction(kind);
        let pending = program.stage(&mut tx, Default::default()).unwrap();
        tx.commit()
            .await
            .map_err(|e| e.diagnostic().code().as_str().to_owned())?;
        let outcome = pending.outcome().map_err(|e| match e {
            StepError::Answer(d) => d.code().as_str().to_owned(),
            other => format!("{other:?}"),
        })?;
        step_rows(
            &program,
            &outcome,
            Some(RowModels {
                installed: self.installed,
                registry: &registry,
                origin: ProjectedQueryOrigin::for_database(self.db),
            }),
        )
        .map_err(|e| e.code().as_str().to_owned())
    }
}

async fn each_route(check: impl AsyncFn(&Route<'_>)) {
    let docs = SchemaDocumentSet::parse([(DocumentId::new("family.yaml").unwrap(), YAML)]).unwrap();
    let declared = normalize_documents(&docs).unwrap();
    let resolved = resolve(
        &declared,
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
    let authority = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &type_bridge_schema::ManagedDeltaContext::new(
            type_bridge_contract::managed_scope::ManagedScopeId::new(STEP_SCOPE).unwrap(),
            SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            type_bridge_schema::schema_authority_capability_vocabulary(),
        ),
    )
    .unwrap();
    let installed = installed.with_schema_authority(&authority);
    let name = staged_live::database_name("step_family");
    let db = staged_live::connect(&name).await;
    db.create_database().await.unwrap();
    let result = std::panic::AssertUnwindSafe(async {
        db.execute_raw(DEFINE, TxType::Schema).await.unwrap();
        let proxy = staged_live::proxy_with(
            &name,
            LivePolicy {
                vouch: true,
                ..Default::default()
            },
            false,
            declared,
            STEP_SCOPE,
        )
        .await;
        for route in [None, Some(&proxy)] {
            db.execute_raw("match $p isa party; delete $p;", TxType::Write)
                .await
                .unwrap();
            db.execute_raw(SEED, TxType::Write).await.unwrap();
            check(&Route {
                db: &db,
                proxy: route,
                installed: &installed,
            })
            .await;
        }
    })
    .catch_unwind()
    .await;
    staged_live::drop_database(db).await;
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn sorting_preserves_the_rows_of_its_input() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator,
        query_steps::{ResultColumn, StepResult, Value},
        value::CanonicalValue,
    };
    each_route(async |r| {
        let p = Thing::subtypes(ty("person"));
        let sort = |s: Step| s.sort(vec![(p.field(attr("score")), OrderDirection::Ascending)]);
        let read = TransactionKind::Read;
        assert_eq!(
            r.run(sort(p.step()).count(), read).await.unwrap()["value"],
            3
        );
        let models = r.run(sort(p.step()), read).await.unwrap();
        assert_eq!(models["rows"].as_array().unwrap().len(), 3);
        let score = p.field(attr("score"));
        let filtered = p.and(score.compare(
            ValueComparator::Greater,
            &Value::literal(CanonicalValue::Long(1)),
        ));
        let filtered_models = sort(filtered.step());
        let rows = r.run(filtered_models, read).await.unwrap();
        assert_eq!(rows["rows"].as_array().unwrap().len(), 1);
        assert_eq!(rows["rows"][0][0][0], "employee");
        let selected = select(vec![Column::Value(filtered.field(attr("score")))]);
        assert_eq!(
            r.run(sort(selected), read).await.unwrap()["rows"],
            json!([["2"]])
        );
        let codes = sort(select(vec![Column::Value(p.field(attr("code")))]));
        assert_eq!(
            r.run(codes.limit(1), read).await.unwrap()["rows"],
            json!([["A"]])
        );
        let values = select(vec![Column::Value(score)]);
        let mut plain = r.run(values.clone(), read).await.unwrap()["rows"]
            .as_array()
            .unwrap()
            .clone();
        plain.sort_by_key(|row| row[0].as_str().unwrap().to_owned());
        let sorted = sort(values);
        assert_eq!(
            r.run(sorted.clone(), read).await.unwrap()["rows"],
            json!(plain)
        );
        assert_eq!(
            r.run(sorted.limit(1), read).await.unwrap()["rows"],
            json!([["1"]])
        );
        let code = p.field(attr("code"));
        let pair = select(vec![
            Column::Value(code.clone()),
            Column::Value(p.field(attr("score"))),
        ])
        .sort(vec![
            (code, OrderDirection::Ascending),
            (p.field(attr("score")), OrderDirection::Ascending),
        ]);
        let program = StepProgram::new(
            r.installed.manager_registry().unwrap(),
            pair.record().unwrap(),
        )
        .unwrap();
        assert_eq!(
            program.result(),
            &StepResult::Rows(vec![ResultColumn::Value { optional: false }; 2])
        );
        use type_bridge_contract::{query_plan::ArithOp, schema::OwnsFactId};
        let plus = Value::arith(
            ArithOp::Add,
            p.field(attr("score")),
            Value::literal(CanonicalValue::Long(1)),
        );
        assert_eq!(
            r.run(sort(select(vec![Column::Value(plus)])), read)
                .await
                .unwrap()["rows"],
            json!([["2"], ["3"]])
        );
        let field = OwnsFactId::new(ty("person"), attr("score")).unwrap();
        let absent = p.and(p.lacks(attr("score")));
        let write = |value| {
            sort(absent.step())
                .set(&absent, vec![(field.clone(), value)])
                .count()
        };
        assert_eq!(
            r.run(write(absent.field(attr("score"))), TransactionKind::Write)
                .await
                .unwrap()["value"],
            0
        );
        assert_eq!(
            r.run(
                write(Value::literal(CanonicalValue::Long(7))),
                TransactionKind::Write
            )
            .await
            .unwrap()["value"],
            1
        );
    })
    .await
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn aggregates_consume_the_window() {
    use type_bridge_contract::query_plan::Reducer;
    each_route(async |r| {
        let p = Thing::subtypes(ty("person"));
        let window = p
            .step()
            .sort(vec![(p.field(attr("code")), OrderDirection::Ascending)])
            .offset(1)
            .limit(1);
        let read = TransactionKind::Read;
        assert_eq!(r.run(window.count(), read).await.unwrap()["value"], 1);
        let count = || vec![(Reducer::Count, None)];
        assert_eq!(
            r.run(window.reduce(vec![], count()), read).await.unwrap()["rows"],
            json!([["1"]])
        );
        let sum = |s: Step| s.reduce(vec![], vec![(Reducer::Sum, Some(p.field(attr("score"))))]);
        let by_score = p
            .step()
            .sort(vec![(p.field(attr("score")), OrderDirection::Ascending)])
            .limit(2);
        let name =
            type_bridge_contract::schema::OwnsFactId::new(ty("party"), attr("name")).unwrap();
        let write = by_score.set(&p, vec![(name, p.field(attr("code")))]);
        let named = p.and(p.has(attr("name")));
        assert_eq!(
            r.run(sum(write.clone()), TransactionKind::Write)
                .await
                .unwrap_err(),
            "query_plan_step_field_presence"
        );
        assert_eq!(r.run(named.step().count(), read).await.unwrap()["value"], 0);
        assert_eq!(
            r.run(write.count(), TransactionKind::Write).await.unwrap()["value"],
            2
        );
        let codes = select(vec![Column::Value(named.field(attr("code")))])
            .sort(vec![(named.field(attr("code")), OrderDirection::Ascending)]);
        assert_eq!(
            r.run(codes, read).await.unwrap()["rows"],
            json!([["A"], ["B"]])
        );
        let present = p.and(p.has(attr("score")));
        let first = present
            .step()
            .sort(vec![(
                present.field(attr("code")),
                OrderDirection::Ascending,
            )])
            .limit(1);
        assert_eq!(
            r.run(sum(first), read).await.unwrap()["rows"],
            json!([["1"]])
        );
        assert_eq!(
            r.run(p.step().offset(1).reduce(vec![], count()), read)
                .await
                .unwrap()["rows"],
            json!([["2"]])
        );
        let grouped = r
            .run(window.reduce(vec![p.field(attr("code"))], count()), read)
            .await
            .unwrap();
        assert_eq!(grouped["rows"], json!([["B", "1"]]));
    })
    .await
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_failed_one_reports_its_check_in_read_and_write_transactions() {
    each_route(async |r| {
        for kind in [TransactionKind::Read, TransactionKind::Write] {
            let read = Thing::subtypes(ty("person")).step().one();
            assert_eq!(
                r.run(read, kind).await.unwrap_err(),
                "query_model_exactly_one",
                "proxy={} kind={kind:?}",
                r.proxy.is_some()
            );
        }
        // A cardinality check can follow a separate write in the same block.
        let registry = r.installed.manager_registry().unwrap();
        let program =
            |step: Step| StepProgram::new(registry.clone(), step.record().unwrap()).unwrap();
        let p = Thing::subtypes(ty("person"));
        let name =
            type_bridge_contract::schema::OwnsFactId::new(ty("party"), attr("name")).unwrap();
        let write = program(
            p.set(vec![(
                name,
                type_bridge_contract::query_steps::Value::literal(
                    super::text("tentative").unwrap(),
                ),
            )])
            .count(),
        );
        for column in [
            Column::Model(p.clone()),
            Column::Value(p.field(attr("code"))),
        ] {
            let mut tx = r.transaction(TransactionKind::Write);
            write.stage(&mut tx, Default::default()).unwrap();
            program(select(vec![column]).one())
                .stage(&mut tx, Default::default())
                .unwrap();
            assert_eq!(
                tx.commit().await.unwrap_err().diagnostic().code().as_str(),
                "query_model_exactly_one"
            );
            assert_eq!(
                staged_live::row_count(
                    r.db,
                    r#"match $p isa party, has name "tentative"; select $p;"#
                )
                .await,
                0
            );
        }
    })
    .await
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn writes_through_an_abstract_parent_answer_concrete_models() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId};
    each_route(async |r| {
        let p = Thing::subtypes(ty("party"));
        let name = OwnsFactId::new(ty("party"), attr("name")).unwrap();
        for (step, deleted) in [
            (
                p.set(vec![(name, Value::literal(super::text("new").unwrap()))]),
                false,
            ),
            (p.delete(), true),
        ] {
            let result = r.run(step, TransactionKind::Write).await.unwrap();
            let mut labels = Vec::new();
            for row in result["rows"].as_array().unwrap() {
                labels.push(row[0][0].as_str().unwrap());
                assert_eq!(row[0][2], deleted);
            }
            labels.sort_unstable();
            assert_eq!(labels, ["company", "employee", "person", "person"]);
        }
    })
    .await
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn type_tests_return_concrete_models() {
    each_route(async |r| {
        let p = Thing::subtypes(ty("person"));
        let employee = p.is(ty("employee"), false);
        for (condition, label, n) in [
            (employee.clone(), "employee", 1),
            (employee.not(), "person", 2),
        ] {
            let read = p.and(condition).step();
            assert_eq!(
                r.run(read.count(), TransactionKind::Read).await.unwrap()["value"],
                n
            );
            let rows = r.run(read, TransactionKind::Read).await.unwrap();
            assert_eq!(rows["rows"].as_array().unwrap().len(), n as usize);
            assert!(
                rows["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row[0][0] == label)
            );
        }
    })
    .await
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_keyed_subtype_writes_inherited_ownership() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId};
    each_route(async |r| {
        let p = Thing::get(
            ty("person"),
            attr("code"),
            Value::literal(super::text("A").unwrap()),
        );
        let name = OwnsFactId::new(ty("person"), attr("name")).unwrap();
        r.run(
            p.set(vec![(
                name,
                Value::literal(super::text("updated").unwrap()),
            )]),
            TransactionKind::Write,
        )
        .await
        .unwrap();
        let result = r
            .run(
                select(vec![Column::Value(p.field(attr("name")))]),
                TransactionKind::Read,
            )
            .await
            .unwrap();
        assert_eq!(result["rows"], json!([["updated"]]));
    })
    .await
}
