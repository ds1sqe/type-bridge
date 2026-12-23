//! Read and write the same subtype family directly and through the staged route.
use super::{LivePolicy, STEP_SCOPE, TxType, staged_live};
use futures::FutureExt;
use serde_json::{Value as Json, json};
use type_bridge_contract::{
    fingerprint::SemanticProfileId,
    id::{AttributeId, RoleId, TypeId, TypeKind},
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
  tag: {value: integer}
  nick: {value: string}
  cid: {value: string}
entities:
  party: {abstract: true, owns: {name: {}}}
  person: {sub: party, owns: {code: {key: true}, score: {}, tag: {card: {min: 0, max: 3}}}}
  employee: {sub: person, owns: {nick: {}}}
  contractor: {sub: person}
  organisation: {sub: party}
  company: {sub: organisation, owns: {cid: {key: true}, score: {}}}
relations:
  membership: {owns: {name: {}}, relates: {member: {}}}
  team: {sub: membership, relates: {leader: {}}}
  volunteer-team: {sub: team}
  employment: {sub: membership, relates: {employee: {as: member}}}
plays:
  person: {membership: [member], team: [leader], employment: [employee]}
functions:
  bonus:
    parameters: [{name: p, type: person}]
    returns: {scalar: integer}
    body:
      typeql: |-
        match
          $p has score $s;
          let $b = $s + 1;
        return first $b;
";
const DEFINE: &str = "define attribute code, value string; attribute name, value string;
attribute score, value integer; attribute tag, value integer; attribute nick, value string; entity party @abstract, owns name;
entity person sub party, owns code @key, owns score, owns tag @card(0..3); entity employee sub person, owns nick;
entity contractor sub person;
attribute cid, value string; entity organisation sub party; entity company sub organisation, owns cid @key, owns score; relation membership, relates member, owns name;
relation team sub membership, relates leader; relation volunteer-team sub team;
relation employment sub membership, relates employee as member;
person plays membership:member, plays team:leader, plays employment:employee;
fun bonus($p: person) -> integer:
match
  $p has score $s;
  let $b = $s + 1;
return first $b;";
const SEED: &str = r#"insert $a isa person, has code "A"; $b isa person, has code "B", has score 1;
$c isa employee, has code "C", has score 2; $d isa company, has cid "K";"#;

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
    async fn assert_duplicate_key(&self, step: Step) {
        let program = StepProgram::new(
            self.installed.shared_match_registry().unwrap(),
            step.record().unwrap(),
        )
        .unwrap();
        let mut tx = self.transaction(TransactionKind::Write);
        program.stage(&mut tx, Default::default()).unwrap();
        let error = tx.commit().await.unwrap_err().diagnostic();
        assert_eq!(error.code().as_str(), "provider_operation_failed");
        assert_eq!(error.failure().unwrap().code(), Some("CNT9"));
    }

    fn transaction(&self, kind: TransactionKind) -> type_bridge_orm::session::staged::Transaction {
        let options = TransactionOptions::default().with_kind(kind);
        match self.proxy {
            Some(proxy) => proxy.transaction(options),
            None => self.db.transaction(options),
        }
    }

    async fn transaction_with_ceiling(
        &self,
        ceiling: type_bridge_orm::QueryExecutionResourceLimits,
    ) -> type_bridge_orm::session::staged::Transaction {
        use std::sync::Arc;
        use type_bridge_orm::{
            DirectConnectionPolicy, ProxyQueryConnection, plan_authority::QueryAuthority,
        };

        if let Some(proxy) = self.proxy {
            let ad = proxy.advertisement.encode().unwrap();
            let authority = QueryAuthority::from_declared_bytes(
                &type_bridge_contract::schema::encode_declared_schema(&proxy.declared).unwrap(),
                STEP_SCOPE,
                "typedb-3.13.6/v1",
            )
            .unwrap();
            let connection =
                ProxyQueryConnection::with_exchange(ad.clone(), Arc::new(authority), ceiling)
                    .unwrap();
            let router = proxy.router.clone();
            connection
                .staged_transaction_with_exchange(
                    &ad,
                    Arc::new(move |body| {
                        let router = router.clone();
                        Box::pin(async move {
                            Ok(staged_live::call(&router, "POST", "/v3/staged", body).await)
                        })
                    }),
                    Default::default(),
                )
                .unwrap()
        } else {
            let policy = DirectConnectionPolicy::new(
                std::env::var("TYPEDB_ADDRESS").unwrap(),
                self.db.database_name(),
                "admin",
                "password",
            )
            .http_port(staged_live::connect_options().http_port)
            .answer_limits(ceiling);
            Database::connect_direct(self.installed, &policy, Default::default())
                .await
                .unwrap()
                .transaction(Default::default())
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
                origin: match self.proxy {
                    Some(_) => ProjectedQueryOrigin::remote_unbound(),
                    None => ProjectedQueryOrigin::for_database(self.db),
                },
            }),
        )
        .map_err(|e| e.code().as_str().to_owned())
    }
}

async fn each_route(check: impl AsyncFn(&Route<'_>)) {
    each_route_with_schema(DEFINE, check).await;
}

async fn each_route_with_schema(define: &str, check: impl AsyncFn(&Route<'_>)) {
    each_route_in(
        (YAML, define),
        ("match $p isa party; delete $p;", SEED),
        check,
    )
    .await;
}

/// The installed projection of a `yaml` schema and its declared form; no
/// database is needed to record or explain a statement against it.
fn projection(
    yaml: &str,
) -> (
    InstalledRuntimeProjection,
    type_bridge_contract::schema::DeclaredSchema,
) {
    let docs = SchemaDocumentSet::parse([(DocumentId::new("family.yaml").unwrap(), yaml)]).unwrap();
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
    (installed.with_schema_authority(&authority), declared)
}

/// Run `check` directly and through the proxy, on a database of the
/// `(yaml, define)` schema, emptied and seeded by `(reset, seed)` before
/// each route.
async fn each_route_in(
    (yaml, define): (&str, &str),
    (reset, seed): (&str, &str),
    check: impl AsyncFn(&Route<'_>),
) {
    let (installed, declared) = projection(yaml);
    let name = staged_live::database_name("step_family");
    let db = staged_live::connect(&name).await;
    db.create_database().await.unwrap();
    let result = std::panic::AssertUnwindSafe(async {
        db.execute_raw(define, TxType::Schema).await.unwrap();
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
            db.execute_raw(reset, TxType::Write).await.unwrap();
            db.execute_raw(seed, TxType::Write).await.unwrap();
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
async fn step_provider_refusal_names_the_statement_operation() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId};

    // The projection permits person.tag, but the database only declares tag.
    let define = DEFINE.replace(", owns tag @card(0..3)", "");
    each_route_with_schema(&define, async |r| {
        let person = Thing::exact(ty("person"));
        let tagged = person.and(person.has(attr("tag")));
        let name = OwnsFactId::new(ty("party"), attr("name")).unwrap();
        let mark = |who: &Thing| {
            who.set(vec![(
                name.clone(),
                Value::literal(super::text("marker").unwrap()),
            )])
            .count()
        };
        let program = |step: Step| {
            StepProgram::new(
                r.installed.shared_match_registry().unwrap(),
                step.record().unwrap(),
            )
            .unwrap()
        };
        let read = program(tagged.step().count());
        let write = program(mark(&tagged));
        let marker = program(mark(&person));
        for (kind, statement, operation) in [
            (TransactionKind::Read, &read, "read"),
            (TransactionKind::Write, &read, "read"),
            (TransactionKind::Write, &write, "write"),
        ] {
            let mut tx = r.transaction(kind);
            if kind == TransactionKind::Write {
                marker.stage(&mut tx, Default::default()).unwrap();
            }
            statement.stage(&mut tx, Default::default()).unwrap();
            let diagnostic = json!(tx.commit().await.unwrap_err().diagnostic().host_json());
            let index = usize::from(kind == TransactionKind::Write);
            let mut path = vec![json!({"kind": "index", "value": index})];
            if operation == "write" {
                path.push(json!({"kind": "type", "value": ty("party")}));
                path.push(json!({"kind": "field", "value": name}));
            }
            assert_eq!(diagnostic["path"], json!(path));
            assert_eq!(diagnostic["code"], "provider_operation_failed");
            assert_eq!(
                diagnostic["details"]["provider_code"],
                json!({"kind": "text", "value": "INF11"})
            );
            assert_eq!(
                diagnostic["details"]["operation"]["value"], operation,
                "{diagnostic}"
            );
            let marked = r#"match $p isa person, has name "marker"; select $p;"#;
            assert_eq!(super::row_count(r.db, marked).await, 0);
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_connection_ceiling_refuses_reads_and_rolls_back_writes() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId, value::CanonicalValue};
    use type_bridge_orm::QueryExecutionResourceLimits as Limits;

    each_route(async |r| {
        let person = Thing::exact(ty("person"));
        let write = person.set(vec![(
            OwnsFactId::new(ty("person"), attr("score")).unwrap(),
            Value::literal(CanonicalValue::Long(773)),
        )]);
        let bytes = |bytes| Limits {
            bytes,
            ..Default::default()
        };
        let statements = |n| Limits {
            statements: Some(n),
            ..Default::default()
        };
        let registry = r.installed.shared_match_registry().unwrap();
        let default = Limits::default();
        for (connection, step, repetitions, expected) in [
            (default, bytes(0), 1, "query_remote_limits"),
            (bytes(0), default, 1, "query_remote_limits"),
            (bytes(1), default, 1, "response_byte_limit"),
            (statements(0), default, 1, "statement_count_limit"),
            (statements(1), default, 2, "statement_count_limit"),
        ] {
            for operation in [person.step(), write.clone()] {
                let operations = if connection.statements.is_some() {
                    vec![operation.clone().count(), operation]
                } else {
                    vec![operation.count()]
                };
                for operation in operations {
                    let program =
                        StepProgram::new(registry.clone(), operation.record().unwrap()).unwrap();
                    let mut tx = r.transaction_with_ceiling(connection).await;
                    let pending = (0..repetitions)
                        .map(|_| program.stage(&mut tx, step).unwrap())
                        .collect::<Vec<_>>();
                    let error = tx.commit().await.unwrap_err().diagnostic();
                    assert_eq!(error.code().as_str(), expected);
                    for handle in pending {
                        let Err(StepError::Pending(error)) = handle.outcome() else {
                            panic!("expected a failed pending handle");
                        };
                        assert_eq!(error.diagnostic().unwrap().code().as_str(), expected);
                    }
                    assert_eq!(
                        super::row_count(r.db, "match $p isa person, has score 773; select $p;")
                            .await,
                        0
                    );
                }
            }
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_connection_statement_limit_counts_only_dispatched_hydration() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId, value::CanonicalValue};
    use type_bridge_orm::QueryExecutionResourceLimits as Limits;

    each_route(async |r| {
        let registry = r.installed.shared_match_registry().unwrap();
        let compile = |s: Step| StepProgram::new(registry.clone(), s.record().unwrap()).unwrap();
        let by_code = |code| {
            Thing::get(
                ty("person"),
                attr("code"),
                Value::literal(super::text(code).unwrap()),
            )
        };
        let person = by_code("B");
        let write = compile(
            person
                .set(vec![(
                    OwnsFactId::new(ty("person"), attr("score")).unwrap(),
                    Value::literal(CanonicalValue::Long(773)),
                )])
                .count(),
        );
        let count = compile(person.step().count());
        let found = compile(person.step());
        let missing = compile(by_code("missing").step());
        let limit = |n| Limits {
            statements: Some(n),
            ..Default::default()
        };
        let changed = "match $p isa person, has score 773; select $p;";
        // Exercise a connection cap and the same cap supplied only by the
        // plan program. A refused call cannot publish any earlier answer.
        for (program_cap, cap, programs, fits) in [
            (false, 1, vec![&missing], true),
            (false, 1, vec![&found], false),
            (false, 2, vec![&found], true),
            (false, 2, vec![&count, &missing], true),
            (false, 2, vec![&count, &found], false),
            (false, 3, vec![&found, &found], false),
            (false, 4, vec![&found, &found], true),
            (true, 1, vec![&count, &count], false),
            (true, 1, vec![&missing], true),
            (true, 1, vec![&found], false),
            (true, 2, vec![&write, &found], false),
            (false, 2, vec![&write, &found], false),
            (false, 2, vec![&write, &missing], true),
        ] {
            let (connection, step) = if program_cap {
                (Limits::default(), limit(cap))
            } else {
                (limit(cap), Limits::default())
            };
            let mut tx = r.transaction_with_ceiling(connection).await;
            let pending = programs
                .iter()
                .map(|p| p.stage(&mut tx, step).unwrap())
                .collect::<Vec<_>>();
            let result = tx.commit().await;
            if fits {
                result.unwrap();
                for handle in pending {
                    handle.outcome().unwrap();
                }
            } else {
                let error = result.unwrap_err().diagnostic();
                assert_eq!(error.code().as_str(), "statement_count_limit", "{error:?}");
                let body = serde_json::to_value(error.error_json()).unwrap();
                let details = &body["details"];
                assert_eq!(details["limit"]["value"], "statements", "{error:?}");
                assert_eq!(details["source"]["value"], "configured");
                assert_eq!(details["maximum"]["value"], cap.to_string());
                assert_eq!(details["actual"]["value"], (cap + 1).to_string());
                assert_eq!(
                    details["limit_scope"]["value"],
                    if program_cap { "program" } else { "connection" }
                );
                for handle in pending {
                    let Err(StepError::Pending(error)) = handle.outcome() else {
                        panic!("a partial answer escaped the refused commit");
                    };
                    assert_eq!(
                        error.diagnostic().unwrap().code().as_str(),
                        "statement_count_limit"
                    );
                }
            }
            let committed = fits && programs[0].writes();
            assert_eq!(
                super::row_count(r.db, changed).await,
                usize::from(committed)
            );
        }

        // A returning delete first captures the model, then mutates it.
        // Both calls are fixed, even though they belong to one plan.
        let delete = compile(person.delete());
        for cap in [1, 2] {
            let mut tx = r.transaction_with_ceiling(limit(cap)).await;
            let handle = delete.stage(&mut tx, Limits::default()).unwrap();
            if cap == 1 {
                assert_eq!(
                    tx.commit().await.unwrap_err().diagnostic().code().as_str(),
                    "statement_count_limit"
                );
                assert!(matches!(handle.outcome(), Err(StepError::Pending(_))));
                assert_eq!(super::row_count(r.db, changed).await, 1);
            } else {
                tx.commit().await.unwrap();
                assert_eq!(handle.outcome().unwrap().to_json()["rows"], 1);
                assert_eq!(super::row_count(r.db, changed).await, 0);
            }
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_connection_statement_limit_charges_each_iid_chunk() {
    use type_bridge_contract::{
        limits::MAX_BOOLEAN_TERMS,
        query_steps::{Row, Value, insert_many},
        schema::OwnsFactId,
    };
    use type_bridge_orm::QueryExecutionResourceLimits as Limits;
    each_route(async |r| {
        // Company K is already present in the seed. Fill one full
        // chunk and one more identity, with a single counted write.
        let code = OwnsFactId::new(ty("company"), attr("cid")).unwrap();
        let extra = (1..=MAX_BOOLEAN_TERMS)
            .map(|i| {
                Row::from(vec![(
                    code.clone(),
                    Value::literal(super::text(&format!("company-{i}")).unwrap()),
                )])
            })
            .collect();
        let inserted = r
            .run(
                insert_many(ty("company"), extra).count(),
                TransactionKind::Write,
            )
            .await
            .unwrap();
        assert_eq!(inserted["value"], MAX_BOOLEAN_TERMS);

        let chunk = MAX_BOOLEAN_TERMS;
        for (rows, cap, fits) in [
            (chunk, 2, true),
            (chunk + 1, 2, false),
            (chunk + 1, 3, true),
        ] {
            let step = Thing::exact(ty("company")).step().limit(rows as u64);
            let program = StepProgram::new(
                r.installed.shared_match_registry().unwrap(),
                step.record().unwrap(),
            )
            .unwrap();
            let mut tx = r
                .transaction_with_ceiling(Limits {
                    statements: Some(cap),
                    ..Default::default()
                })
                .await;
            let handle = program.stage(&mut tx, Limits::default()).unwrap();
            if fits {
                tx.commit().await.unwrap();
                assert_eq!(handle.outcome().unwrap().to_json()["rows"], rows);
            } else {
                assert_eq!(
                    tx.commit().await.unwrap_err().diagnostic().code().as_str(),
                    "statement_count_limit"
                );
                assert!(matches!(handle.outcome(), Err(StepError::Pending(_))));
            }
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_sort_binds_its_key_and_drops_the_rows_without_it() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator,
        query_steps::{ResultColumn, StepResult, Value},
        value::CanonicalValue,
    };
    each_route(async |r| {
        // A has no score, B 1, C 2. Sorting by score binds it with `has`,
        // as `match $p isa person, has score $s; sort $s;`: A is not a row.
        let p = Thing::subtypes(ty("person"));
        let sort = |s: Step| s.sort(vec![(p.field(attr("score")), OrderDirection::Ascending)]);
        let read = TransactionKind::Read;
        assert_eq!(r.run(p.step().count(), read).await.unwrap()["value"], 3);
        assert_eq!(
            r.run(sort(p.step()).count(), read).await.unwrap()["value"],
            2
        );
        let models = r.run(sort(p.step()), read).await.unwrap();
        assert_eq!(models["rows"].as_array().unwrap().len(), 2);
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
            json!([["B"]])
        );
        // Unsorted, the score column keeps A with an absent cell.
        let values = select(vec![Column::Value(score)]);
        assert_eq!(
            r.run(values.clone(), read).await.unwrap()["rows"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            r.run(sort(values), read).await.unwrap()["rows"],
            json!([["1"], ["2"]])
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
        assert!(
            program
                .explain()
                .unwrap()
                .text()
                .contains("sort $person_code asc, $person_score asc;")
        );
        assert_eq!(
            program.result(),
            &StepResult::Rows(vec![
                ResultColumn::Value { optional: false },
                ResultColumn::Value { optional: true }
            ])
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
        // Read with `optional_field`, the score is bound in a `try`, as
        // `match $p isa person; try { $p has score $s; }; sort $s;`: A keeps
        // its row without a score, first ascending and last descending.
        let maybe = p.optional_field(attr("score"));
        let by_maybe = |direction| {
            select(vec![
                Column::Value(p.field(attr("code"))),
                Column::Value(maybe.clone()),
            ])
            .sort(vec![(maybe.clone(), direction)])
        };
        let typeql = r.typeql(&by_maybe(OrderDirection::Ascending));
        assert!(
            typeql.contains("try { $person has score $person_score;"),
            "{typeql}"
        );
        assert_eq!(
            r.run(by_maybe(OrderDirection::Ascending), read)
                .await
                .unwrap()["rows"],
            json!([["A", null], ["B", "1"], ["C", "2"]])
        );
        assert_eq!(
            r.run(by_maybe(OrderDirection::Descending), read)
                .await
                .unwrap()["rows"],
            json!([["C", "2"], ["B", "1"], ["A", null]])
        );
        // Sorted by the score it lacks, A is no row for the write after it.
        let field = OwnsFactId::new(ty("person"), attr("score")).unwrap();
        let absent = p.and(p.lacks(attr("score")));
        let write = sort(absent.step())
            .set(
                &absent,
                vec![(field, Value::literal(CanonicalValue::Long(7)))],
            )
            .count();
        assert_eq!(
            r.run(write, TransactionKind::Write).await.unwrap()["value"],
            0
        );
        assert_eq!(
            r.run(absent.step().count(), read).await.unwrap()["value"],
            1
        );
    })
    .await
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn windowed_model_and_value_cells_keep_the_selected_rows() {
    each_route(async |route| {
        let p = Thing::subtypes(ty("person"));
        let by_code = vec![(p.field(attr("code")), OrderDirection::Ascending)];
        let sorted = select(vec![
            Column::Model(p.clone()),
            Column::Value(p.field(attr("code"))),
            Column::Value(p.field(attr("score"))),
        ])
        .sort(by_code.clone());
        let read = TransactionKind::Read;
        // Ordered by their key, the first two people are the same two
        // whether the window answers models or cells.
        let models = route
            .run(p.step().sort(by_code).limit(2), read)
            .await
            .unwrap();
        let page = route.run(sorted.limit(2), read).await.unwrap();
        let rows = page["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row[0], models["rows"][index][0]);
        }
        for (window, cells) in [
            (sorted.limit(2), json!([["A", null], ["B", "1"]])),
            (sorted.offset(1).limit(2), json!([["B", "1"], ["C", "2"]])),
        ] {
            let answer = route.run(window, read).await.unwrap();
            let values: Vec<_> = answer["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    assert_eq!(row[0][0], if row[1] == "C" { "employee" } else { "person" });
                    json!([row[1], row[2]])
                })
                .collect();
            assert_eq!(json!(values), cells);
        }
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
        // The two lowest scores are B's and C's: A has none to sort by.
        assert_eq!(
            r.run(sum(write), TransactionKind::Write).await.unwrap()["rows"],
            json!([["3"]])
        );
        assert_eq!(r.run(named.step().count(), read).await.unwrap()["value"], 2);
        let codes = select(vec![Column::Value(named.field(attr("code")))])
            .sort(vec![(named.field(attr("code")), OrderDirection::Ascending)]);
        assert_eq!(
            r.run(codes, read).await.unwrap()["rows"],
            json!([["B"], ["C"]])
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
async fn reducers_skip_absent_values_and_keep_their_rows_and_groups() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator, query_plan::Reducer::*, query_steps::Value,
        value::CanonicalValue,
    };
    use type_bridge_orm::session::backend::QueryResult;
    const RAW_TOTAL: &str = r#"match $p isa person; try { $p has score $s; };
        reduce $n = count, $t = sum($s); fetch {"n": $n, "t": $t};"#;
    each_route(async |r| {
        r.db.execute_raw(
            r#"insert $p isa person, has code "D", has score 9, has tag 4, has tag 5;"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let p = Thing::subtypes(ty("person"));
        let read = TransactionKind::Read;
        let total = || vec![(Count, None), (Sum, Some(p.field(attr("score"))))];
        let QueryResult::Documents(raw) = r.db.execute_raw(RAW_TOTAL, TxType::Read).await.unwrap()
        else {
            panic!("expected raw counts")
        };
        assert_eq!(raw, vec![json!({"n": 4, "t": 12})]);
        let rows = r.run(p.step().reduce(vec![], total()), read).await.unwrap();
        assert_eq!(
            rows["rows"],
            json!([[raw[0]["n"].to_string(), raw[0]["t"].to_string()]])
        );

        let selected = select(vec![Column::Model(p.clone()), Column::Value(p.field(attr("score")))]);
        let registry = r.installed.shared_match_registry().unwrap();
        let program = StepProgram::new(registry.clone(), selected.record().unwrap()).unwrap();
        use type_bridge_contract::query_steps::{StepResult, ResultColumn};
        assert!(matches!(program.result(), StepResult::Rows(shape) if shape[1] == ResultColumn::Value { optional: true }));
        let rows = r.run(selected, read).await.unwrap();
        assert_eq!(rows["rows"].as_array().unwrap().len(), 4);
        assert!(rows["rows"].as_array().unwrap().iter().any(|row| row[0][3] == "A" && row[1].is_null()));
        let names = select(vec![Column::Value(p.field(attr("name")))]);
        assert_eq!(StepProgram::new(registry.clone(), names.record().unwrap()).unwrap().result(),
            &StepResult::Rows(vec![ResultColumn::Value { optional: true }]));
        assert_eq!(r.run(names, read).await.unwrap()["rows"], json!([[null],[null],[null],[null]]));
        let key = select(vec![Column::Value(p.field(attr("code")))]);
        assert_eq!(StepProgram::new(registry, key.record().unwrap()).unwrap().result(), &StepResult::Rows(vec![ResultColumn::Value { optional: false }]));
        // D's two tags are two rows, as `match $p isa person; try { $p has
        // tag $t; }; select $p, $t;` answers five.
        let multi = select(vec![Column::Model(p.clone()), Column::Value(p.field(attr("tag")))]);
        assert_eq!(r.run(multi, read).await.unwrap()["rows"].as_array().unwrap().len(), 5);

        let mut stats = total();
        stats.extend(
            [Count, Mean, Min, Max, Median, Std].map(|op| (op, Some(p.field(attr("score"))))),
        );
        let rows = r
            .run(p.step().reduce(vec![p.field(attr("code"))], stats), read)
            .await
            .unwrap();
        let groups = rows["rows"].as_array().unwrap();
        assert_eq!(groups.len(), 4);
        assert!(groups.contains(&json!(["A", "1", "0", "0", null, null, null, null, null])));

        let window = |s: Step| {
            s.sort(vec![(p.field(attr("score")), OrderDirection::Ascending)])
                .limit(3)
        };
        // The sort binds the score: A, without one, is not in the window.
        let codes = window(select(vec![Column::Value(p.field(attr("code")))]));
        assert_eq!(
            r.run(codes, read).await.unwrap()["rows"],
            json!([["B"], ["C"], ["D"]])
        );
        let reduced = window(p.step()).reduce(vec![], total());
        assert_eq!(
            r.run(reduced, read).await.unwrap()["rows"],
            json!([["3", "12"]])
        );

        let tag = p.field(attr("tag"));
        let tags = |s: Step| s.reduce(vec![], vec![(Count, None), (Sum, Some(tag.clone()))]);
        let four = p.and(tag.compare(
            ValueComparator::Equal,
            &Value::literal(CanonicalValue::Long(4)),
        ));
        // A tag binds one row per value: every person with D twice (count
        // 5, sum 9); D through its tag 4, the condition's handle (1, 4);
        // the window's B, C and D with D twice (4, 9). Measured on TypeDB
        // 3.16 with the same TypeQL.
        for (source, answer) in [
            (p.step(), json!([["5", "9"]])),
            (four.step(), json!([["1", "4"]])),
            (window(p.step()), json!([["4", "9"]])),
        ] {
            assert_eq!(r.run(tags(source), read).await.unwrap()["rows"], answer);
        }
        let grouped = r
            .run(p.step().reduce(vec![tag.clone()], vec![(Count, None)]), read)
            .await
            .unwrap();
        let groups = grouped["rows"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert!(groups.contains(&json!(["4", "1"])) && groups.contains(&json!(["5", "1"])));
        let missing = Thing::get(ty("person"), attr("code"), Value::literal(super::text("missing").unwrap()));
        let write = p.set(vec![(type_bridge_contract::schema::OwnsFactId::new(ty("party"), attr("name")).unwrap(), Value::literal(super::text("updated").unwrap()))]);
        assert_eq!(
            r.run(tags(write.clone()), TransactionKind::Write).await.unwrap()["rows"],
            json!([["5", "9"]])
        );
        let answer = write.reduce(vec![], vec![(Count, None), (Sum, Some(missing.field(attr("score"))))]);
        // The missing person is matched after the write, as TypeQL runs it:
        // no row is left to count, and every name was still written.
        assert_eq!(r.run(answer, TransactionKind::Write).await.unwrap()["rows"], json!([["0","0"]]));
        assert_eq!(r.run(p.and(p.has(attr("name"))).step().count(), read).await.unwrap()["value"], 4);

        let named = p.set(vec![(type_bridge_contract::schema::OwnsFactId::new(ty("party"), attr("name")).unwrap(),
            Value::literal(super::text("written").unwrap()))]);
        let grouped = r.run(named.reduce(vec![p.field(attr("tag"))], vec![(Count,None)]), TransactionKind::Write).await.unwrap();
        assert_eq!(grouped["rows"].as_array().unwrap().len(), 2);
        assert_eq!(r.run(p.and(p.has(attr("name"))).step().count(), read).await.unwrap()["value"], 4);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_write_input_skips_a_thing_without_the_field() {
    use type_bridge_contract::{
        query_plan::ArithOp,
        query_steps::{Value, insert, plan, put},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route(async |r| {
        let p = Thing::subtypes(ty("person"));
        let name = OwnsFactId::new(ty("party"), attr("name")).unwrap();
        let score = OwnsFactId::new(ty("person"), attr("score")).unwrap();
        let label = |owner: &Thing| {
            owner.set(vec![(
                name.clone(),
                Value::literal(super::text("updated").unwrap()),
            )])
        };
        let increment = p.set(vec![(
            score,
            Value::arith(
                ArithOp::Add,
                p.field(attr("score")),
                Value::literal(CanonicalValue::Long(1)),
            ),
        )]);
        let write = TransactionKind::Write;
        // The increment reads the score, which A lacks: A is not a row, so
        // neither the increment nor the label written after it touches A.
        // The lowered TypeQL, `match $p isa person, has score $s; let $v =
        // $s + 1; update $p has score == $v; update $p has name "updated";`,
        // run on TypeDB 3.16.0-rc0, increments and names B and C only.
        assert_eq!(
            r.run(plan(&[increment.clone(), label(&p)]).count(), write)
                .await
                .unwrap()["value"],
            2
        );
        let present = p.and(p.has(attr("score")));
        let names = select(vec![Column::Value(
            p.and(p.has(attr("name"))).field(attr("code")),
        )])
        .sort(vec![(p.field(attr("code")), OrderDirection::Ascending)]);
        assert_eq!(
            r.run(names, TransactionKind::Read).await.unwrap()["rows"],
            json!([["B"], ["C"]])
        );
        let sorted = present
            .step()
            .sort(vec![(p.field(attr("code")), OrderDirection::Ascending)]);
        assert_eq!(
            r.run(
                plan(&[sorted.clone().offset(1).limit(1), increment]).count(),
                write
            )
            .await
            .unwrap()["value"],
            1
        );
        let scores = select(vec![Column::Value(p.field(attr("score")))])
            .sort(vec![(p.field(attr("code")), OrderDirection::Ascending)]);
        assert_eq!(
            r.run(scores, TransactionKind::Read).await.unwrap()["rows"],
            json!([[null], ["2"], ["4"]])
        );
        for (make, offset) in [(insert as fn(_, _, _) -> _, 0), (put, 1)] {
            let (company, _) = make(
                ty("company"),
                vec![
                    (
                        OwnsFactId::new(ty("company"), attr("cid")).unwrap(),
                        p.field(attr("code")),
                    ),
                    (
                        OwnsFactId::new(ty("company"), attr("score")).unwrap(),
                        p.field(attr("score")),
                    ),
                ],
                vec![],
            );
            assert_eq!(
                r.run(
                    plan(&[sorted.clone().offset(offset).limit(1), company]).count(),
                    write
                )
                .await
                .unwrap()["value"],
                1
            );
        }
        let company = Thing::exact(ty("company"));
        let cid = company.field(attr("cid"));
        let created = select(vec![
            Column::Value(cid.clone()),
            Column::Value(company.field(attr("score"))),
        ])
        .sort(vec![(cid, OrderDirection::Ascending)]);
        assert_eq!(
            r.run(created, TransactionKind::Read).await.unwrap()["rows"],
            json!([["B", "2"], ["C", "4"], ["K", null]])
        );
    })
    .await;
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
async fn step_window_after_a_write_keeps_the_earlier_sort() {
    use type_bridge_contract::{
        query_plan::Reducer, query_steps::Value, schema::OwnsFactId, value::CanonicalValue,
    };
    each_route(async |r| {
        let p = Thing::subtypes(ty("person"));
        let code = || p.field(attr("code"));
        let sorted = p.step().sort(vec![(code(), OrderDirection::Descending)]);
        let set = sorted.set(
            &p,
            vec![(
                OwnsFactId::new(ty("person"), attr("score")).unwrap(),
                Value::literal(CanonicalValue::Long(7)),
            )],
        );
        let delete = sorted.delete(&p);
        let range = set.limit(2).reduce(
            vec![],
            vec![(Reducer::Max, Some(code())), (Reducer::Min, Some(code()))],
        );
        let count = delete.limit(2).reduce(vec![], vec![(Reducer::Count, None)]);
        let codes = |answer: &Json| -> Vec<String> {
            answer["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[0][3].as_str().unwrap().to_owned())
                .collect()
        };
        let seed = r#"insert $a isa person, has code "A"; $b isa person, has code "B";
            $c isa person, has code "C"; $e isa person, has code "E"; $f isa person, has code "F";
            $m isa person, has code "M"; $n isa person, has code "N";"#;
        r.db.execute_raw("match $p isa person; delete $p;", TxType::Write)
            .await
            .unwrap();
        for (set, delete, expected) in [
            (set.limit(2), delete.limit(2), Some(&["N", "M"][..])),
            (set.first(), delete.first(), Some(&["N"][..])),
            (range, count, None),
        ] {
            r.db.execute_raw(seed, TxType::Write).await.unwrap();
            let updated = r.run(set, TransactionKind::Write).await.unwrap();
            assert_eq!(
                staged_live::row_count(r.db, "match $p isa person, has score 7; select $p;").await,
                7
            );
            let deleted = r.run(delete, TransactionKind::Write).await.unwrap();
            assert_eq!(
                staged_live::row_count(r.db, "match $p isa person; select $p;").await,
                0
            );
            if let Some(expected) = expected {
                assert_eq!(codes(&updated), expected);
                assert_eq!(codes(&deleted), expected);
            } else {
                assert_eq!(updated["rows"], json!([["N", "M"]]));
                assert_eq!(deleted["rows"], json!([["2"]]));
            }
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_delete_returns_the_models_captured_before_commit() {
    each_route(async |r| {
        r.db.execute_raw(
            r#"match $p isa person, has code "A";
               insert $p has tag 7, has tag 9; (member: $p) isa membership;"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let family = Thing::subtypes(ty("person"));
        assert_eq!(
            r.run(family.delete().one(), TransactionKind::Write)
                .await
                .unwrap_err(),
            "query_model_exactly_one"
        );
        let relation = TypeId::new(TypeKind::Relation, "membership").unwrap();
        let keyed = Thing::get(
            ty("person"),
            attr("code"),
            type_bridge_contract::query_steps::Value::literal(super::text("B").unwrap()),
        );
        let direct = Route { proxy: None, ..*r };
        for (target, models, remaining) in [
            (Thing::exact(relation), 1, 4),
            (Thing::exact(ty("company")), 1, 3),
            (keyed, 1, 2),
            (family, 2, 0),
        ] {
            let before = direct
                .run(target.step(), TransactionKind::Read)
                .await
                .unwrap();
            let mut expected = before["rows"].as_array().unwrap().clone();
            assert_eq!(expected.len(), models);
            for row in &mut expected {
                assert_eq!(row[0][2], false);
                row[0][2] = json!(true);
            }
            let deleted = r
                .run(target.delete(), TransactionKind::Write)
                .await
                .unwrap();
            let mut actual = deleted["rows"].as_array().unwrap().clone();
            let by_iid = |a: &Json, b: &Json| a[0][1].as_str().cmp(&b[0][1].as_str());
            actual.sort_by(by_iid);
            expected.sort_by(by_iid);
            assert_eq!(actual, expected);
            assert_eq!(
                direct
                    .run(target.step().count(), TransactionKind::Read)
                    .await
                    .unwrap()["value"],
                0
            );
            assert_eq!(
                staged_live::row_count(r.db, "match $p isa party; select $p;").await,
                remaining
            );
        }
        r.db.execute_raw(SEED, TxType::Write).await.unwrap();
        let p = Thing::subtypes(ty("person"));
        let first_two = p
            .step()
            .sort(vec![(p.field(attr("code")), OrderDirection::Ascending)])
            .limit(2);
        let rows = r
            .run(first_two.delete(&p), TransactionKind::Write)
            .await
            .unwrap();
        let mut codes: Vec<_> = rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[0][3].as_str().unwrap())
            .collect();
        codes.sort_unstable();
        assert_eq!(codes, ["A", "B"]);
        assert_eq!(
            r.run(p.step().count(), TransactionKind::Read)
                .await
                .unwrap()["value"],
            1
        );
    })
    .await
}

/// A step after a delete that names the deleted thing again matches it
/// afresh, as TypeQL does, for rows, a count or a reduce alike. On TypeDB
/// 3.16, deleting every person before `match $p isa person;` answers no
/// rows; with only B deleted it answers A and C, and a count there is 2;
/// B matched again after its delete counts 0. Deleting the lowest-scored
/// person (B, score 1) after `sort $s; limit 1;` and matching the persons
/// again, `reduce count groupby $s` counts A and C in the group 1.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_naming_the_deleted_model_again_matches_it_afresh() {
    use type_bridge_contract::query_steps::{Value, plan};
    each_route(async |r| {
        let b = Thing::get(
            ty("person"),
            attr("code"),
            Value::literal(super::text("B").unwrap()),
        );
        let persons = Thing::subtypes(ty("person"));
        let bring_back_b = async || {
            r.db.execute_raw(
                r#"insert $b isa person, has code "B", has score 1;"#,
                TxType::Write,
            )
            .await
            .unwrap();
        };
        // B named again after its delete: B is gone, so no rows and a
        // count of 0.
        let again = r
            .run(plan(&[b.delete(), b.step()]), TransactionKind::Write)
            .await
            .unwrap();
        assert_eq!(again["rows"], json!([]));
        bring_back_b().await;
        let counted = r
            .run(
                plan(&[b.delete(), b.step()]).count(),
                TransactionKind::Write,
            )
            .await
            .unwrap();
        assert_eq!(counted["value"], 0);
        // The persons named after B's delete: A and C.
        bring_back_b().await;
        let left = r
            .run(
                plan(&[b.delete(), persons.step()]).count(),
                TransactionKind::Write,
            )
            .await
            .unwrap();
        assert_eq!(left["value"], 2);
        bring_back_b().await;
        // Every person deleted, then selected: none is left.
        let selected = r
            .run(
                plan(&[
                    persons.delete(),
                    select(vec![Column::Model(persons.clone())]),
                ]),
                TransactionKind::Write,
            )
            .await
            .unwrap();
        assert_eq!(selected["rows"], json!([]));
        assert_eq!(
            r.run(persons.step().count(), TransactionKind::Read)
                .await
                .unwrap()["value"],
            0
        );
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

#[test]
fn one_relation_put_fetches_the_effective_roles_of_each_concrete_model() {
    use type_bridge_contract::query_steps::{Value, put, put_exact};

    let registry = projection(YAML).0.shared_match_registry().unwrap();
    let membership = TypeId::new(TypeKind::Relation, "membership").unwrap();
    let person = Thing::get(
        ty("person"),
        attr("code"),
        Value::literal(super::text("A").unwrap()),
    );
    let players = vec![(RoleId::new("membership", "member").unwrap(), person)];
    for exact in [false, true] {
        let create = if exact { put_exact } else { put };
        let step = create(membership.clone(), vec![], players.clone()).0;
        let program = StepProgram::new(registry.clone(), step.record().unwrap()).unwrap();
        let [plan] = program.plans() else {
            panic!("the put must return models without replaying the write")
        };
        let shape = plan.fetch_document_shape().unwrap();
        assert_eq!(shape.role_count_for("membership"), 1);
        // The employment specializes member. A team adds leader.
        assert_eq!(shape.role_count_for("employment"), usize::from(!exact));
        for subtype in ["team", "volunteer-team"] {
            assert_eq!(shape.role_count_for(subtype), if exact { 0 } else { 2 });
        }
    }
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_relation_write_returns_subtype_models_with_their_own_roles() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId};

    each_route(async |r| {
        r.db.execute_raw(
            r#"match $p isa person, has code "A";
               insert (member: $p, leader: $p) isa team, has name "old";
                      (member: $p, leader: $p) isa volunteer-team, has name "old";"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let rename = |relation| {
            let ty = TypeId::new(TypeKind::Relation, relation).unwrap();
            Thing::subtypes(ty.clone()).set(vec![(
                OwnsFactId::new(ty, attr("name")).unwrap(),
                Value::literal(super::text("new").unwrap()),
            )])
        };
        let stored = |name| format!(r#"match $m isa membership, has name "{name}"; select $m;"#);
        assert_eq!(super::row_count(r.db, &stored("old")).await, 2);

        // Both concrete types add a leader to membership's member.
        let membership = TypeId::new(TypeKind::Relation, "membership").unwrap();
        let person = Thing::get(
            ty("person"),
            attr("code"),
            Value::literal(super::text("A").unwrap()),
        );
        let (put, _) = type_bridge_contract::query_steps::put(
            membership.clone(),
            vec![(
                OwnsFactId::new(membership, attr("name")).unwrap(),
                Value::literal(super::text("old").unwrap()),
            )],
            vec![(RoleId::new("membership", "member").unwrap(), person)],
        );
        let models = |answer: &Json, name: &str| {
            let mut seen = std::collections::BTreeMap::new();
            for row in answer["rows"].as_array().unwrap() {
                let cell = &row[0];
                assert_eq!(cell[3], name);
                assert_eq!(cell.as_array().unwrap().len(), 6);
                assert_eq!(cell[4][2], "A");
                assert_eq!(cell[5][2], "A");
                assert!(
                    seen.insert(cell[0].as_str().unwrap().to_owned(), cell[1].clone())
                        .is_none()
                );
            }
            assert_eq!(
                seen.keys().map(String::as_str).collect::<Vec<_>>(),
                ["team", "volunteer-team"]
            );
            seen
        };
        let before = models(&r.run(put, TransactionKind::Write).await.unwrap(), "old");
        assert_eq!(super::row_count(r.db, &stored("old")).await, 2);
        let changed = r
            .run(rename("membership"), TransactionKind::Write)
            .await
            .unwrap();
        assert_eq!(models(&changed, "new"), before);
        assert_eq!(super::row_count(r.db, &stored("old")).await, 0);

        let answer = r.run(rename("team"), TransactionKind::Write).await.unwrap();
        let mut labels = Vec::new();
        for row in answer["rows"].as_array().unwrap() {
            labels.push(row[0][0].as_str().unwrap());
            assert_eq!(row[0][3], "new");
        }
        labels.sort_unstable();
        assert_eq!(labels, ["team", "volunteer-team"]);
        assert_eq!(super::row_count(r.db, &stored("new")).await, 2);
    })
    .await;
}

/// `relates employee as member` replaces `member` on an employment, and
/// TypeDB answers a fetch of `member` with the employee. A batch of
/// employments and a delete through the membership family answer their
/// models, as a single employment insert does.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_relation_write_returns_models_through_a_specialized_role() {
    use type_bridge_contract::query_steps::{Row, Value, insert_many};

    each_route(async |r| {
        let relation = |label| TypeId::new(TypeKind::Relation, label).unwrap();
        let employee = RoleId::new("employment", "employee").unwrap();
        let hire = |code| Row {
            fields: vec![],
            players: vec![(
                employee.clone(),
                Thing::get(
                    ty("person"),
                    attr("code"),
                    Value::literal(super::text(code).unwrap()),
                ),
            )],
        };
        let employees = |answer: Json| {
            let mut rows = answer["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| (row[0][0].clone(), row[0][4][2].clone()))
                .collect::<Vec<_>>();
            rows.sort_by_key(|(_, code)| code.to_string());
            rows
        };
        let hired = insert_many(relation("employment"), vec![hire("A"), hire("B")]);
        let hired = r.run(hired, TransactionKind::Write).await.unwrap();
        assert_eq!(
            employees(hired),
            [
                (json!("employment"), json!("A")),
                (json!("employment"), json!("B"))
            ]
        );

        // The type test excludes teams, so a fetch must omit their leader role.
        let membership = Thing::subtypes(relation("membership"));
        let employments = membership.and(membership.is(relation("employment"), true));
        let deleted = r
            .run(employments.delete(), TransactionKind::Write)
            .await
            .unwrap();
        assert_eq!(
            employees(deleted),
            [
                (json!("employment"), json!("A")),
                (json!("employment"), json!("B"))
            ]
        );
        let stored = "match $m isa employment; select $m;";
        assert_eq!(super::row_count(r.db, stored).await, 0);
    })
    .await;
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
        let missing = Thing::get(
            ty("person"),
            attr("code"),
            Value::literal(super::text("NOPE").unwrap()),
        );
        let selected = select(vec![Column::Value(missing.field(attr("name")))]);
        assert_eq!(
            r.run(selected, TransactionKind::Read).await.unwrap()["rows"],
            json!([])
        );
    })
    .await
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_get_finds_the_subtype_that_owns_the_parent_key() {
    use type_bridge_contract::{
        query_steps::{Value, insert},
        schema::OwnsFactId,
    };
    each_route(async |r| {
        let code = Value::literal(super::text("C").unwrap());
        let field = OwnsFactId::new(ty("contractor"), attr("code")).unwrap();
        let (duplicate, _) = insert(ty("contractor"), vec![(field, code.clone())], vec![]);
        r.assert_duplicate_key(duplicate).await;

        let exact = Thing::get_exact(ty("person"), attr("code"), code.clone());
        assert_eq!(
            r.run(exact.step(), TransactionKind::Read).await.unwrap()["rows"],
            json!([])
        );
        let person = Thing::get(ty("person"), attr("code"), code);
        let answer = r.run(person.step(), TransactionKind::Read).await.unwrap();
        let rows = answer["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0][0], "employee");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_put_matches_subtypes_unless_exact() {
    use type_bridge_contract::{
        query_steps::{Value, put, put_exact},
        schema::OwnsFactId,
    };
    each_route(async |r| {
        let write = TransactionKind::Write;
        let put_field = |target, owner, field, value, exact| {
            let put = if exact { put_exact } else { put };
            let field = OwnsFactId::new(ty(owner), attr(field)).unwrap();
            let value = Value::literal(super::text(value).unwrap());
            put(ty(target), vec![(field, value)], vec![]).0
        };
        let employee = Thing::exact(ty("employee")).step();
        let before = r
            .run(employee.clone(), TransactionKind::Read)
            .await
            .unwrap();
        let keyed = |exact| put_field("person", "person", "code", "C", exact);
        assert_eq!(r.run(keyed(false), write).await.unwrap(), before);
        r.assert_duplicate_key(keyed(true)).await;
        assert_eq!(
            r.run(employee, TransactionKind::Read).await.unwrap(),
            before
        );

        r.db.execute_raw(
            r#"match $c isa company; insert $c has name "K";"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let keyless = |exact| put_field("organisation", "party", "name", "K", exact);
        let company = r.run(keyless(false), write).await.unwrap();
        assert_eq!(company["rows"].as_array().unwrap().len(), 1);
        assert_eq!(company["rows"][0][0][0], "company");
        let parent = r.run(keyless(true), write).await.unwrap();
        assert_eq!(parent["rows"][0][0][0], "organisation");
        let both = r.run(keyless(false), write).await.unwrap();
        assert_eq!(both["rows"].as_array().unwrap().len(), 2);
        for label in ["organisation", "company"] {
            let query = format!(r#"match $o isa! {label}, has name "K"; select $o;"#);
            assert_eq!(super::row_count(r.db, &query).await, 1);
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_condition_on_another_keyed_thing_guards_every_row() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator, query_steps::Value, schema::OwnsFactId,
    };

    each_route(async |r| {
        let literal = |s: &str| Value::literal(super::text(s).unwrap());
        let persons = Thing::subtypes(ty("person"));
        let company = Thing::get(ty("company"), attr("cid"), literal("K"));
        let name = OwnsFactId::new(ty("party"), attr("name")).unwrap();
        for (cid, label, expected) in [("K", "written", 3), ("other", "overwritten", 0)] {
            let guarded = persons.and(
                company
                    .field(attr("cid"))
                    .compare(ValueComparator::Equal, &literal(cid)),
            );
            let read = r.run(guarded.step(), TransactionKind::Read).await.unwrap();
            assert_eq!(read["rows"].as_array().unwrap().len(), expected);
            let write = guarded.set(vec![(name.clone(), literal(label))]).count();
            assert_eq!(
                r.run(write, TransactionKind::Write).await.unwrap()["value"],
                expected
            );
            let stored = r#"match $p isa person, has name "written"; select $p;"#;
            assert_eq!(super::row_count(r.db, stored).await, 3);
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_a_later_match_runs_after_the_write_before_it() {
    use type_bridge_contract::{
        query_steps::{Value, plan},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route(async |r| {
        let persons = Thing::subtypes(ty("person"));
        let set = persons.set(vec![(
            OwnsFactId::new(ty("person"), attr("score")).unwrap(),
            Value::literal(CanonicalValue::Long(7)),
        )]);
        let person = |code| {
            Thing::get(
                ty("person"),
                attr("code"),
                Value::literal(super::text(code).unwrap()),
            )
        };
        let stored = "match $p isa person, has score 7; select $p;";
        let write = TransactionKind::Write;
        // The match for NOPE comes first: no row, so nothing is written.
        let checked_first = plan(&[person("NOPE").step(), set.clone()]).count();
        assert_eq!(r.run(checked_first, write).await.unwrap()["value"], 0);
        assert_eq!(super::row_count(r.db, stored).await, 0);
        // Written first, the set runs on all three persons; the later
        // match for NOPE then finds no row. Nothing is counted, and the
        // scores stay written, as the same TypeQL stages do.
        let written_first = plan(&[set.clone(), person("NOPE").step()]);
        assert!(
            r.typeql(&written_first.count())
                .contains("update $person has score == $person_score; match $person_2 isa person;")
        );
        assert_eq!(
            r.run(written_first.count(), write).await.unwrap()["value"],
            0
        );
        assert_eq!(super::row_count(r.db, stored).await, 3);
        // Answering the pin's model instead of a count, it answers no row.
        assert_eq!(
            r.run(written_first, write).await.unwrap()["rows"],
            json!([])
        );
        // Each of the three updated persons' rows joins A: three rows, each
        // answering A.
        let hit = plan(&[set, person("A").step()]);
        assert_eq!(r.run(hit.count(), write).await.unwrap()["value"], 3);
        let answered = r.run(hit, write).await.unwrap();
        let codes = answered["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[0][3].clone())
            .collect::<Vec<_>>();
        assert_eq!(codes, [json!("A"), json!("A"), json!("A")]);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_a_value_bound_before_a_write_keeps_what_it_read() {
    use type_bridge_contract::{
        query_plan::ArithOp,
        query_steps::{Value, plan},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route(async |r| {
        let pin = |owner, key, value| {
            Thing::get(
                ty(owner),
                attr(key),
                Value::literal(super::text(value).unwrap()),
            )
        };
        let score = |t: &Thing| OwnsFactId::new(t.type_id().clone(), attr("score")).unwrap();
        let (b, c, k) = (
            pin("person", "code", "B"),
            pin("person", "code", "C"),
            pin("company", "cid", "K"),
        );
        // B's score (1) is read once, for B's raise to 11. The company
        // copies that same value after the raise: it is bound before the
        // raise and keeps 1. C copies B's score read afresh after the
        // raise: 11.
        let read_before = b.field(attr("score"));
        let raise = Value::arith(
            ArithOp::Add,
            read_before.clone(),
            Value::literal(CanonicalValue::Long(10)),
        );
        let statement = plan(&[
            b.set(vec![(score(&b), raise)]),
            k.set(vec![(score(&k), read_before)]),
            c.set(vec![(score(&c), b.field(attr("score")))]),
        ])
        .count();
        let typeql = r.typeql(&statement);
        assert_eq!(typeql.matches("match").count(), 3, "{typeql}");
        let counted = r.run(statement, TransactionKind::Write).await.unwrap();
        assert_eq!(counted["value"], 1);
        for (pattern, rows) in [
            (
                r#"match $p isa person, has code "B", has score 11; select $p;"#,
                1,
            ),
            (
                r#"match $c isa company, has cid "K", has score 1; select $c;"#,
                1,
            ),
            (
                r#"match $p isa person, has code "C", has score 11; select $p;"#,
                1,
            ),
        ] {
            assert_eq!(super::row_count(r.db, pattern).await, rows, "{pattern}");
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_a_read_after_a_delete_sees_what_is_left() {
    use type_bridge_contract::{
        query_plan::Reducer,
        query_steps::{Value, plan},
    };
    each_route(async |r| {
        let b = Thing::get(
            ty("person"),
            attr("code"),
            Value::literal(super::text("B").unwrap()),
        );
        let persons = Thing::subtypes(ty("person"));
        // B (score 1) is deleted; the persons the later step reads are
        // the ones left, matched after the delete: A (no score) and C
        // (score 2). Two rows, a score sum of 2.
        let statement = plan(&[b.delete(), persons.step()]).reduce(
            vec![],
            vec![
                (Reducer::Count, None),
                (Reducer::Sum, Some(persons.field(attr("score")))),
            ],
        );
        assert_eq!(
            r.run(statement, TransactionKind::Write).await.unwrap()["rows"],
            json!([["2", "2"]])
        );
        assert_eq!(
            super::row_count(r.db, "match $p isa person; select $p;").await,
            2
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_function_in_a_condition_beside_a_write_runs() {
    use type_bridge_contract::{
        id::FunctionId,
        migration_assertion::ValueComparator,
        query_steps::{Value, plan},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route(async |r| {
        let pin = |owner, key, value| {
            Thing::get(
                ty(owner),
                attr(key),
                Value::literal(super::text(value).unwrap()),
            )
        };
        let person = pin("person", "code", "B");
        let company = pin("company", "cid", "K");
        let high = Value::literal(CanonicalValue::Long(100));
        let bonus = Value::function(
            FunctionId::new("bonus").unwrap(),
            vec![Value::thing(&person)],
        );
        let set_high = |t: &Thing| {
            t.set(vec![(
                OwnsFactId::new(t.type_id().clone(), attr("score")).unwrap(),
                high.clone(),
            )])
        };
        let company = company.and(bonus.compare(ValueComparator::Greater, &high));
        // The company and its condition are first mentioned by the second
        // set, so they are matched after the first: B's score is then 100
        // and its bonus 101, so the company is written too.
        let update = plan(&[set_high(&person), set_high(&company)]).count();
        let counted = r.run(update, TransactionKind::Write).await.unwrap();
        assert_eq!(counted["value"], 1);

        let stored = r#"match $p isa person, has code "B", has score 100;
            $c isa company, has cid "K", has score 100; select $p, $c;"#;
        assert_eq!(super::row_count(r.db, stored).await, 1);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_set_then_clear_of_the_same_field_clears_it() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId, value::CanonicalValue};

    each_route(async |r| {
        let person = Thing::get(
            ty("person"),
            attr("code"),
            Value::literal(super::text("B").unwrap()),
        );
        let score = OwnsFactId::new(ty("person"), attr("score")).unwrap();
        let update = person
            .set(vec![(
                score.clone(),
                Value::literal(CanonicalValue::Long(7)),
            )])
            .unset(&person, vec![score]);
        // The stages run in order, as TypeDB runs them: `update $p has
        // score 7; match $p has score $s; delete has $s of $p;` leaves B
        // without a score.
        r.run(update, TransactionKind::Write).await.unwrap();
        let stored = r#"match $p isa person, has code "B"; not { $p has score $s; }; select $p;"#;
        assert_eq!(super::row_count(r.db, stored).await, 1);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_two_independent_iid_pins_select_and_write() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator, query_steps::Value, schema::OwnsFactId,
    };
    each_route(async |r| {
        let person = Thing::exact(ty("person"));
        let ordered = person.step().sort(vec![(
            person.field(attr("code")),
            OrderDirection::Ascending,
        )]);
        let rows = r.run(ordered, TransactionKind::Read).await.unwrap();
        let pin = |row: usize| {
            let person = Thing::exact(ty("person"));
            let iid = rows["rows"][row][0][1].as_str().unwrap();
            person.and(person.iid().compare(
                ValueComparator::Equal,
                &Value::literal(super::text(iid).unwrap()),
            ))
        };
        let (a, b) = (pin(0), pin(1));
        let pair = select(vec![Column::Model(a.clone()), Column::Model(b.clone())]);
        let answer = r.run(pair, TransactionKind::Read).await.unwrap();
        assert_eq!(
            answer["rows"],
            json!([[rows["rows"][0][0], rows["rows"][1][0]]])
        );

        let source = b.and(b.has(attr("score")));
        let update = a.set(vec![(
            OwnsFactId::new(ty("person"), attr("score")).unwrap(),
            source.field(attr("score")),
        )]);
        assert_eq!(
            r.run(update.count(), TransactionKind::Write).await.unwrap()["value"],
            1
        );
        let stored = r#"match $p isa person, has code "A", has score 1; select $p;"#;
        assert_eq!(super::row_count(r.db, stored).await, 1);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_select_of_optional_columns_answers_the_rows_of_its_try() {
    use type_bridge_contract::query_steps::Value;
    each_route(async |r| {
        // Only optional columns: the `try` makes the rows, as `match try {
        // $p isa! person; }; select $p;` answers A and B (C is an employee).
        let person = Thing::exact(ty("person"));
        let optional = Column::Optional(person.clone());
        for columns in [
            vec![optional.clone()],
            vec![Column::Value(person.field(attr("code"))), optional],
        ] {
            let answer = r.run(select(columns), TransactionKind::Read).await.unwrap();
            assert_eq!(answer["rows"].as_array().unwrap().len(), 2, "{answer}");
        }
        for (key, expected) in [("B", json!([["1"]])), ("NOPE", json!([]))] {
            let pin = Thing::get(
                ty("person"),
                attr("code"),
                Value::literal(super::text(key).unwrap()),
            );
            let answer = r
                .run(
                    select(vec![Column::Value(pin.field(attr("score")))]),
                    TransactionKind::Read,
                )
                .await
                .unwrap();
            assert_eq!(answer["rows"], expected);
        }
    })
    .await;
}

/// The workers' codes with their collected memberships, as TypeDB
/// answers `match $p isa person, has code $c; try { $m isa! membership,
/// links (member: $p); }; select $c, $m;`: A in two, C in one, and B in
/// none, whose row's membership is absent. A row of values alone carries
/// the members of its own cells.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn workers_codes_answer_their_collected_memberships() {
    use std::collections::BTreeMap;
    use type_bridge_orm::session::backend::QueryResult;
    each_route(async |r| {
        r.db.execute_raw(
            r#"match $a isa person, has code "A"; $c isa person, has code "C";
            insert $m1 isa membership, links (member: $a); $m2 isa membership, links (member: $a);
            $m3 isa membership, links (member: $c);"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let worker = Thing::subtypes(ty("person"));
        let membership = Thing::exact(TypeId::new(TypeKind::Relation, "membership").unwrap());
        let membership =
            membership.and(membership.links(RoleId::new("membership", "member").unwrap(), &worker));
        let read = select(vec![
            Column::Value(worker.field(attr("code"))),
            Column::Collect(membership),
        ]);
        let answer = r.run(read, TransactionKind::Read).await.unwrap();
        let mut rows: Vec<(String, Vec<String>)> = answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let members = row[1].as_array().unwrap();
                let iids = members.iter().map(|m| m[1].as_str().unwrap().to_owned());
                (row[0].as_str().unwrap().to_owned(), iids.collect())
            })
            .collect();
        rows.sort();
        let QueryResult::Rows(raw) =
            r.db.execute_raw(
                "match $p isa person, has code $c; \
                 try { $m isa! membership, links (member: $p); }; select $c, $m;",
                TxType::Read,
            )
            .await
            .unwrap()
        else {
            panic!("rows")
        };
        let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in &raw {
            let members = grouped
                .entry(row["c"]["value"].as_str().unwrap().to_owned())
                .or_default();
            members.extend(row["m"]["iid"].as_str().map(str::to_owned));
        }
        for members in grouped.values_mut() {
            members.sort();
        }
        assert_eq!(rows, grouped.into_iter().collect::<Vec<_>>(), "{raw:?}");
        let sizes: Vec<_> = rows.iter().map(|(c, m)| (c.as_str(), m.len())).collect();
        assert_eq!(sizes, [("A", 2), ("B", 0), ("C", 1)]);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_answer_reads_keep_fixed_rows() {
    use type_bridge_contract::{
        id::FunctionId,
        query_plan::{
            ArithOp,
            Reducer::{Count, Sum},
        },
        query_steps::{ResultColumn, StepResult, Value},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    async fn check(r: &Route<'_>) {
        let p = Thing::subtypes(ty("person"));
        let nil = Thing::get(
            ty("company"),
            attr("cid"),
            Value::literal(super::text("NOPE").unwrap()),
        );
        let bonus = Value::function(FunctionId::new("bonus").unwrap(), vec![Value::thing(&p)]);
        let expr = Value::arith(
            ArithOp::Add,
            p.field(attr("score")),
            Value::literal(CanonicalValue::Long(1)),
        );
        let read = TransactionKind::Read;
        // A function's cell is optional even as the sort key: TypeDB
        // answers a `max`-style function that finds nothing as an absent
        // cell (this `first`-style bonus answers no row instead). The
        // expression is the sort key's binding: present in every row.
        for (value, cells, total, optional) in [
            (bonus, json!(["2", "3"]), "5", true),
            (expr, json!(["2", "3"]), "5", false),
        ] {
            // Sorted by the value, A (no score, so no bonus) is not a row;
            // the reduce below reads it without a sort and keeps all three.
            let select =
                select(vec![Column::Model(p.clone()), Column::Value(value.clone())]).sort(vec![
                    (value.clone(), OrderDirection::Ascending),
                    (p.field(attr("code")), OrderDirection::Ascending),
                ]);
            let program = StepProgram::new(
                r.installed.shared_match_registry().unwrap(),
                select.record().unwrap(),
            )
            .unwrap();
            let StepResult::Rows(cols) = program.result() else {
                panic!("selected rows")
            };
            assert_eq!(cols[1], ResultColumn::Value { optional });
            let result = r.run(select.clone(), read).await.unwrap();
            assert_eq!(
                result["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| &row[1])
                    .collect::<Vec<_>>(),
                cells.as_array().unwrap().iter().collect::<Vec<_>>()
            );
            assert_eq!(
                r.run(select.offset(1).limit(2), read).await.unwrap()["rows"][0][0][3],
                "C"
            );
            assert_eq!(
                r.run(
                    p.step()
                        .reduce(vec![], vec![(Count, None), (Sum, Some(value))]),
                    read
                )
                .await
                .unwrap()["rows"],
                json!([["3", total]])
            );
        }
        // A key lookup read by an answer is matched like any other thing:
        // the missing company "NOPE" leaves no rows, and the count is 0.
        let missing = nil.field(attr("score"));
        assert_eq!(
            r.run(
                select(vec![
                    Column::Model(p.clone()),
                    Column::Value(missing.clone())
                ]),
                read
            )
            .await
            .unwrap()["rows"],
            json!([])
        );
        assert_eq!(
            r.run(
                p.step()
                    .reduce(vec![], vec![(Count, None), (Sum, Some(missing))]),
                read
            )
            .await
            .unwrap()["rows"],
            json!([["0", "0"]])
        );
        let e = Thing::subtypes(ty("employee"));
        let e = e.and(e.field(attr("code")).compare(
            type_bridge_contract::migration_assertion::ValueComparator::Equal,
            &p.field(attr("code")),
        ));
        let optional = select(vec![
            Column::Model(p.clone()),
            Column::Optional(e.clone()),
            Column::Value(e.field(attr("score"))),
        ])
        .sort(vec![
            (e.field(attr("score")), OrderDirection::Ascending),
            (p.field(attr("code")), OrderDirection::Ascending),
        ]);
        let two = r.run(optional.limit(2), read).await.unwrap();
        assert_eq!(two["rows"].as_array().unwrap().len(), 2);
        assert!(two["rows"][0][1].is_null() && two["rows"][1][1].is_null());
        assert!(r.run(optional.first(), read).await.is_ok());
        assert_eq!(
            r.run(optional.one(), read).await.unwrap_err(),
            "query_model_exactly_one"
        );
        // The sort after the write matches the missing company there: the
        // write has run for every person, and no row is left to answer.
        let written = p
            .set(vec![(
                OwnsFactId::new(ty("person"), attr("score")).unwrap(),
                Value::literal(CanonicalValue::Long(7)),
            )])
            .sort(vec![(nil.field(attr("name")), OrderDirection::Ascending)])
            .limit(2);
        assert_eq!(
            r.run(written, TransactionKind::Write).await.unwrap()["rows"],
            json!([])
        );
        assert_eq!(
            r.run(
                p.step()
                    .reduce(vec![], vec![(Sum, Some(p.field(attr("score"))))]),
                read
            )
            .await
            .unwrap()["rows"],
            json!([["21"]])
        );
        let deleted = r
            .run(p.delete().limit(2), TransactionKind::Write)
            .await
            .unwrap();
        let rows = deleted["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row[0][2] == true));
        assert_eq!(r.run(p.step().count(), read).await.unwrap()["value"], 0);
    }
    each_route(check).await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_put_answers_what_each_row_matches_or_inserts() {
    use type_bridge_contract::{
        query_steps::{Value, put, put_exact_many, put_many},
        schema::OwnsFactId,
    };

    each_route(async |r| {
        r.db.execute_raw(
            r#"insert $x isa organisation, has name "B"; $y isa organisation, has name "B";"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let org = ty("organisation");
        let name = OwnsFactId::new(ty("party"), attr("name")).unwrap();
        let literal = |s: &str| Value::literal(super::text(s).unwrap());
        let row = |value| vec![(name.clone(), value)];
        let batch = |names: &[&str]| {
            put_many(
                org.clone(),
                names.iter().map(|s| row(literal(s)).into()).collect(),
            )
        };
        let iids = |rows: Json| {
            let mut iids = rows["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[0][1].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            iids.sort_unstable();
            iids
        };
        let write = async |step| iids(r.run(step, TransactionKind::Write).await.unwrap());
        let stored = async || {
            iids(
                r.run(Thing::exact(org.clone()).step(), TransactionKind::Read)
                    .await
                    .unwrap(),
            )
        };
        let dup = stored().await;
        assert_eq!(dup.len(), 2);
        let person = Thing::get(ty("person"), attr("code"), literal("B"));
        for step in [
            put(org.clone(), row(literal("B")), vec![]).0,
            put(org.clone(), row(person.field(attr("code"))), vec![]).0,
            batch(&["B"]),
        ] {
            assert_eq!(write(step).await, dup);
            assert_eq!(stored().await, dup);
        }
        let mixed = write(batch(&["fresh", "B"])).await;
        assert_eq!(mixed.len(), 3);
        assert!(dup.iter().all(|iid| mixed.contains(iid)));
        assert_eq!(stored().await, mixed);
        assert_eq!(
            staged_live::row_count(
                r.db,
                r#"match $o isa organisation, has name "fresh"; select $o;"#
            )
            .await,
            1
        );

        // Each row's put runs on its own: two rows naming a new "a" put an
        // organisation each, as TypeDB's put of two given rows does, and the
        // answer is the two organisations, once each.
        let repeated = write(batch(&["a", "a"])).await;
        assert_eq!(repeated.len(), 2);
        assert!(repeated.iter().all(|iid| !mixed.contains(iid)));
        assert_eq!(
            staged_live::row_count(
                r.db,
                r#"match $o isa organisation, has name "a"; select $o;"#
            )
            .await,
            2
        );
        let mut all = mixed;
        all.extend(repeated);
        all.sort_unstable();
        assert_eq!(stored().await, all);

        // The first row matches every organisation, including the seeded
        // company in plain mode. The second matches the two Bs again.
        let overlapping = || vec![vec![].into(), row(literal("B")).into()];
        let mut twice = all.clone();
        twice.extend(dup);
        twice.sort_unstable();
        assert_eq!(
            write(put_exact_many(org.clone(), overlapping())).await,
            twice
        );

        let companies = async || {
            iids(
                r.run(Thing::exact(ty("company")).step(), TransactionKind::Read)
                    .await
                    .unwrap(),
            )
        };
        let seeded = companies().await;
        assert_eq!(seeded.len(), 1);
        twice.extend(seeded.clone());
        twice.sort_unstable();
        assert_eq!(write(put_many(org.clone(), overlapping())).await, twice);
        assert_eq!(companies().await, seeded);
        assert_eq!(stored().await, all);
    })
    .await;
}

/// The shop cast: Pen 2, Mug 5, Coke 19, with 3, 4 and 9 in stock. Items dearer than some cheap item
/// (under 10) are the rows (Mug, Pen), (Coke, Pen), (Coke, Mug): three
/// rows, two items. Danial and Mina have an order each, Jack two, and
/// Alice none. Danial's order totals 30 and has a line of Coke; Jack's
/// total 12, with lines of Pen and Mug, and 40, with a line of Pen; Mina's
/// has no total and no line yet.
const SHOP_YAML: &str = "format: typebridge.schema/v2
attributes:
  name: {value: string}
  price: {value: integer}
  stock: {value: integer}
  code: {value: string}
  tag: {value: string}
  total: {value: integer}
  smallest-total: {value: integer}
entities:
  item: {owns: {name: {key: true}, price: {}, stock: {}, tag: {card: {min: 0, max: 3}}}}
  account: {owns: {code: {key: true}, smallest-total: {}}}
relations:
  restock-note: {relates: {noted: {}}}
  order: {relates: {buyer: {}}, owns: {total: {}}}
  holding: {relates: {held: {}}}
  line: {relates: {order: {}, product: {}}}
plays:
  item: {restock-note: [noted], line: [product]}
  account: {order: [buyer], holding: [held]}
  order: {line: [order]}
";
const SHOP_DEFINE: &str = "define attribute name, value string; attribute price, value integer;
attribute stock, value integer; attribute code, value string; attribute tag, value string;
attribute total, value integer; attribute smallest-total, value integer;
entity item, owns name @key, owns price, owns stock, owns tag @card(0..3), plays restock-note:noted,
plays line:product;
entity account, owns code @key, owns smallest-total, plays order:buyer, plays holding:held;
relation restock-note, relates noted; relation order, relates buyer, owns total, plays line:order;
relation holding, relates held; relation line, relates order, relates product;";
const SHOP_RESET: &str = "match { $x isa item; } or { $x isa account; } or { $x isa restock-note; }
or { $x isa order; } or { $x isa holding; } or { $x isa line; }; delete $x;";
const SHOP_SEED: &str = r#"insert $pen isa item, has name "Pen", has price 2, has stock 3,
has tag "red", has tag "blue";
$mug isa item, has name "Mug", has price 5, has stock 4, has tag "red";
$coke isa item, has name "Coke", has price 19, has stock 9;
$alice isa account, has code "alice"; $danial isa account, has code "danial";
$jack isa account, has code "jack"; $mina isa account, has code "mina";
$o1 isa order, links (buyer: $danial), has total 30; $o2 isa order, links (buyer: $jack), has total 12;
$o3 isa order, links (buyer: $jack), has total 40; $o4 isa order, links (buyer: $mina);
$l1 isa line, links (order: $o1, product: $coke); $l2 isa line, links (order: $o2, product: $pen);
$l3 isa line, links (order: $o2, product: $mug); $l4 isa line, links (order: $o3, product: $pen);"#;

impl Route<'_> {
    /// The statement's TypeQL, as `explain` renders it.
    fn typeql(&self, step: &Step) -> String {
        explain(self.installed, step)
    }
}

/// The TypeQL `step` lowers to on `installed`, as `explain` renders it.
fn explain(installed: &InstalledRuntimeProjection, step: &Step) -> String {
    StepProgram::new(
        installed.shared_match_registry().unwrap(),
        step.record().unwrap(),
    )
    .unwrap()
    .explain()
    .unwrap()
    .text()
}

/// The item names a model read answers, one per row, sorted.
fn item_names(answer: &Json) -> Vec<String> {
    let mut names = answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row[0].as_array().unwrap()[3..]
                .iter()
                .find_map(|cell| cell.as_str().filter(|s| ["Pen", "Mug", "Coke"].contains(s)))
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// How often the TypeQL selects and deduplicates.
fn selects_and_distincts(typeql: &str) -> (usize, usize) {
    (
        typeql.matches("select $").count(),
        typeql.matches("distinct;").count(),
    )
}

/// A read of the dearer items answers a model per row, Coke twice; with
/// `select` and `distinct` written before the answer, each item once. The
/// TypeQL has exactly the `select` and `distinct` written, besides the
/// answer's own `select` of its columns. As the answer, `select([dearer])`
/// leaves the cheap item of each row in place: the cheap prices sum to 9
/// (Pen, Pen, Mug), as `match ...; reduce $s = sum($cp);` does. With
/// `distinct` after it the `select` is a stage and the cheap items are
/// matched afresh beside Mug and Coke: 14, as `select $d; distinct; match
/// $c isa item, has price $cp2; $cp2 < 10; reduce $s = sum($cp2);` does.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn select_and_distinct_answer_each_dearer_item_once() {
    use type_bridge_contract::{query_plan::Reducer, query_steps::plan};
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let (cheap, dearer, _) = rows_reference::cheap_and_dearer();
            let read = TransactionKind::Read;
            let per_row = dearer.step();
            let per_item = plan(&[
                dearer.step(),
                select(vec![Column::Model(dearer.clone())]).distinct(),
            ]);
            let answer = "limit 100001; select $item;";
            let typeql = r.typeql(&per_row);
            assert!(typeql.contains(answer), "{typeql}");
            assert_eq!(selects_and_distincts(&typeql), (1, 0), "{typeql}");
            assert_eq!(
                item_names(&r.run(per_row.clone(), read).await.unwrap()),
                ["Coke", "Coke", "Mug"]
            );
            // The row cap follows the distinct items, in TypeDB's order.
            let typeql = r.typeql(&per_item);
            assert!(
                typeql.contains("select $item; distinct; limit 100001;"),
                "{typeql}"
            );
            assert_eq!(selects_and_distincts(&typeql), (2, 1), "{typeql}");
            assert_eq!(
                item_names(&r.run(per_item.clone(), read).await.unwrap()),
                ["Coke", "Mug"]
            );

            let typeql = r.typeql(&per_row.count());
            assert_eq!(selects_and_distincts(&typeql), (0, 0), "{typeql}");
            assert_eq!(r.run(per_row.count(), read).await.unwrap()["value"], 3);
            let typeql = r.typeql(&per_item.count());
            assert!(
                typeql.contains("select $item; distinct; reduce"),
                "{typeql}"
            );
            assert_eq!(selects_and_distincts(&typeql), (1, 1), "{typeql}");
            assert_eq!(r.run(per_item.count(), read).await.unwrap()["value"], 2);

            let cheap_prices = |rows: &Step| {
                rows.reduce(
                    vec![],
                    vec![(Reducer::Sum, Some(cheap.field(attr("price"))))],
                )
            };
            let answered = plan(&[dearer.step(), select(vec![Column::Model(dearer.clone())])]);
            assert_eq!(
                r.run(cheap_prices(&answered), read).await.unwrap()["rows"],
                json!([["9"]])
            );
            assert_eq!(
                r.run(cheap_prices(&answered.distinct()), read)
                    .await
                    .unwrap()["rows"],
                json!([["14"]])
            );
        },
    )
    .await;
}

/// A collected column is not matched by a `select` that another step
/// follows. With `distinct` after it the `select` is a stage: the dearer
/// rows (Mug, Coke, Coke) give each item once, so a count says 2, as
/// `select $item; distinct; reduce count;` does (a required match of the
/// notes, none in the cast, would leave none), and the rows answer each
/// item with its empty list of notes. A write can also collect after
/// it has changed the stock that first qualified the rows.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_collected_column_before_another_step_keeps_the_other_columns_rows() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId, value::CanonicalValue};
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            use type_bridge_contract::migration_assertion::ValueComparator::Greater;
            let (_, dearer, _) = rows_reference::cheap_and_dearer();
            let zero = Value::literal(CanonicalValue::Long(0));
            let dearer = dearer.and(dearer.field(attr("stock")).compare(Greater, &zero));
            let note = Thing::exact(TypeId::new(TypeKind::Relation, "restock-note").unwrap());
            let note = note.and(note.links(RoleId::new("restock-note", "noted").unwrap(), &dearer));
            let rows = select(vec![Column::Model(dearer.clone()), Column::Collect(note)]);
            let read = TransactionKind::Read;
            let once = rows.distinct();
            assert_eq!(r.run(once.count(), read).await.unwrap()["value"], 2);
            let once = r.run(once, read).await.unwrap();
            assert_eq!(item_names(&once), ["Coke", "Mug"]);
            for row in once["rows"].as_array().unwrap() {
                assert_eq!(row[1], json!([]));
            }
            let stock = OwnsFactId::new(ty("item"), attr("stock")).unwrap();
            let zeroed = dearer.set(vec![(stock, zero)]);
            let collected = type_bridge_contract::query_steps::plan(&[zeroed, rows]);
            let write = TransactionKind::Write;
            assert_eq!(
                r.run(collected.one(), write).await.unwrap_err(),
                "query_model_exactly_one"
            );
            let sold = "match $i isa item, has stock 0; select $i;";
            assert_eq!(super::row_count(r.db, sold).await, 0);
            r.db.execute_raw(
                r#"match $i isa item, has name "Coke";
                   insert $a isa restock-note, links (noted:$i); $b isa restock-note, links (noted:$i);"#,
                TxType::Write,
            ).await.unwrap();
            let typeql = r.typeql(&collected);
            assert_eq!(typeql.matches("update ").count(), 1, "{typeql}");
            let answer = r.run(collected.clone(), write).await.unwrap();
            assert_eq!(item_names(&answer), ["Coke", "Coke", "Mug"]);
            let mut ids = Vec::new();
            for row in answer["rows"].as_array().unwrap() {
                let notes = row[1].as_array().unwrap();
                let coke = row[0].as_array().unwrap().contains(&json!("Coke"));
                if coke {
                    assert_eq!(notes.len(), 2);
                    let pair = notes.iter().map(|note| note[1].as_str().unwrap()).collect::<Vec<_>>();
                    assert!(pair[0] < pair[1]);
                    ids.push(pair);
                } else {
                    assert!(notes.is_empty());
                }
            }
            assert_eq!(ids[0], ids[1]);
            assert_eq!(super::row_count(r.db, sold).await, 2);
            assert_eq!(r.run(collected, write).await.unwrap()["rows"], json!([]));
        },
    )
    .await;
}

/// An insert is observable if any of the member lookups repeats it.
/// Check both a new relation and an existing set against the stored IIDs.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_write_collects_two_lists_beside_values_once() {
    use type_bridge_contract::query_steps::{insert, plan};
    use type_bridge_orm::session::backend::QueryResult;
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let account = Thing::exact(ty("account"));
            let relation = |name| TypeId::new(TypeKind::Relation, name).unwrap();
            let linked = |name, role| {
                let link = Thing::exact(relation(name));
                link.and(link.links(RoleId::new(name, role).unwrap(), &account))
            };
            let (holding, _) = insert(
                relation("holding"),
                vec![],
                vec![(RoleId::new("holding", "held").unwrap(), account.clone())],
            );
            let selection = select(vec![
                Column::Collect(linked("order", "buyer")),
                Column::Value(account.field(attr("code"))),
                Column::Collect(linked("holding", "held")),
                Column::Value(account.field(attr("smallest-total"))),
            ]);
            let step = plan(&[holding, selection]);
            assert_eq!(r.typeql(&step).matches("insert ").count(), 1);
            let answer = r.run(step, TransactionKind::Write).await.unwrap();
            let mut rows = Vec::new();
            for row in answer["rows"].as_array().unwrap() {
                let ids = |column: &Json| {
                    column
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|model| model[1].as_str().unwrap().to_owned())
                        .collect::<Vec<_>>()
                };
                assert!(row[3].is_null(), "{row}");
                rows.push((
                    row[1].as_str().unwrap().to_owned(),
                    ids(&row[0]),
                    ids(&row[2]),
                ));
            }
            rows.sort();
            assert_eq!(
                rows.iter()
                    .map(|(code, orders, holds)| (code.as_str(), orders.len(), holds.len()))
                    .collect::<Vec<_>>(),
                [
                    ("alice", 0, 1),
                    ("danial", 1, 1),
                    ("jack", 2, 1),
                    ("mina", 1, 1)
                ]
            );
            let QueryResult::Rows(raw) =
                r.db.execute_raw(
                    r#"match $a isa account, has code $c; $h isa holding, links (held: $a);
                    try { $o isa order, links (buyer:$a); }; select $c, $h, $o;"#,
                    TxType::Read,
                )
                .await
                .unwrap()
            else {
                panic!("rows")
            };
            assert_eq!(raw.len(), 5);
            for (code, orders, holdings) in rows {
                let matching = raw.iter().filter(|row| row["c"]["value"] == code);
                let mut stored = Vec::new();
                for row in matching {
                    assert_eq!(row["h"]["iid"], holdings[0]);
                    stored.extend(row["o"]["iid"].as_str().map(str::to_owned));
                }
                stored.sort();
                assert_eq!(orders, stored);
            }
            assert_eq!(
                super::row_count(r.db, "match $h isa holding; select $h;").await,
                4
            );
        },
    )
    .await;
}

/// A write runs once per row: a restock note per dearer row stores three,
/// and a holding per account with an order stores four (Jack has two
/// orders). With `select` and `distinct` before the insert, once per
/// thing: two notes, three holdings.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn select_and_distinct_before_an_insert_write_once_per_thing() {
    use type_bridge_contract::query_steps::{insert, plan};
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let (_, dearer, _) = rows_reference::cheap_and_dearer();
            let (note, _) = insert(
                TypeId::new(TypeKind::Relation, "restock-note").unwrap(),
                vec![],
                vec![(
                    RoleId::new("restock-note", "noted").unwrap(),
                    dearer.clone(),
                )],
            );
            let account = Thing::exact(ty("account"));
            let order = Thing::exact(TypeId::new(TypeKind::Relation, "order").unwrap());
            let order = order.and(order.links(RoleId::new("order", "buyer").unwrap(), &account));
            let (holding, _) = insert(
                TypeId::new(TypeKind::Relation, "holding").unwrap(),
                vec![],
                vec![(RoleId::new("holding", "held").unwrap(), account.clone())],
            );
            let once = |thing: &Thing| select(vec![Column::Model(thing.clone())]).distinct();
            let notes = "match $n isa restock-note; select $n;";
            let holdings = "match $h isa holding; select $h;";
            let mut stored = (0, 0);
            for (steps, written, typeql) in [
                (vec![dearer.step(), note.clone()], (3, 0), None),
                (
                    vec![dearer.step(), once(&dearer), note.clone()],
                    (2, 0),
                    Some("select $item; distinct; insert $restock_note"),
                ),
                (vec![order.step(), holding.clone()], (0, 4), None),
                (
                    vec![order.step(), once(&account), holding.clone()],
                    (0, 3),
                    Some("select $account; distinct; insert $holding"),
                ),
            ] {
                let step = plan(&steps).count();
                let text = r.typeql(&step);
                let expected = typeql.map_or((0, 0), |written| {
                    assert!(text.contains(written), "{text}");
                    (1, 1)
                });
                assert_eq!(selects_and_distincts(&text), expected, "{text}");
                let rows = written.0 + written.1;
                let answer = r.run(step, TransactionKind::Write).await.unwrap();
                assert_eq!(answer["value"], rows, "{text}");
                stored = (stored.0 + written.0, stored.1 + written.1);
                assert_eq!(super::row_count(r.db, notes).await, stored.0);
                assert_eq!(super::row_count(r.db, holdings).await, stored.1);
            }
        },
    )
    .await;
}

/// The examples of the reference's "Rows" section
/// (`docs/reference/query-plan.md`): the core spelling each one shows and
/// the statement it builds, on the shop cast or the person family. The
/// stories above and below measure what each answers and stores.
mod rows_reference {
    use super::*;
    use type_bridge_contract::{
        query_plan::{ArithOp, Reducer},
        query_steps::{Value, insert, optional, plan, put},
        schema::OwnsFactId,
        value::CanonicalValue,
    };

    fn relation(name: &str) -> TypeId {
        TypeId::new(TypeKind::Relation, name).unwrap()
    }
    fn long(n: i64) -> Value {
        Value::literal(CanonicalValue::Long(n))
    }
    fn price() -> OwnsFactId {
        OwnsFactId::new(ty("item"), attr("price")).unwrap()
    }
    fn person(code: &str) -> Thing {
        Thing::get(
            ty("person"),
            attr("code"),
            Value::literal(super::super::text(code).unwrap()),
        )
    }
    /// The cheap items, the items dearer than one of them, and the
    /// dearer item's price as its condition reads it.
    pub(super) fn cheap_and_dearer() -> (Thing, Thing, Value) {
        use type_bridge_contract::migration_assertion::ValueComparator::{Greater, Less};
        let cheap = Thing::exact(ty("item"));
        let cheap = cheap.and(cheap.field(attr("price")).compare(Less, &long(10)));
        let dearer = Thing::exact(ty("item"));
        let dearer_price = dearer.field(attr("price"));
        let dearer = dearer.and(dearer_price.compare(Greater, &cheap.field(attr("price"))));
        (cheap, dearer, dearer_price)
    }
    fn account_with_order() -> (Thing, Thing) {
        let account = Thing::exact(ty("account"));
        let order = Thing::exact(relation("order"));
        let order = order.and(order.links(RoleId::new("order", "buyer").unwrap(), &account));
        (account, order)
    }
    fn note(dearer: &Thing) -> (Step, Step) {
        let players = || {
            vec![(
                RoleId::new("restock-note", "noted").unwrap(),
                dearer.clone(),
            )]
        };
        (
            insert(relation("restock-note"), vec![], players()).0,
            put(relation("restock-note"), vec![], players()).0,
        )
    }

    /// Each example's name, the core spelling the reference shows, whether
    /// it runs on the shop cast (else the person family), and the statement.
    pub(super) fn examples() -> Vec<(&'static str, &'static str, bool, Step)> {
        let (cheap, dearer, dearer_price) = cheap_and_dearer();
        let (account, order) = account_with_order();
        let (note, put_note) = note(&dearer);
        // Each account's smallest order total; Mina's order has none.
        let per_account = order.step().reduce(
            vec![Value::thing(&account)],
            vec![(Reducer::Min, Some(order.field(attr("total"))))],
        );
        let smallest = per_account.outputs()[0].clone();
        let smallest_total = || OwnsFactId::new(ty("account"), attr("smallest-total")).unwrap();
        let once = |thing: &Thing| select(vec![Column::Model(thing.clone())]).distinct();
        let holding = insert(
            relation("holding"),
            vec![],
            vec![(RoleId::new("holding", "held").unwrap(), account.clone())],
        )
        .0;
        let persons = Thing::subtypes(ty("person"));
        let score = |t: &Thing| OwnsFactId::new(t.type_id().clone(), attr("score")).unwrap();
        let set_seven = persons.set(vec![(score(&persons), long(7))]);
        let nope = Thing::get(
            ty("company"),
            attr("cid"),
            Value::literal(super::super::text("NOPE").unwrap()),
        );
        vec![
            (
                "dearer-count",
                "dearer.step().count()",
                true,
                dearer.step().count(),
            ),
            (
                "holdings",
                "plan(&[order.step(), holding]).count()",
                true,
                plan(&[order.step(), holding.clone()]).count(),
            ),
            ("dearer-read", "dearer.step()", true, dearer.step()),
            (
                "dearer-once",
                "plan(&[dearer.step(), select(vec![Column::Model(dearer.clone())]).distinct()]).count()",
                true,
                plan(&[dearer.step(), once(&dearer)]).count(),
            ),
            (
                "cheap-afresh",
                "plan(&[dearer.step(), select(vec![Column::Model(dearer.clone())]), cheap.step()]).count()",
                true,
                plan(&[
                    dearer.step(),
                    select(vec![Column::Model(dearer.clone())]),
                    cheap.step(),
                ])
                .count(),
            ),
            (
                "notes",
                "plan(&[dearer.step(), note]).count()",
                true,
                plan(&[dearer.step(), note]).count(),
            ),
            (
                "put-notes",
                "plan(&[dearer.step(), put_note]).count()",
                true,
                plan(&[dearer.step(), put_note]).count(),
            ),
            (
                "set-price",
                "dearer.set(vec![(price, cheap.field(price))]).count()",
                true,
                dearer
                    .set(vec![(price(), cheap.field(attr("price")))])
                    .count(),
            ),
            (
                "delete-dearer",
                "dearer.delete().count()",
                true,
                dearer.delete().count(),
            ),
            (
                "unset-price",
                "dearer.unset(vec![price]).count()",
                true,
                dearer.unset(vec![price()]).count(),
            ),
            (
                "delete-orders",
                "plan(&[order.step(), order.delete(), Thing::exact(item).step()]).count()",
                true,
                plan(&[
                    order.step(),
                    order.delete(),
                    Thing::exact(ty("item")).step(),
                ])
                .count(),
            ),
            (
                "set-then-nope",
                "plan(&[persons.set(score = 7), person(\"NOPE\").step()]).count()",
                false,
                plan(&[set_seven.clone(), person("NOPE").step()]).count(),
            ),
            (
                "nope-then-set",
                "plan(&[person(\"NOPE\").step(), persons.set(score = 7)]).count()",
                false,
                plan(&[person("NOPE").step(), set_seven]).count(),
            ),
            (
                "kept-prices",
                "dearer.set(price = 1).reduce(sum dearer_price)",
                true,
                dearer
                    .set(vec![(price(), long(1))])
                    .reduce(vec![], vec![(Reducer::Sum, Some(dearer_price))]),
            ),
            (
                "new-prices",
                "dearer.set(price = 1).reduce(sum dearer.field(price))",
                true,
                dearer.set(vec![(price(), long(1))]).reduce(
                    vec![],
                    vec![(Reducer::Sum, Some(dearer.field(attr("price"))))],
                ),
            ),
            (
                "sell-one",
                "plan(&[items.set(stock = old - 1), select(vec![Column::Model(items), Column::Value(old), Column::Value(items.field(stock))])])",
                true,
                {
                    let items = Thing::subtypes(ty("item"));
                    let old = items.field(attr("stock"));
                    let stock = OwnsFactId::new(ty("item"), attr("stock")).unwrap();
                    let sold = Value::arith(ArithOp::Sub, old.clone(), long(1));
                    plan(&[
                        items.set(vec![(stock, sold)]),
                        select(vec![
                            Column::Model(items.clone()),
                            Column::Value(old),
                            Column::Value(items.field(attr("stock"))),
                        ]),
                    ])
                },
            ),
            (
                "score-column",
                "select(vec![Column::Value(persons.field(score))])",
                false,
                select(vec![Column::Value(persons.field(attr("score")))]),
            ),
            (
                "score-sorted",
                "select(vec![Column::Value(persons.field(score))]).sort(score asc)",
                false,
                select(vec![Column::Value(persons.field(attr("score")))]).sort(vec![(
                    persons.field(attr("score")),
                    OrderDirection::Ascending,
                )]),
            ),
            (
                "smallest-optional",
                "optional(&per_account.set(&account, vec![(smallest_total, smallest)])).count()",
                true,
                optional(&per_account.set(&account, vec![(smallest_total(), smallest.clone())]))
                    .count(),
            ),
            (
                "smallest-required",
                "per_account.set(&account, vec![(smallest_total, smallest.required())]).count()",
                true,
                per_account
                    .set(&account, vec![(smallest_total(), smallest.required())])
                    .count(),
            ),
            (
                "missing-lookup",
                "select(vec![Column::Model(persons), Column::Value(company(\"NOPE\").field(score))])",
                false,
                select(vec![
                    Column::Model(persons.clone()),
                    Column::Value(nope.field(attr("score"))),
                ]),
            ),
        ]
    }

    /// The example called `name`.
    pub(super) fn example(name: &str) -> Step {
        examples()
            .into_iter()
            .find(|e| e.0 == name)
            .map(|e| e.3)
            .unwrap()
    }

    fn sorted(mut names: Vec<&str>) -> Vec<&str> {
        names.sort_unstable();
        names
    }

    fn words(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Each `<!-- rows-example: name -->` of the reference shows this
    /// table's spelling and, up to line breaks, the first statement its
    /// statement lowers to; the reference shows every example once.
    #[test]
    fn the_rows_reference_shows_what_each_example_lowers_to() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/reference/query-plan.md"
        );
        let document = std::fs::read_to_string(path).unwrap();
        let shown = document
            .split("<!-- rows-example: ")
            .skip(1)
            .map(|example| {
                let (name, rest) = example.split_once(" -->").unwrap();
                let (_, rest) = rest.split_once("```rust\n").unwrap();
                let (code, rest) = rest.split_once("\n```").unwrap();
                let (_, rest) = rest.split_once("```typeql\n").unwrap();
                let (typeql, _) = rest.split_once("\n```").unwrap();
                (name, code, typeql)
            })
            .collect::<Vec<_>>();
        let (shop, family) = (projection(SHOP_YAML).0, projection(YAML).0);
        let mut examples = examples();
        assert_eq!(
            sorted(shown.iter().map(|e| e.0).collect()),
            sorted(examples.iter().map(|e| e.0).collect())
        );
        for (name, code, typeql) in shown {
            let at = examples.iter().position(|e| e.0 == name).unwrap();
            let (_, spelling, on_shop, step) = examples.swap_remove(at);
            assert_eq!(code, spelling, "{name}");
            let lowered = explain(if on_shop { &shop } else { &family }, &step);
            let first = lowered.split("\n\n").next().unwrap();
            assert_eq!(words(typeql), words(first), "{name}");
        }
    }
}

/// Every write runs once per row. Coke is dearer than Pen and Mug, so it
/// fills two of the three dearer rows: a put of a note per row stores two
/// for Coke (the put does not see what its own stage put for an earlier
/// row); a set per row leaves Coke the value of its last row; a delete or
/// a clear of Coke in two rows does it once. Each counts the three rows.
/// A write's `exists()` is whether it ran on any row: setting the price of
/// the dearer rows answers true, and setting the stock of the items dearer
/// than 100 matches none, answers false and writes nothing, as `match $i
/// isa item, has price $p; $p > 100; update $i has stock == 0; reduce $n =
/// count;` answers 0.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn each_write_runs_once_per_dearer_row() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator, query_steps::Value, schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let notes = |name: &str| {
                format!(
                    r#"match $i isa item, has name "{name}"; $n isa restock-note, links (noted: $i); select $n;"#
                )
            };
            let priced = |name: &str, price: i64| {
                format!(r#"match $i isa item, has name "{name}", has price {price}; select $i;"#)
            };
            let items = "match $i isa item; select $i;";
            let unpriced = "match $i isa item; not { $i has price $p; }; select $i;";
            for name in ["put-notes", "set-price", "delete-dearer", "unset-price"] {
                r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
                r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
                let step = rows_reference::example(name);
                let counted = r.run(step, TransactionKind::Write).await.unwrap();
                assert_eq!(counted["value"], 3, "{name}");
                let db = r.db;
                match name {
                    "put-notes" => {
                        assert_eq!(super::row_count(db, &notes("Mug")).await, 1);
                        assert_eq!(super::row_count(db, &notes("Coke")).await, 2);
                    }
                    "set-price" => {
                        // Mug's one row writes Pen's 2; Coke's rows write 2
                        // and 5, and the last row's value stays. TypeDB
                        // gives no row order; 3.16 ends at 5.
                        assert_eq!(super::row_count(db, &priced("Mug", 2)).await, 1);
                        let coke =
                            super::row_count(db, &priced("Coke", 2)).await + super::row_count(db, &priced("Coke", 5)).await;
                        assert_eq!(coke, 1);
                    }
                    "delete-dearer" => {
                        assert_eq!(super::row_count(db, items).await, 1);
                        assert_eq!(super::row_count(db, &priced("Pen", 2)).await, 1);
                    }
                    _ => {
                        assert_eq!(super::row_count(db, unpriced).await, 2);
                        assert_eq!(super::row_count(db, &priced("Pen", 2)).await, 1);
                    }
                }
            }
            r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
            r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
            let write = TransactionKind::Write;
            let (cheap, dearer, _) = rows_reference::cheap_and_dearer();
            let price = OwnsFactId::new(ty("item"), attr("price")).unwrap();
            let ran = dearer.set(vec![(price, cheap.field(attr("price")))]).exists();
            assert_eq!(r.run(ran, write).await.unwrap()["value"], true);
            let item = Thing::exact(ty("item"));
            let long = |n| Value::literal(CanonicalValue::Long(n));
            let rich = item.and(
                item.field(attr("price"))
                    .compare(ValueComparator::Greater, &long(100)),
            );
            let stock = OwnsFactId::new(ty("item"), attr("stock")).unwrap();
            let none = rich.set(vec![(stock, long(0))]).exists();
            assert_eq!(r.run(none, write).await.unwrap()["value"], false);
            assert_eq!(
                super::row_count(r.db, "match $i isa item, has stock 0; select $i;").await,
                0
            );
        },
    )
    .await;
}

/// A handle that a `select` or `delete` dropped is matched afresh where it
/// is named again, and that match runs on the rows left, each once. After
/// `select(dearer)` the rows Mug, Coke, Coke are two rows to the match of
/// the cheap items (Pen, Mug): 4. After deleting the orders the rows
/// Danial, Jack, Jack, Mina are three rows to the match of the three
/// items: 9.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_match_after_select_or_delete_runs_on_each_remaining_row_once() {
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let afresh = rows_reference::example("cheap-afresh");
            assert_eq!(
                r.run(afresh, TransactionKind::Read).await.unwrap()["value"],
                4
            );
            let deleted = rows_reference::example("delete-orders");
            assert_eq!(
                r.run(deleted, TransactionKind::Write).await.unwrap()["value"],
                9
            );
            assert_eq!(
                super::row_count(r.db, "match $o isa order; select $o;").await,
                0
            );
        },
    )
    .await;
}

/// A value bound in scope is that binding, wherever it is read again. After
/// `select([score]).distinct()` the scores 1 and 2 are two rows, counted 2
/// and summed 3, as `match $p isa person, has score $s; select $s;
/// distinct;` answers: no person is matched again. A sum or group key
/// after a raise reads the scores the raise read (B 1, C 2), not the
/// written ones.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_a_value_in_scope_is_the_binding_it_was_first_read_as() {
    use type_bridge_contract::{
        query_plan::{ArithOp, Reducer},
        query_steps::Value,
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route(async |r| {
        let p = Thing::subtypes(ty("person"));
        let score = p.field(attr("score"));
        let read = TransactionKind::Read;
        let scores = select(vec![Column::Value(score.clone())]).distinct();
        let typeql = r.typeql(&scores);
        assert_eq!(typeql.matches("match").count(), 1, "{typeql}");
        assert_eq!(
            r.run(scores.clone(), read).await.unwrap()["rows"],
            json!([["1"], ["2"]])
        );
        assert_eq!(r.run(scores.count(), read).await.unwrap()["value"], 2);
        let sum = |step: &Step| step.reduce(vec![], vec![(Reducer::Sum, Some(score.clone()))]);
        assert_eq!(
            r.run(sum(&scores), read).await.unwrap()["rows"],
            json!([["3"]])
        );
        let scored = p.and(p.has(attr("score")));
        let raise = scored.set(vec![(
            OwnsFactId::new(ty("person"), attr("score")).unwrap(),
            Value::arith(
                ArithOp::Add,
                score.clone(),
                Value::literal(CanonicalValue::Long(1)),
            ),
        )]);
        let write = TransactionKind::Write;
        assert_eq!(
            r.run(sum(&raise), write).await.unwrap()["rows"],
            json!([["3"]])
        );
        // Now B 2, C 3: the next raise groups by 2 and 3, before it writes.
        let grouped = raise.reduce(vec![score.clone()], vec![(Reducer::Count, None)]);
        let mut groups = r.run(grouped, write).await.unwrap()["rows"]
            .as_array()
            .unwrap()
            .clone();
        groups.sort_by_key(|row| row[0].as_str().unwrap().to_owned());
        assert_eq!(json!(groups), json!([["2", "1"], ["3", "1"]]));
    })
    .await;
}

/// A `Value` handle is one TypeQL variable, also when a condition reads it
/// first. The dearer rows (Mug, Coke, Coke) set every price to 1: summed
/// through the handle their condition compared, the prices are those the
/// condition read, 5 + 19 + 19 = 43, as `match ... $d has price $dp; $dp >
/// $cp; update $d has price 1; reduce $s = sum($dp);` answers; through a new
/// handle of the price, read after the set, 3, as `... update $d has price
/// 1; match $d has price $dp2; reduce $s = sum($dp2);` answers. Selling one
/// of each item answers each item with the stock the set read and, through
/// a new handle, the stock it left: Pen 3 and 2, Mug 4 and 3, Coke 9 and 8,
/// as the TypeQL the reference shows answers.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_handle_keeps_what_it_first_read_and_a_new_handle_reads_the_write() {
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let write = TransactionKind::Write;
            for (name, sum) in [("kept-prices", "43"), ("new-prices", "3")] {
                r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
                r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
                let step = rows_reference::example(name);
                let answer = r.run(step, write).await.unwrap();
                assert_eq!(answer["rows"], json!([[sum]]), "{name}");
            }
            r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
            r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
            let sold = r
                .run(rows_reference::example("sell-one"), write)
                .await
                .unwrap();
            let mut stocks = sold["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        item_names(&json!({"rows": [row]}))[0].clone(),
                        row[1].clone(),
                        row[2].clone(),
                    )
                })
                .collect::<Vec<_>>();
            stocks.sort_by_key(|row| row.1.as_str().unwrap().to_owned());
            assert_eq!(
                json!(stocks),
                json!([["Pen", "3", "2"], ["Mug", "4", "3"], ["Coke", "9", "8"]])
            );
            assert_eq!(
                super::row_count(
                    r.db,
                    r#"match $i isa item, has name "Coke", has stock 8; select $i;"#
                )
                .await,
                1
            );
        },
    )
    .await;
}

/// An optional column keeps its rows when another step follows its
/// `select`: A, B and C are three rows, C's with its employee. With
/// `distinct` after it the `select` is a stage, and it still answers 3
/// rows with the employee optional, and counts 3.
/// Two sorts on the employee read both keys in its `try`, as one sort of
/// two keys does: C has no nickname and stays a row. Named again by a later
/// step, the employee is required there, as a later TypeQL match of it is:
/// one row.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_an_optional_column_keeps_its_rows_before_another_step() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator,
        query_steps::{ResultColumn, StepResult, plan},
    };
    each_route(async |r| {
        let p = Thing::subtypes(ty("person"));
        let e = Thing::exact(ty("employee"));
        let e = e.and(
            e.field(attr("code"))
                .compare(ValueComparator::Equal, &p.field(attr("code"))),
        );
        let read = TransactionKind::Read;
        let rows = select(vec![Column::Model(p.clone()), Column::Optional(e.clone())]);
        let employees = |answer: &Json| {
            let rows = answer["rows"].as_array().unwrap();
            (
                rows.len(),
                rows.iter().filter(|row| !row[1].is_null()).count(),
            )
        };
        assert_eq!(employees(&r.run(rows.clone(), read).await.unwrap()), (3, 1));
        let distinct = rows.distinct();
        assert_eq!(r.run(distinct.count(), read).await.unwrap()["value"], 3);
        assert!(matches!(
            &distinct.record().unwrap().result,
            StepResult::Rows(columns)
                if matches!(columns.as_slice(), [_, ResultColumn::Model { optional: true, .. }])
        ));
        assert_eq!(
            employees(&r.run(distinct.clone(), read).await.unwrap()),
            (3, 1)
        );
        // Sorted after the `select` stage, the employee's score is read in a
        // `try` of its own, as `select $p, $e; distinct; match try { $e has
        // score $s; }; sort $s;` does: the two persons who are not
        // employees keep their rows, first.
        let by_score = distinct.sort(vec![(e.field(attr("score")), OrderDirection::Ascending)]);
        let answer = r.run(by_score, read).await.unwrap();
        assert_eq!(employees(&answer), (3, 1));
        assert!(!answer["rows"][2][1].is_null());
        let key = |name: &str| (e.field(attr(name)), OrderDirection::Ascending);
        let two_sorts = rows.sort(vec![key("score")]).sort(vec![key("nick")]);
        let one_sort = rows.sort(vec![key("score"), key("nick")]);
        for sorted in [two_sorts, one_sort] {
            let typeql = r.typeql(&sorted);
            let rows_statement = typeql.split("\n\n").next().unwrap();
            assert_eq!(rows_statement.matches("match").count(), 1, "{typeql}");
            assert_eq!(employees(&r.run(sorted, read).await.unwrap()), (3, 1));
        }
        assert_eq!(
            employees(&r.run(plan(&[rows, e.step()]), read).await.unwrap()).0,
            1
        );
    })
    .await;
}

/// Alice and Danial each beside every item, sorted by the item's stock:
/// Pen has 4, Mug 3, and Coke no stock count.
const CATALOGUE_SEED: &str = r#"insert $pen isa item, has name "Pen", has price 2, has stock 4;
$mug isa item, has name "Mug", has price 5, has stock 3;
$coke isa item, has name "Coke", has price 19;
$alice isa account, has code "alice", has balance 10;
$danial isa account, has code "danial", has balance 100;"#;

/// A count equals its read. The accounts with an optional item, sorted by
/// the item's stock, read the stock in the item's `try`: six rows, Coke's
/// two included. Their count says 6, and past the first four rows there
/// are still rows (Pen's two), as TypeQL's `sort` before `reduce count` keeps them
/// (`match $a isa account; try { $i isa item; try { $i has stock $s; };
/// }; sort $s asc; reduce $c = count;` counts 6). Matching the stock
/// again after a `select` stage counts 4 and finds no row past the
/// fourth.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_a_count_of_a_sorted_read_counts_its_rows() {
    each_route_in(
        (PURCHASE_YAML, PURCHASE_DEFINE),
        (PURCHASE_RESET, CATALOGUE_SEED),
        async |r| {
            let account = Thing::exact(ty("account"));
            let item = Thing::exact(ty("item"));
            let sorted = select(vec![Column::Model(account), Column::Optional(item.clone())])
                .sort(vec![(item.field(attr("stock")), OrderDirection::Ascending)]);
            let read = TransactionKind::Read;
            let answer = r.run(sorted.clone(), read).await.unwrap();
            // Coke's absent stock sorts first ascending, then Mug and Pen.
            let items: Vec<_> = answer["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[1][3].as_str().unwrap())
                .collect();
            assert_eq!(items, ["Coke", "Coke", "Mug", "Mug", "Pen", "Pen"]);
            assert_eq!(r.run(sorted.count(), read).await.unwrap()["value"], 6);
            assert_eq!(
                r.run(sorted.offset(4).exists(), read).await.unwrap()["value"],
                true
            );
        },
    )
    .await;
}

/// After a `select` keeps a person, the person's rows still satisfy the
/// conditions it was matched with. B has the tags 1 and 2, so the tagged
/// persons are two rows of B; selecting B and naming it again with a score
/// as well matches only the score, on B's row once: 1, as `match $p isa
/// person, has tag $t; select $p; match $p has score $s;` counts. Matching
/// the tag again would count 2.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn step_a_kept_thing_is_not_matched_on_its_conditions_again() {
    use type_bridge_contract::query_steps::plan;
    each_route(async |r| {
        r.db.execute_raw(
            r#"match $b isa person, has code "B"; insert $b has tag 1; $b has tag 2;"#,
            TxType::Write,
        )
        .await
        .unwrap();
        let p = Thing::subtypes(ty("person"));
        let tagged = p.and(p.has(attr("tag")));
        let scored = tagged.and(p.has(attr("score")));
        let read = TransactionKind::Read;
        assert_eq!(
            r.run(tagged.step().count(), read).await.unwrap()["value"],
            2
        );
        let again = plan(&[
            tagged.step(),
            select(vec![Column::Model(p.clone())]),
            scored.step(),
        ])
        .count();
        let typeql = r.typeql(&again);
        assert_eq!(typeql.matches("has tag").count(), 1, "{typeql}");
        assert_eq!(r.run(again, read).await.unwrap()["value"], 1);
    })
    .await;
}

/// Jack orders again. The answer names his orders, which the insert did
/// not write: they are matched after the insert, so the new order is
/// beside each of his orders, the new one and his two earlier ones, three
/// rows, as `insert $o isa order, links (buyer:
/// $jack); match $h isa order, links (buyer: $jack); select $o, $h;` answers.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_write_answers_things_it_did_not_write() {
    use type_bridge_contract::query_steps::{Value, insert, plan};
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let order = TypeId::new(TypeKind::Relation, "order").unwrap();
            let buyer = RoleId::new("order", "buyer").unwrap();
            let jack = Thing::get(ty("account"), attr("code"), Value::literal(super::text("jack").unwrap()));
            let (ordered, created) = insert(order.clone(), vec![], vec![(buyer.clone(), jack.clone())]);
            let his = Thing::exact(order);
            let his = his.and(his.links(buyer, &jack));
            // The second run adds a second new order: four rows.
            for (column, expected) in [(Column::Model(his.clone()), 3), (Column::Optional(his.clone()), 4)] {
                let answer = r
                    .run(
                        plan(&[ordered.clone(), select(vec![Column::Model(created.clone()), column])]),
                        TransactionKind::Write,
                    )
                    .await
                    .unwrap();
                assert_eq!(answer["rows"].as_array().unwrap().len(), expected, "{answer}");
            }
            assert_eq!(
                super::row_count(r.db, r#"match $a isa account, has code "jack"; $o isa order, links (buyer: $a); select $o;"#).await,
                4
            );
        },
    )
    .await;
}

/// One handle is one TypeQL variable, the reference's handle table row by
/// row ("Stages run in order"). Pen has the tags red and blue, Mug red,
/// Coke none; the dear items are those over 3 (Mug 5, Coke 19). `t` is one
/// handle of an item's tag and `u` a second one; `alike` is a second item
/// with a tag equal to `t`. Each answer is the one TypeDB gives the
/// one-variable TypeQL the reference shows.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn one_handle_is_one_variable() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator::{Equal, Greater},
        query_plan::{ArithOp, Builtin, Reducer},
        query_steps::{Condition, Value, plan},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let item = Thing::exact(ty("item"));
            let t = item.field(attr("tag"));
            let u = item.field(attr("tag"));
            let price = item.field(attr("price"));
            let tag = |s: &str| Value::literal(super::text(s).unwrap());
            let is = |v: &Value, s: &str| v.compare(Equal, &tag(s));
            let dear = item.and(price.compare(Greater, &Value::literal(CanonicalValue::Long(3))));
            let alike = Thing::exact(ty("item"));
            let alike = alike.and(alike.field(attr("tag")).compare(Equal, &t));
            let stock = OwnsFactId::new(ty("item"), attr("stock")).unwrap();
            let zero = || vec![(stock.clone(), Value::literal(CanonicalValue::Long(0)))];
            let read = TransactionKind::Read;
            let write = TransactionKind::Write;
            let count =
                async |step: Step, kind| r.run(step.count(), kind).await.unwrap()["value"].clone();
            let reset = async || {
                r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
                r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
            };
            let stocks = async || {
                let mut rows = Vec::new();
                for name in ["Pen", "Mug", "Coke"] {
                    let query =
                        format!(r#"match $i isa item, has name "{name}", has stock 0; select $i;"#);
                    rows.push(super::row_count(r.db, &query).await);
                }
                rows
            };
            let not_blue = item.and(is(&t, "blue").not());
            // Read only inside one `not`: bound there.
            assert_eq!(count(not_blue.step(), read).await, 2);
            // Read at the top level and in blocks, in any order: one
            // top-level variable.
            assert_eq!(
                count(item.and(is(&t, "red")).and(is(&t, "blue")).step(), read).await,
                0
            );
            assert_eq!(
                count(
                    item.and(is(&t, "red")).and(is(&t, "blue").not()).step(),
                    read
                )
                .await,
                2
            );
            assert_eq!(
                count(
                    item.and(is(&t, "red").not()).and(is(&t, "blue")).step(),
                    read
                )
                .await,
                1
            );
            let any = |a, b| Condition::any(vec![is(&t, a), is(&t, b)]);
            assert_eq!(
                count(
                    item.and(any("red", "green")).and(is(&t, "blue")).step(),
                    read
                )
                .await,
                0
            );
            assert_eq!(
                count(item.and(any("red", "x")).and(any("blue", "y")).step(), read).await,
                0
            );
            assert_eq!(
                count(
                    item.and(is(&t, "red").not())
                        .and(is(&t, "blue").not())
                        .step(),
                    read
                )
                .await,
                0
            );
            // Two handles are two variables: the item with a red tag and no
            // blue one, and the item with neither.
            assert_eq!(
                count(
                    item.and(is(&t, "red")).and(is(&u, "blue").not()).step(),
                    read
                )
                .await,
                1
            );
            assert_eq!(
                count(
                    item.and(is(&t, "red").not())
                        .and(is(&u, "blue").not())
                        .step(),
                    read
                )
                .await,
                1
            );
            // Two handles are two variables as group keys and in a write
            // value too: `$item has tag $t; $item has tag $u; reduce $n =
            // count groupby $t, $u;` answers four pairs, and `let $s =
            // len($t) + len($u); update $item has stock == $s;` runs on 5
            // rows (Pen's four pairs and Mug's one).
            let pairs = r
                .run(
                    item.step()
                        .reduce(vec![t.clone(), u.clone()], vec![(Reducer::Count, None)]),
                    read,
                )
                .await
                .unwrap();
            let mut pairs = pairs["rows"].as_array().unwrap().clone();
            pairs.sort_by_key(|row| row.to_string());
            assert_eq!(
                json!(pairs),
                json!([
                    ["blue", "blue", "1"],
                    ["blue", "red", "1"],
                    ["red", "blue", "1"],
                    ["red", "red", "2"]
                ])
            );
            let length = |v: &Value| Value::call(Builtin::Length, vec![v.clone()]);
            let lengths = item.set(vec![(
                stock.clone(),
                Value::arith(ArithOp::Add, length(&t), length(&u)),
            )]);
            assert_eq!(count(lengths, write).await, 5);
            reset().await;
            // Read in a `not` and by a later stage: the top-level variable.
            let column = r
                .run(
                    plan(&[
                        not_blue.step(),
                        select(vec![Column::Model(item.clone()), Column::Value(t.clone())]),
                    ]),
                    read,
                )
                .await
                .unwrap();
            assert_eq!(item_names(&column), ["Mug", "Pen"]);
            assert!(
                column["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row[1] == "red")
            );
            let grouped = not_blue
                .step()
                .reduce(vec![t.clone()], vec![(Reducer::Count, None)]);
            assert_eq!(
                r.run(grouped, read).await.unwrap()["rows"],
                json!([["red", "2"]])
            );
            let sorted = not_blue
                .step()
                .sort(vec![(t.clone(), OrderDirection::Ascending)]);
            assert_eq!(
                item_names(&r.run(sorted, read).await.unwrap()),
                ["Mug", "Pen"]
            );
            let later = plan(&[not_blue.set(zero()), item.and(is(&t, "red")).step()]);
            assert_eq!(count(later, write).await, 2);
            assert_eq!(stocks().await, [1, 1, 0]);
            reset().await;
            // Read in an optional column's `try` and by a sort key: Coke,
            // without a tag, is no row.
            let other = Thing::exact(ty("item"));
            let other = other.and(other.field(attr("tag")).compare(Equal, &t));
            let optional = select(vec![
                Column::Model(item.clone()),
                Column::Optional(other.clone()),
            ])
            .sort(vec![(t.clone(), OrderDirection::Ascending)]);
            assert_eq!(
                item_names(&r.run(optional, read).await.unwrap()),
                ["Mug", "Mug", "Pen", "Pen", "Pen"]
            );
            // A group thing of an optional column stays optional: Coke,
            // with no tag, is TypeDB's absent group (`try { $other isa!
            // item; ... }; reduce $n = count groupby $other; select $other,
            // $n;`): Pen 3, Mug 2, absent 1. Before another step the three
            // groups each meet the three items: 9.
            let per_other = select(vec![
                Column::Model(item.clone()),
                Column::Optional(other.clone()),
            ])
            .reduce(vec![Value::thing(&other)], vec![(Reducer::Count, None)]);
            let met = per_other.outputs()[0].clone();
            let rows = r
                .run(
                    plan(&[
                        per_other.clone(),
                        select(vec![Column::Optional(other.clone()), Column::Value(met)]),
                    ]),
                    read,
                )
                .await
                .unwrap();
            let mut groups: Vec<(Json, Json)> = rows["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    let name = if row[0].is_null() {
                        Json::Null
                    } else {
                        json!(item_names(&json!({"rows": [row]}))[0])
                    };
                    (name, row[1].clone())
                })
                .collect();
            groups.sort_by_key(|group| group.0.to_string());
            assert_eq!(
                json!(groups),
                json!([["Mug", "2"], ["Pen", "3"], [null, "1"]])
            );
            assert_eq!(
                count(plan(&[per_other.clone(), item.step()]), read).await,
                9
            );
            // A dropped thing named again is matched afresh with its
            // conditions; a live handle names no thing again.
            assert_eq!(count(plan(&[dear.delete(), dear.step()]), write).await, 0);
            reset().await;
            let kept = plan(&[select(vec![Column::Value(price.clone())]), dear.set(zero())]);
            assert_eq!(count(kept, write).await, 6);
            assert_eq!(stocks().await, [0, 1, 1]);
            reset().await;
            let kept_thing = plan(&[
                select(vec![
                    Column::Model(item.clone()),
                    Column::Value(t.clone()),
                    Column::Model(alike.clone()),
                ]),
                select(vec![Column::Model(item.clone()), Column::Value(t.clone())]),
                select(vec![Column::Value(t.clone()), Column::Model(alike.clone())]),
            ]);
            assert_eq!(count(kept_thing, read).await, 5);
            let dropped_thing = plan(&[
                item.and(is(&t, "red")).step(),
                alike.step(),
                select(vec![Column::Value(t.clone())]),
                alike.step(),
            ]);
            assert_eq!(count(dropped_thing, read).await, 2);
            // A delete does not end a handle: the price read before it is
            // the deleted items' price, in a column, as a group key after
            // the items are named again (Pen deleted; Mug and Coke are in
            // its group), and in a sum after a sort.
            let prices = r
                .run(
                    plan(&[dear.delete(), select(vec![Column::Value(price.clone())])]),
                    write,
                )
                .await
                .unwrap();
            assert_eq!(prices["rows"], json!([["5"], ["19"]]));
            reset().await;
            let regrouped = plan(&[
                item.step()
                    .sort(vec![(price.clone(), OrderDirection::Ascending)])
                    .limit(1),
                item.delete(),
                item.step(),
            ])
            .reduce(vec![price.clone()], vec![(Reducer::Count, None)]);
            assert_eq!(
                r.run(regrouped, write).await.unwrap()["rows"],
                json!([["2", "2"]])
            );
            reset().await;
            // A thing named again reads its own conditions' handles
            // afresh, a kept sort key too: after Pen (2) is deleted, the
            // items dearer than their own price are none; the same
            // comparison on another item keeps Pen's price: Mug and Coke.
            let cheapest = item
                .step()
                .sort(vec![(price.clone(), OrderDirection::Ascending)])
                .limit(1);
            let own = item.and(item.field(attr("price")).compare(Greater, &price));
            assert_eq!(
                count(plan(&[cheapest.clone(), item.delete(), own.step()]), write).await,
                0
            );
            reset().await;
            let another = Thing::exact(ty("item"));
            let another = another.and(another.field(attr("price")).compare(Greater, &price));
            assert_eq!(
                count(plan(&[cheapest, item.delete(), another.step()]), write).await,
                2
            );
            reset().await;
            let summed = plan(&[
                item.step()
                    .sort(vec![(price.clone(), OrderDirection::Ascending)]),
                item.delete(),
            ])
            .reduce(vec![], vec![(Reducer::Sum, Some(price.clone()))]);
            assert_eq!(r.run(summed, write).await.unwrap()["rows"], json!([["26"]]));
            reset().await;
            // An optional column of the matched item is that variable: its
            // condition joins the match, `select $item, $item;`.
            let twice = select(vec![
                Column::Model(item.clone()),
                Column::Optional(dear.clone()),
            ]);
            let rows = r.run(twice, read).await.unwrap();
            assert_eq!(item_names(&rows), ["Coke", "Mug"]);
            assert!(
                rows["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row[0] == row[1]),
                "{rows}"
            );
            // A count before another step is a reduce stage: its output,
            // the number of items, is written on every item, matched
            // afresh after it (`reduce $n = count; match $item_2 isa! item;
            // update $item_2 has stock == $n;`).
            let items = item.step().count();
            let n = items.outputs()[0].clone();
            assert_eq!(
                count(items.set(&item, vec![(stock.clone(), n)]), write).await,
                3
            );
            assert_eq!(
                super::row_count(r.db, "match $i isa item, has stock 3; select $i;").await,
                3
            );
            reset().await;
            // A select or distinct after a reduce runs as TypeDB runs it:
            // `match $item isa! item; reduce $n = count; select $n;`
            // answers 3, and `try { $item has tag $t; }; reduce $c =
            // count($t) groupby $item; select $item, $c;` each item with
            // its number of tags (the row cap and its order are
            // `a_window_after_a_reduce_orders_by_the_things_of_its_rows`).
            let n = items.outputs()[0].clone();
            assert_eq!(
                r.run(plan(&[items.clone(), select(vec![Column::Value(n)])]), read)
                    .await
                    .unwrap()["rows"],
                json!([["3"]])
            );
            let per_item = item.step().reduce(
                vec![Value::thing(&item)],
                vec![(Reducer::Count, Some(t.clone()))],
            );
            let tags = per_item.outputs()[0].clone();
            let counted = r
                .run(
                    plan(&[
                        per_item.clone(),
                        select(vec![Column::Model(item.clone()), Column::Value(tags)]),
                    ]),
                    read,
                )
                .await
                .unwrap();
            let mut pairs: Vec<(String, Json)> = counted["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        item_names(&json!({"rows": [row]}))[0].clone(),
                        row[1].clone(),
                    )
                })
                .collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(
                json!(pairs),
                json!([["Coke", "0"], ["Mug", "1"], ["Pen", "2"]])
            );
            for step in [
                plan(&[per_item.clone(), select(vec![Column::Model(item.clone())])]),
                plan(&[items.clone(), select(vec![Column::Model(item.clone())])]),
            ] {
                assert_eq!(
                    item_names(&r.run(step, read).await.unwrap()),
                    ["Coke", "Mug", "Pen"]
                );
            }
            assert_eq!(
                r.run(per_item.distinct(), read).await.unwrap()["rows"]
                    .as_array()
                    .unwrap()
                    .len(),
                3
            );
            // A later step that names a group thing again keeps its
            // conditions whatever ends the statement; only the thing is the
            // kept variable. Per item then the dear item: `...groupby
            // $item; match $item has price $p; $p > 3;` counts 2 (Mug,
            // Coke), has no row over 100, sums their tag counts to 1. Per
            // alike item (Pen 3, Mug 2, absent 1) then the dear one: counts
            // 1 (Mug), no row over 100, sums 2. A bare later step makes the
            // optional group required, as `match $other isa! item;` after
            // the reduce does: Pen and Mug.
            let over = |thing: &Thing, floor: i64| {
                thing.and(
                    thing
                        .field(attr("price"))
                        .compare(Greater, &Value::literal(CanonicalValue::Long(floor))),
                )
            };
            let required = |floor| plan(&[per_item.clone(), over(&item, floor).step()]);
            let optional = |floor| plan(&[per_other.clone(), over(&other, floor).step()]);
            let per_other_n = per_other.outputs()[0].clone();
            let tags = per_item.outputs()[0].clone();
            let sum = async |step: Step, output: &Value| {
                r.run(
                    step.reduce(vec![], vec![(Reducer::Sum, Some(output.clone()))]),
                    read,
                )
                .await
                .unwrap()["rows"]
                    .clone()
            };
            let exists =
                async |step: Step| r.run(step.exists(), read).await.unwrap()["value"].clone();
            assert_eq!(count(required(3), read).await, 2);
            assert_eq!(exists(required(100)).await, false);
            assert_eq!(sum(required(3), &tags).await, json!([["1"]]));
            assert_eq!(
                item_names(&r.run(required(3), read).await.unwrap()),
                ["Coke", "Mug"]
            );
            assert_eq!(count(optional(3), read).await, 1);
            assert_eq!(exists(optional(100)).await, false);
            assert_eq!(sum(optional(3), &per_other_n).await, json!([["2"]]));
            assert_eq!(
                item_names(&r.run(optional(3), read).await.unwrap()),
                ["Mug"]
            );
            let bare = plan(&[per_other.clone(), other.step()]);
            assert_eq!(count(bare.clone(), read).await, 2);
            assert_eq!(
                item_names(&r.run(bare, read).await.unwrap()),
                ["Mug", "Pen"]
            );
            // The alike item stays optional after the reduce, so a write of
            // it is refused before anything is sent, as TypeDB refuses
            // `reduce $n = count groupby $other; match $other has price $p;
            // $p > 3; update $other has stock 0;` (`REP252`, also after
            // that later match). Fails if the write's own naming makes the
            // item required and it runs on Mug.
            let before = stocks().await;
            let zeroed = plan(&[per_other.clone(), over(&other, 3).set(zero())]);
            assert_eq!(
                r.run(zeroed.count(), write).await.unwrap_err(),
                "query_plan_write_unbound_target"
            );
            assert_eq!(stocks().await, before);
            // A handle ends at a reduce: the tag read again after it is
            // read afresh, on the item matched afresh, as `$t2 == "blue"`
            // (TypeDB answers the same with `$t` bound again there): Pen.
            let afresh = plan(&[
                item.and(is(&t, "red")).step().count(),
                item.and(is(&t, "blue")).step(),
            ]);
            assert_eq!(count(afresh, read).await, 1);
            // An optional field is the caller's `try`: a sort key keeps
            // Coke, absent, first; a count counts the tags present; a
            // comparison over it TypeDB refuses (REP44).
            let maybe = item.optional_field(attr("tag"));
            let by_tag = select(vec![
                Column::Model(item.clone()),
                Column::Value(maybe.clone()),
            ])
            .sort(vec![(maybe.clone(), OrderDirection::Ascending)]);
            let rows = r.run(by_tag, read).await.unwrap()["rows"].clone();
            let tags: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[1].clone())
                .collect();
            assert_eq!(json!(tags), json!([null, "blue", "red", "red"]));
            let counted = item
                .step()
                .reduce(vec![], vec![(Reducer::Count, Some(maybe.clone()))]);
            assert_eq!(r.run(counted, read).await.unwrap()["rows"], json!([["3"]]));
            let compared = item.and(is(&maybe, "red")).step().count();
            assert_eq!(
                r.run(compared, read).await.unwrap_err(),
                "provider_operation_failed"
            );
        },
    )
    .await;
}

/// The shop's purchase: Coke costs 19 and has 30 in stock; Alice has 10.
const PURCHASE_YAML: &str = "format: typebridge.schema/v2
attributes:
  name: {value: string}
  price: {value: integer}
  stock: {value: integer}
  code: {value: string}
  balance: {value: integer}
entities:
  item: {owns: {name: {key: true}, price: {}, stock: {}}}
  account: {owns: {code: {key: true}, balance: {}}}
relations:
  order: {relates: {buyer: {}, bought: {}}}
plays:
  item: {order: [bought]}
  account: {order: [buyer]}
";
const PURCHASE_DEFINE: &str = "define attribute name, value string; attribute price, value integer;
attribute stock, value integer; attribute code, value string; attribute balance, value integer;
entity item, owns name @key, owns price, owns stock, plays order:bought;
entity account, owns code @key, owns balance, plays order:buyer;
relation order, relates buyer, relates bought;";
const PURCHASE_RESET: &str =
    "match { $x isa item; } or { $x isa account; } or { $x isa order; }; delete $x;";
const PURCHASE_SEED: &str = r#"insert $coke isa item, has name "Coke", has price 19, has stock 30;
$alice isa account, has code "alice", has balance 10;"#;

/// A condition gates only the writes after the step that first mentions
/// it. Alice (10) buys a Coke (19) written take, charge, record: the take
/// runs on Coke's row, then the match of a buyer who can pay finds no row,
/// so the stock stays taken (29), the balance stays 10 and no order is
/// written; `match` Coke, `update` its stock, `match` Alice with balance
/// >= price, `update`, `insert` does the same by hand. Written with the
/// buyer first, the first match has no row and nothing is written.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_purchase_that_charges_after_taking_the_stock_keeps_the_stock_taken() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator,
        query_plan::ArithOp,
        query_steps::{Value, insert, plan},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route_in(
        (PURCHASE_YAML, PURCHASE_DEFINE),
        (PURCHASE_RESET, PURCHASE_SEED),
        async |r| {
            let get = |ty_name, key, value| {
                Thing::get(
                    ty(ty_name),
                    attr(key),
                    Value::literal(super::text(value).unwrap()),
                )
            };
            let field = |owner, name| OwnsFactId::new(ty(owner), attr(name)).unwrap();
            let minus = |a: Value, b: Value| Value::arith(ArithOp::Sub, a, b);
            let coke = get("item", "name", "Coke");
            let alice = get("account", "code", "alice");
            let buyer = alice.and(
                alice
                    .field(attr("balance"))
                    .compare(ValueComparator::GreaterOrEqual, &coke.field(attr("price"))),
            );
            let take = coke.set(vec![(
                field("item", "stock"),
                minus(
                    coke.field(attr("stock")),
                    Value::literal(CanonicalValue::Long(1)),
                ),
            )]);
            let charge = buyer.set(vec![(
                field("account", "balance"),
                minus(buyer.field(attr("balance")), coke.field(attr("price"))),
            )]);
            let order = TypeId::new(TypeKind::Relation, "order").unwrap();
            let role = |name| RoleId::new("order", name).unwrap();
            let record = insert(
                order,
                vec![],
                vec![
                    (role("buyer"), buyer.clone()),
                    (role("bought"), coke.clone()),
                ],
            )
            .0;
            let state = async || {
                (
                    super::row_count(
                        r.db,
                        r#"match $c isa item, has name "Coke", has stock $s; select $s;"#,
                    )
                    .await,
                    super::row_count(r.db, r#"match $c isa item, has stock 29; select $c;"#).await,
                    super::row_count(r.db, r#"match $a isa account, has balance 10; select $a;"#)
                        .await,
                    super::row_count(r.db, "match $o isa order; select $o;").await,
                )
            };
            let write = TransactionKind::Write;
            let taken_first = plan(&[take.clone(), charge.clone(), record.clone()]).count();
            let typeql = r.typeql(&taken_first);
            let updated = typeql.find("update").unwrap();
            assert!(
                typeql[updated..].contains(">= $item_price"),
                "the buyer's check is matched after the take: {typeql}"
            );
            assert_eq!(r.run(taken_first, write).await.unwrap()["value"], 0);
            // Coke has one stock value, 29; Alice keeps 10; no order.
            assert_eq!(state().await, (1, 1, 1, 0));
            r.db.execute_raw(PURCHASE_RESET, TxType::Write)
                .await
                .unwrap();
            r.db.execute_raw(PURCHASE_SEED, TxType::Write)
                .await
                .unwrap();
            let buyer_first = plan(&[buyer.step(), take, charge, record]).count();
            assert_eq!(r.run(buyer_first, write).await.unwrap()["value"], 0);
            // Coke keeps 30.
            assert_eq!(state().await, (1, 0, 1, 0));
        },
    )
    .await;
}

/// Each account's smallest order total, kept as its `smallest-total`. Per
/// account with an order the smallest is Danial's 30, Jack's 12, and none
/// for Mina, whose order has no total: a `min` output may be absent.
/// Written as it is, the plan is refused, as TypeDB refuses `update
/// $account has smallest-total == $m;` (`REP252`). Each
/// write below stores what the raw TypeQL beside it stores, run on the same
/// seed on the same server.
///
/// - optional, the update runs only where the output is set: Danial and
///   Jack are written, three rows (`update if { isset $m; } then { .. };`);
/// - through `required()` Mina's row is dropped: the same two, two rows
///   (`match let $r = $m; update ...;`);
/// - a select of the account and its required smallest total answers
///   Danial's row first and counts 2, as `match let $r = $m;` before the
///   window and the count does;
/// - an optional insert of a new order per account, with the account as
///   buyer and the smallest as its total, gives Danial an order of 30,
///   Jack one of 12 and Mina one without a total.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn an_absent_output_is_written_only_where_it_is_set() {
    use type_bridge_contract::{
        query_plan::Reducer,
        query_steps::{Value, insert, optional, plan},
        schema::OwnsFactId,
    };
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let account = Thing::exact(ty("account"));
            let order_type = TypeId::new(TypeKind::Relation, "order").unwrap();
            let buyer = RoleId::new("order", "buyer").unwrap();
            let order = Thing::exact(order_type.clone());
            let order = order.and(order.links(buyer.clone(), &account));
            let per_account = order.step().reduce(
                vec![Value::thing(&account)],
                vec![(Reducer::Min, Some(order.field(attr("total"))))],
            );
            let smallest = per_account.outputs()[0].clone();
            let kept = OwnsFactId::new(ty("account"), attr("smallest-total")).unwrap();
            let keep = |value: &Value| per_account.set(&account, vec![(kept.clone(), value.clone())]);
            let (write, read) = (TransactionKind::Write, TransactionKind::Read);
            let reduce = "match $a isa account; $o isa order, links (buyer: $a); \
                          try { $o has total $t; }; reduce $m = min($t) groupby $a;";
            let reset = async || {
                r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
                r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
            };
            // Each account's code and kept total.
            let stored = async || {
                let mut kept = Vec::new();
                for (code, total) in [("danial", 30), ("jack", 12)] {
                    let query = format!(
                        r#"match $a isa account, has code "{code}", has smallest-total {total}; select $a;"#
                    );
                    kept.push(super::row_count(r.db, &query).await);
                }
                kept.push(super::row_count(r.db, "match $a isa account, has smallest-total $s; select $a;").await);
                kept
            };
            // The raw statement's stored state, from the seed.
            let raw = async |query: String| {
                reset().await;
                r.db.execute_raw(&query, TxType::Write).await.unwrap();
                let state = stored().await;
                reset().await;
                state
            };

            assert_eq!(
                r.run(keep(&smallest), write).await.unwrap_err(),
                "query_plan_write_optional_operand"
            );

            let guarded = optional(&keep(&smallest));
            let isset = format!("{reduce} update if {{ isset $m; }} then {{ $a has smallest-total == $m; }};");
            let expected = raw(isset).await;
            assert_eq!(expected, [1, 1, 2]);
            assert_eq!(r.run(guarded.count(), write).await.unwrap()["value"], 3);
            assert_eq!(stored().await, expected);

            reset().await;
            let expected =
                raw(format!("{reduce} match let $r = $m; update $a has smallest-total == $r;")).await;
            assert_eq!(r.run(keep(&smallest.required()).count(), write).await.unwrap()["value"], 2);
            assert_eq!(stored().await, expected);

            reset().await;
            let rows = plan(&[
                per_account.clone(),
                select(vec![Column::Model(account.clone()), Column::Value(smallest.required())]),
            ]);
            let raw_rows = format!("{reduce} match let $r = $m; select $a, $r;");
            assert_eq!(super::row_count(r.db, &raw_rows).await, 2);
            assert_eq!(r.run(rows.count(), read).await.unwrap()["value"], 2);
            let first = r.run(rows.first(), read).await.unwrap();
            let first = first["rows"].as_array().unwrap();
            // One of the two rows, which TypeDB picks: an account and its
            // own total.
            assert_eq!(first.len(), 1, "{first:?}");
            let account_of = first[0][0].as_array().unwrap();
            assert!(
                [("danial", "30"), ("jack", "12")]
                    .iter()
                    .any(|(code, total)| account_of.contains(&json!(code)) && first[0][1] == json!(total)),
                "{first:?}"
            );

            let (reorder, _) = insert(
                order_type.clone(),
                vec![(OwnsFactId::new(order_type, attr("total")).unwrap(), smallest.clone())],
                vec![(buyer, account.clone())],
            );
            let reordered = optional(&plan(&[per_account.clone(), reorder]));
            assert_eq!(r.run(reordered.count(), write).await.unwrap()["value"], 3);
            let orders = |code: &str, total: &str| {
                format!(r#"match $a isa account, has code "{code}"; $o isa order, links (buyer: $a){total}; select $o;"#)
            };
            assert_eq!(super::row_count(r.db, "match $o isa order; select $o;").await, 7);
            assert_eq!(super::row_count(r.db, &orders("danial", ", has total 30")).await, 2);
            assert_eq!(super::row_count(r.db, &orders("jack", ", has total 12")).await, 2);
            assert_eq!(super::row_count(r.db, &orders("mina", "")).await, 2);
            assert_eq!(
                super::row_count(r.db, r#"match $a isa account, has code "mina"; $o isa order, links (buyer: $a), has total $t; select $o;"#).await,
                0
            );
        },
    )
    .await;
}

/// Every account closes its orders. Each account is a row with its order
/// in a `try`: Alice has none, Danial one, Jack two and Mina one, five rows.
/// A plain delete of the order is refused, as TypeDB refuses `delete $o;`
/// of an optional `$o` (`REP252`). Under `optional(..)`
/// the delete runs only in the rows where the order is present, as the
/// raw `delete if { isset $o; } then { $o; };` does on 3.16. The four orders
/// are gone, the four accounts stay, and both count five rows.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn every_account_closes_its_orders_as_an_optional_delete_does() {
    use type_bridge_contract::query_steps::optional;
    use type_bridge_orm::session::backend::QueryResult;
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let account = Thing::exact(ty("account"));
            let order = Thing::exact(TypeId::new(TypeKind::Relation, "order").unwrap());
            let order = order.and(order.links(RoleId::new("order", "buyer").unwrap(), &account));
            let closing = select(vec![
                Column::Model(account.clone()),
                Column::Optional(order.clone()),
            ]);
            let close = closing.delete(&order);
            let rows = "match $a isa account; try { $o isa order, links (buyer: $a); };";
            let reset = async || {
                r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
                r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
            };
            let stored = async || {
                (
                    super::row_count(r.db, "match $o isa order; select $o;").await,
                    super::row_count(r.db, "match $a isa account; select $a;").await,
                )
            };

            let refused =
                r.db.execute_raw(&format!("{rows} delete $o;"), TxType::Write)
                    .await
                    .unwrap_err()
                    .to_string();
            assert!(refused.contains("REP252"), "{refused}");
            assert_eq!(
                r.run(close.count(), TransactionKind::Write)
                    .await
                    .unwrap_err(),
                "query_plan_write_unbound_target"
            );
            assert_eq!(stored().await, (4, 4));

            let QueryResult::Rows(raw) =
                r.db.execute_raw(
                    &format!("{rows} delete if {{ isset $o; }} then {{ $o; }}; reduce $n = count;"),
                    TxType::Write,
                )
                .await
                .unwrap()
            else {
                panic!("a count")
            };
            assert_eq!(raw[0]["n"]["value"], 5);
            assert_eq!(stored().await, (0, 4));
            reset().await;

            let closed = optional(&close);
            let typeql = r.typeql(&closed.count());
            assert!(
                typeql.contains(
                    "select $account, $order; delete if { isset $order; } then { $order; };"
                ),
                "{typeql}"
            );
            // Its rows would answer each deleted order's snapshot, fetched
            // before the delete; an order that may be absent has none.
            assert_eq!(
                r.run(closed.clone(), TransactionKind::Write)
                    .await
                    .unwrap_err(),
                "query_plan_fetch_untyped_thing"
            );
            assert_eq!(stored().await, (4, 4));
            let library = r.run(closed.count(), TransactionKind::Write).await.unwrap();
            assert_eq!(library["value"], 5);
            assert_eq!(stored().await, (0, 4));
        },
    )
    .await;
}

/// A gift line with no player, alone and once per account: TypeDB runs
/// `insert $l isa line;` and `match $a isa account; insert $l isa line;`,
/// answers one row and four, and stores no line, dropping each at commit
/// as a relation left without players. The library's insert answers and
/// stores the same on both routes. Fails if the library refuses the insert
/// or stores a line TypeDB does not.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_gift_line_with_no_player_is_inserted_and_dropped_as_typedb_does() {
    use type_bridge_contract::query_steps::{insert, plan};
    use type_bridge_orm::session::backend::QueryResult;
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let lines = async || super::row_count(r.db, "match $l isa line; select $l;").await;
            let (gift, _) = insert(
                TypeId::new(TypeKind::Relation, "line").unwrap(),
                vec![],
                vec![],
            );
            let per_account = plan(&[Thing::exact(ty("account")).step(), gift.clone()]);
            for (raw, step, rows) in [
                ("insert $l isa line;", gift, 1),
                ("match $a isa account; insert $l isa line;", per_account, 4),
            ] {
                let QueryResult::Rows(answer) =
                    r.db.execute_raw(&format!("{raw} reduce $n = count;"), TxType::Write)
                        .await
                        .unwrap()
                else {
                    panic!("a count")
                };
                assert_eq!(answer[0]["n"]["value"], rows, "{raw}");
                assert_eq!(lines().await, 4, "{raw}");
                let library = r.run(step.count(), TransactionKind::Write).await.unwrap();
                assert_eq!(library["value"], rows, "{raw}");
                assert_eq!(lines().await, 4, "{raw}");
            }
        },
    )
    .await;
}

/// Every account settles its orders. Each account is a row with its order
/// in a `try`: Alice has none, Danial one, Jack two and Mina one, five
/// rows. Writing the order (its total set to 0, its buyer taken off it, a
/// Pen line added to it) is refused plainly, as TypeDB refuses each raw
/// statement of an optional `$o` (`REP252`). Under
/// `optional(..)` each runs only in the rows where the order is present,
/// as the raw write block does, and both count five rows: the four orders
/// have a total of 0; taken off, the orders are left with no player and
/// are gone; each order has a Pen line, eight lines then link an order,
/// and Alice's row adds a line with only the Pen. A line whose only player
/// is the order is inserted in all five rows too: Alice's is left with no
/// player, and TypeDB drops it at commit, so eight lines are stored, each
/// linking an order. The orders kept with their totals are the same five rows: the total is read
/// in the order's `try`. Zeroing only an order under 20, adding one to each
/// total and deleting only an order under 20 would read the order again
/// after its `try`, and are refused either way; with the filter in the
/// optional column, or the total as a value column, each runs on 3.16 as
/// the raw TypeQL does.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn every_account_settles_its_orders_as_an_optional_write_does() {
    use type_bridge_contract::{
        migration_assertion::ValueComparator,
        query_plan::ArithOp,
        query_steps::{Value, insert, optional, plan},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    use type_bridge_orm::session::backend::QueryResult;
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let relation = |name: &str| TypeId::new(TypeKind::Relation, name).unwrap();
            let account = Thing::exact(ty("account"));
            let order = Thing::exact(relation("order"));
            let order = order.and(order.links(RoleId::new("order", "buyer").unwrap(), &account));
            let pen = Thing::get(
                ty("item"),
                attr("name"),
                Value::literal(super::text("Pen").unwrap()),
            );
            let orders = select(vec![
                Column::Model(account.clone()),
                Column::Optional(order.clone()),
            ]);
            let zero = OwnsFactId::new(relation("order"), attr("total")).unwrap();
            let (line, _) = insert(
                relation("line"),
                vec![],
                vec![
                    (RoleId::new("line", "order").unwrap(), order.clone()),
                    (RoleId::new("line", "product").unwrap(), pen),
                ],
            );
            let (order_line, _) = insert(
                relation("line"),
                vec![],
                vec![(RoleId::new("line", "order").unwrap(), order.clone())],
            );
            let rows = "match $a isa account; try { $o isa order, links (buyer: $a); };";
            // Each write: the step, the raw plain statement, the raw write
            // block, and what is stored after it.
            let writes = [
                (
                    orders.set(
                        &order,
                        vec![(zero.clone(), Value::literal(CanonicalValue::Long(0)))],
                    ),
                    "update $o has total 0;",
                    "update if { isset $o; } then { $o has total 0; };",
                    (4, 4, 4, 4),
                ),
                (
                    orders.link(
                        &order,
                        RoleId::new("order", "buyer").unwrap(),
                        &account,
                        true,
                    ),
                    "delete links (buyer: $a) of $o;",
                    "delete if { isset $o; } then { links (buyer: $a) of $o; };",
                    (0, 0, 4, 0),
                ),
                (
                    plan(&[orders.clone(), line]),
                    "select $a, $o; match $pen isa item, has name \"Pen\"; \
                     insert $l isa line, links (order: $o, product: $pen);",
                    "select $a, $o; match $pen isa item, has name \"Pen\"; \
                     insert $l isa line, links (product: $pen); \
                     if { isset $o; } then { $l links (order: $o); };",
                    (4, 0, 9, 8),
                ),
                (
                    plan(&[orders.clone(), order_line]),
                    "select $a, $o; insert $l isa line, links (order: $o);",
                    "select $a, $o; insert $l isa line; \
                     if { isset $o; } then { $l links (order: $o); };",
                    (4, 0, 8, 8),
                ),
            ];
            let reset = async || {
                r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
                r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
            };
            // Orders, totals of 0, lines and the lines that link an order.
            let stored = async || {
                (
                    super::row_count(r.db, "match $o isa order; select $o;").await,
                    super::row_count(r.db, "match $o isa order, has total 0; select $o;").await,
                    super::row_count(r.db, "match $l isa line; select $l;").await,
                    super::row_count(r.db, "match $l isa line, links (order: $o); select $l;")
                        .await,
                )
            };
            let seeded = (4, 0, 4, 4);
            // Each account with its order and the order's total, kept
            // `distinct`: the total is read in the order's `try`, so Alice,
            // without an order, and Mina, whose order has no total, are rows,
            // as in the raw TypeQL.
            let total = order.field(attr("total"));
            let totals = select(vec![
                Column::Model(account.clone()),
                Column::Optional(order.clone()),
                Column::Value(total.clone()),
            ]);
            {
                let raw = "match $a isa account; try { $o isa order, links (buyer: $a); \
                           try { $o has total $t; }; }; select $a, $o, $t; distinct;";
                assert_eq!(super::row_count(r.db, raw).await, 5);
                let answer = r
                    .run(totals.distinct(), TransactionKind::Read)
                    .await
                    .unwrap();
                let mut rows: Vec<(String, Option<String>)> = answer["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| {
                        let code = row[0][3].as_str().unwrap().to_owned();
                        (code, row[2].as_str().map(str::to_owned))
                    })
                    .collect();
                rows.sort();
                let row =
                    |code: &str, total: Option<&str>| (code.to_owned(), total.map(str::to_owned));
                assert_eq!(
                    rows,
                    [
                        row("alice", None),
                        row("danial", Some("30")),
                        row("jack", Some("12")),
                        row("jack", Some("40")),
                        row("mina", None),
                    ]
                );
            }
            for (step, plain, block, written) in writes {
                let refused =
                    r.db.execute_raw(&format!("{rows} {plain}"), TxType::Write)
                        .await
                        .unwrap_err()
                        .to_string();
                assert!(refused.contains("REP252"), "{refused}");
                assert_eq!(
                    r.run(step.count(), TransactionKind::Write)
                        .await
                        .unwrap_err(),
                    "query_plan_write_unbound_target"
                );
                assert_eq!(stored().await, seeded);

                let QueryResult::Rows(raw) =
                    r.db.execute_raw(&format!("{rows} {block} reduce $n = count;"), TxType::Write)
                        .await
                        .unwrap()
                else {
                    panic!("a count")
                };
                assert_eq!(raw[0]["n"]["value"], 5, "{block}");
                assert_eq!(stored().await, written, "{block}");
                reset().await;

                let library = r
                    .run(optional(&step).count(), TransactionKind::Write)
                    .await
                    .unwrap();
                assert_eq!(library["value"], 5, "{block}");
                assert_eq!(stored().await, written, "{block}");
                reset().await;
            }

            // Zeroing only an order under 20, adding one to each total, and
            // deleting only an order under 20 read the order again after its
            // `try`: each is refused, plainly and under `optional(..)`, and
            // nothing is written.
            let long = |n| Value::literal(CanonicalValue::Long(n));
            let low = order.and(total.compare(ValueComparator::Less, &long(20)));
            let more = Value::arith(ArithOp::Add, total.clone(), long(1));
            for write in [
                orders.set(&low, vec![(zero.clone(), long(0))]),
                orders.set(&order, vec![(zero.clone(), more.clone())]),
                orders.delete(&low),
            ] {
                for write in [write.clone(), optional(&write)] {
                    assert_eq!(
                        r.run(write.count(), TransactionKind::Write)
                            .await
                            .unwrap_err(),
                        "query_plan_write_unbound_target"
                    );
                }
            }
            assert_eq!(stored().await, seeded);
            // The spellings TypeDB runs on 3.16: the filter in the optional
            // column, the total as a value column. Each stores what the raw
            // TypeQL stores and counts what TypeDB counts: four rows with the
            // filter (Jack's order of 12 in his row), three with the total,
            // since the later `let` drops the rows without one (Alice's,
            // Mina's).
            let low_rows = select(vec![
                Column::Model(account.clone()),
                Column::Optional(low.clone()),
            ]);
            let low_try = "match $a isa account; try { $o isa order, links (buyer: $a); \
                           $o has total $t; $t < 20; }; select $a, $o;";
            let total_try = "match $a isa account; try { $o isa order, links (buyer: $a); \
                             try { $o has total $t; }; }; select $a, $o, $t;";
            let totals_stored = async || {
                let QueryResult::Rows(rows) =
                    r.db.execute_raw("match $o isa order, has total $t; select $t;", TxType::Read)
                        .await
                        .unwrap()
                else {
                    panic!("rows")
                };
                let mut totals: Vec<i64> = rows
                    .iter()
                    .map(|row| row["t"]["value"].as_i64().unwrap())
                    .collect();
                totals.sort_unstable();
                totals
            };
            let spellings = [
                (
                    optional(&low_rows.set(&low, vec![(zero.clone(), long(0))])),
                    format!("{low_try} update if {{ isset $o; }} then {{ $o has total 0; }};"),
                    4,
                    vec![0, 30, 40],
                ),
                (
                    optional(&low_rows.delete(&low)),
                    format!("{low_try} delete if {{ isset $o; }} then {{ $o; }};"),
                    4,
                    vec![30, 40],
                ),
                (
                    optional(&totals.set(&order, vec![(zero.clone(), more.clone())])),
                    format!(
                        "{total_try} match let $v = $t + 1; \
                         update if {{ isset $o; }} then {{ $o has total == $v; }};"
                    ),
                    3,
                    vec![13, 31, 41],
                ),
            ];
            for (step, raw, count, written) in spellings {
                let QueryResult::Rows(rows) =
                    r.db.execute_raw(&format!("{raw} reduce $n = count;"), TxType::Write)
                        .await
                        .unwrap()
                else {
                    panic!("a count")
                };
                assert_eq!(rows[0]["n"]["value"], count, "{raw}");
                assert_eq!(totals_stored().await, written, "{raw}");
                reset().await;
                let library = r.run(step.count(), TransactionKind::Write).await.unwrap();
                assert_eq!(library["value"], count, "{raw}");
                assert_eq!(totals_stored().await, written, "{raw}");
                reset().await;
            }
        },
    )
    .await;
}

/// A grouped count counts the rows that reach it. Per account, its order
/// lines joined with their items' tags are Jack's Pen (red, blue), Mug
/// (red) and Pen again: five rows; Danial's Coke has no tag and no row.
/// Kept as account and line, they are still five rows; with `distinct`
/// after that `select` the count is Jack's three lines. Each equals the
/// rows of the same raw TypeQL.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_grouped_count_counts_the_joined_rows_and_each_line_after_distinct() {
    use type_bridge_contract::{query_plan::Reducer, query_steps::plan};
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let account = Thing::exact(ty("account"));
            let order = Thing::exact(TypeId::new(TypeKind::Relation, "order").unwrap());
            let order = order.and(order.links(RoleId::new("order", "buyer").unwrap(), &account));
            let item = Thing::exact(ty("item"));
            let line = Thing::exact(TypeId::new(TypeKind::Relation, "line").unwrap());
            let line = line
                .and(line.links(RoleId::new("line", "order").unwrap(), &order))
                .and(line.links(RoleId::new("line", "product").unwrap(), &item));
            let tagged = select(vec![
                Column::Model(account.clone()),
                Column::Model(line.clone()),
                Column::Value(item.field(attr("tag"))),
            ]);
            let lines = select(vec![Column::Model(account.clone()), Column::Model(line)]);
            let per_account = |rows: Step| {
                plan(&[tagged.clone(), rows]).reduce(
                    vec![account.field(attr("code"))],
                    vec![(Reducer::Count, None)],
                )
            };
            let read = TransactionKind::Read;
            let raw = r#"match $a isa account, has code "jack"; $o isa order, links (buyer: $a);
$l isa line, links (order: $o, product: $i); $i has tag $t; select $a, $l, $t; select $a, $l;"#;
            assert_eq!(super::row_count(r.db, raw).await, 5);
            assert_eq!(super::row_count(r.db, &format!("{raw} distinct;")).await, 3);
            assert_eq!(
                r.run(per_account(lines.clone()), read).await.unwrap()["rows"],
                json!([["jack", "5"]])
            );
            assert_eq!(
                r.run(per_account(lines.distinct()), read).await.unwrap()["rows"],
                json!([["jack", "3"]])
            );
        },
    )
    .await;
}

/// A step `set` writes a key as it writes any field, as TypeDB does
/// (`match $p isa person, has code "A"; update $p has code "A2";`): A
/// becomes A2. Set to C, which the employee C holds, B's key would be
/// shared, and TypeDB refuses the write at commit (`CNT9`).
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_step_set_writes_a_key_and_typedb_refuses_a_shared_one() {
    use type_bridge_contract::{query_steps::Value, schema::OwnsFactId};
    each_route(async |r| {
        let key = |text: &str| Value::literal(super::text(text).unwrap());
        let code = OwnsFactId::new(ty("person"), attr("code")).unwrap();
        let person = |text: &str| Thing::get(ty("person"), attr("code"), key(text));
        let renamed = person("A").set(vec![(code.clone(), key("A2"))]).count();
        assert_eq!(
            r.run(renamed, TransactionKind::Write).await.unwrap()["value"],
            1
        );
        for (text, stored) in [("A", 0), ("A2", 1)] {
            let query = format!(r#"match $p isa person, has code "{text}"; select $p;"#);
            assert_eq!(super::row_count(r.db, &query).await, stored, "{text}");
        }
        r.assert_duplicate_key(person("B").set(vec![(code, key("C"))]))
            .await;
    })
    .await;
}

/// The shop opens accounts for Ella (smallest total 5), Gus (8), then
/// Finn, who has no smallest total yet. `insert_many(..).count()` counts
/// the three accounts it writes, as TypeDB counts each statement's rows
/// (`given ...; insert ...; reduce $n = count;`): Ella and Gus share one
/// statement, Finn's row, without a smallest total, is a statement of its
/// own, and their counts, 2 and 1, add up to 3. The raw statements over
/// the same rows count the same and store the same accounts. With no rows
/// the count is 0 and `exists` false, and nothing is sent.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_counted_insert_many_counts_the_rows_typedb_writes() {
    use type_bridge_contract::{
        query_steps::{Row, Value, insert_many},
        schema::OwnsFactId,
    };
    use type_bridge_orm::session::backend::QueryResult;
    use type_bridge_orm::{GivenRowsSpec, GivenValue};
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let account = ty("account");
            let owns = |name| OwnsFactId::new(account.clone(), attr(name)).unwrap();
            let row = |code: &str, smallest: Option<i64>| {
                let mut row = vec![(owns("code"), Value::literal(super::text(code).unwrap()))];
                row.extend(smallest.map(|total| {
                    (
                        owns("smallest-total"),
                        Value::literal(type_bridge_contract::value::CanonicalValue::Long(total)),
                    )
                }));
                Row::from(row)
            };
            let opened = insert_many(
                account.clone(),
                vec![row("ella", Some(5)), row("gus", Some(8)), row("finn", None)],
            );
            let newcomers = r#"match $a isa account, has code $c;
                { $c == "ella"; } or { $c == "finn"; } or { $c == "gus"; };
                try { $a has smallest-total $t; }; select $c, $t;"#;
            let stored = async || {
                let QueryResult::Rows(rows) =
                    r.db.execute_raw(newcomers, TxType::Read).await.unwrap()
                else {
                    panic!("rows")
                };
                let mut rows = rows
                    .iter()
                    .map(|row| format!("{} {}", row["c"]["value"], row["t"]["value"]))
                    .collect::<Vec<_>>();
                rows.sort();
                rows
            };
            let typeql = r.typeql(&opened.count());
            assert_eq!(
                typeql.matches("reduce $PlanCount = count;").count(),
                2,
                "{typeql}"
            );
            let counted = r.run(opened.count(), TransactionKind::Write).await.unwrap();
            assert_eq!(counted["value"], 3);
            let library = stored().await;
            assert_eq!(library, [r#""ella" 5"#, r#""finn" null"#, r#""gus" 8"#]);

            // The same rows as raw TypeQL, after the library's accounts are gone.
            r.db.execute_raw(
                &newcomers.replace("select $c, $t;", "delete $a;"),
                TxType::Write,
            )
            .await
            .unwrap();
            let raw = async |query: &str, variables: &[&str], rows| {
                let spec = GivenRowsSpec {
                    variables: variables.iter().map(|v| (*v).to_owned()).collect(),
                    rows,
                };
                let QueryResult::Rows(rows) =
                    r.db.execute_with_rows(query, TxType::Write, spec)
                        .await
                        .unwrap()
                else {
                    panic!("a count")
                };
                rows[0]["n"]["value"].as_u64().unwrap()
            };
            let code = |s: &str| GivenValue::String(s.to_owned());
            let with_total = raw(
                "given $code: string, $total: integer;
                 insert $account isa account, has code == $code,
                 has smallest-total == $total; reduce $n = count;",
                &["code", "total"],
                vec![
                    vec![code("ella"), GivenValue::Integer(5)],
                    vec![code("gus"), GivenValue::Integer(8)],
                ],
            )
            .await;
            let without = raw(
                "given $code: string; insert $account isa account, has code == $code;
                 reduce $n = count;",
                &["code"],
                vec![vec![code("finn")]],
            )
            .await;
            assert_eq!((with_total, without), (2, 1));
            assert_eq!(stored().await, library);

            let nothing = insert_many(account.clone(), vec![]);
            assert_eq!(r.typeql(&nothing.count()), "");
            for (step, answer) in [
                (nothing.count(), json!(0)),
                (nothing.exists(), json!(false)),
            ] {
                let outcome = r.run(step, TransactionKind::Write).await.unwrap();
                assert_eq!(outcome["value"], answer);
            }
        },
    )
    .await;
}

/// Danial orders for 15, nobody for 3 and Jack for 7, as rows of orders
/// that name their buyer by code. TypeDB writes an order for each buyer
/// its match finds: two, in one statement, as raw `given $code, $total;
/// match $account isa account, has code == $code; insert $order isa
/// order, links (buyer: $account), has total == $total;` writes them, on
/// 3.16. The rows answer the two orders. Danial twice is one
/// order, raw and library: TypeDB writes equal given rows behind a match
/// once per 64-row batch it reads.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn orders_by_buyer_code_write_what_the_raw_rows_write() {
    use type_bridge_contract::{
        query_steps::{Row, Value, insert_many},
        schema::OwnsFactId,
    };
    use type_bridge_orm::session::backend::QueryResult;
    use type_bridge_orm::{GivenRowsSpec, GivenValue};
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let order = TypeId::new(TypeKind::Relation, "order").unwrap();
            let total = OwnsFactId::new(order.clone(), attr("total")).unwrap();
            let buyer = RoleId::new("order", "buyer").unwrap();
            let row = |code: &str, amount: i64| Row {
                fields: vec![(
                    total.clone(),
                    Value::literal(type_bridge_contract::value::CanonicalValue::Long(amount)),
                )],
                players: vec![(
                    buyer.clone(),
                    Thing::get(
                        ty("account"),
                        attr("code"),
                        Value::literal(super::text(code).unwrap()),
                    ),
                )],
            };
            let orders = |rows: &[(&str, i64)]| {
                insert_many(
                    order.clone(),
                    rows.iter()
                        .map(|(code, amount)| row(code, *amount))
                        .collect(),
                )
            };
            let placed = orders(&[("danial", 15), ("nobody", 3), ("jack", 7)]);
            let new_orders = r#"match $o isa order, links (buyer: $a), has total $t;
                $a has code $c; { $t == 15; } or { $t == 3; } or { $t == 7; }; select $c, $t;"#;
            let stored = async || {
                let QueryResult::Rows(rows) =
                    r.db.execute_raw(new_orders, TxType::Read).await.unwrap()
                else {
                    panic!("rows")
                };
                let mut rows = rows
                    .iter()
                    .map(|row| format!("{} {}", row["c"]["value"], row["t"]["value"]))
                    .collect::<Vec<_>>();
                rows.sort();
                rows
            };
            let forget = async || {
                r.db.execute_raw(
                    &new_orders.replace("select $c, $t;", "delete $o;"),
                    TxType::Write,
                )
                .await
                .unwrap();
            };
            // One statement for the three rows, as the raw rows are one.
            let typeql = r.typeql(&placed.count());
            assert_eq!(typeql.matches("given ").count(), 1, "{typeql}");
            let counted = r.run(placed.count(), TransactionKind::Write).await.unwrap();
            assert_eq!(counted["value"], 2);
            let library = stored().await;
            assert_eq!(library, [r#""danial" 15"#, r#""jack" 7"#]);
            forget().await;
            // The rows answer the two orders TypeDB wrote.
            let answered = r.run(placed.clone(), TransactionKind::Write).await.unwrap();
            let mut totals = answered["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[0].to_string())
                .map(|cell| {
                    ["15", "7"]
                        .into_iter()
                        .find(|t| cell.contains(&format!("\"{t}\"")))
                })
                .collect::<Vec<_>>();
            totals.sort_unstable();
            assert_eq!(totals, [Some("15"), Some("7")]);
            assert_eq!(stored().await, library);
            forget().await;

            let raw = async |rows: Vec<Vec<GivenValue>>| {
                let spec = GivenRowsSpec {
                    variables: vec!["code".to_owned(), "total".to_owned()],
                    rows,
                };
                let QueryResult::Rows(rows) =
                    r.db.execute_with_rows(
                        "given $code: string, $total: integer;
                         match $account isa account, has code == $code;
                         insert $order isa order, links (buyer: $account), has total == $total;
                         reduce $n = count;",
                        TxType::Write,
                        spec,
                    )
                    .await
                    .unwrap()
                else {
                    panic!("a count")
                };
                rows[0]["n"]["value"].as_u64().unwrap()
            };
            let given = |code: &str, amount: i64| {
                vec![
                    GivenValue::String(code.to_owned()),
                    GivenValue::Integer(amount),
                ]
            };
            let raw_count = raw(vec![
                given("danial", 15),
                given("nobody", 3),
                given("jack", 7),
            ])
            .await;
            assert_eq!(raw_count, 2);
            assert_eq!(stored().await, library);
            forget().await;

            // Danial twice behind the match: one order, raw and library.
            let twice = orders(&[("danial", 15), ("danial", 15)]);
            let counted = r.run(twice.count(), TransactionKind::Write).await.unwrap();
            assert_eq!(counted["value"], 1);
            let library = stored().await;
            assert_eq!(library, [r#""danial" 15"#]);
            forget().await;
            assert_eq!(raw(vec![given("danial", 15), given("danial", 15)]).await, 1);
            assert_eq!(stored().await, library);
            forget().await;

            // No rows: nothing is sent, the count is 0 and no order answers.
            let none = orders(&[]);
            assert_eq!(r.typeql(&none.count()), "");
            let counted = r.run(none.count(), TransactionKind::Write).await.unwrap();
            assert_eq!(counted["value"], 0);
            let answered = r.run(none, TransactionKind::Write).await.unwrap();
            assert_eq!(answered["rows"], json!([]));
        },
    )
    .await;
}

/// Danial orders for 1, Alice opens an order with no total, then Alice
/// orders for 2, as `put_many` rows. The rows run in that order, each
/// seeing what the rows before it wrote, as raw TypeQL's three puts in that
/// order: Alice's open order has no total of 2, so her last row puts a
/// second order. Accounts Ant with a smallest total of 1, Bee, then Bee
/// with 2 fail as the raw puts in that order fail: the third puts a second
/// Bee (`CNT9`), and nothing is written.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn put_rows_run_in_the_callers_order_as_raw_puts_do() {
    use type_bridge_contract::{
        query_steps::{Row, Value, put_many},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let reset = async || {
                r.db.execute_raw(SHOP_RESET, TxType::Write).await.unwrap();
                r.db.execute_raw(SHOP_SEED, TxType::Write).await.unwrap();
            };
            let order = TypeId::new(TypeKind::Relation, "order").unwrap();
            let buyer = RoleId::new("order", "buyer").unwrap();
            let total = OwnsFactId::new(order.clone(), attr("total")).unwrap();
            let number = |n| Value::literal(CanonicalValue::Long(n));
            let code = |c: &str| Value::literal(super::text(c).unwrap());
            let ordered = |account: &str, amount: Option<i64>| Row {
                fields: amount.map(|n| (total.clone(), number(n))).into_iter().collect(),
                players: vec![(buyer.clone(), Thing::get(ty("account"), attr("code"), code(account)))],
            };
            let alices_orders = async || {
                super::row_count(
                    r.db,
                    r#"match $o isa order, links (buyer: $a); $a has code "alice"; select $o;"#,
                )
                .await
            };
            let rows = put_many(
                order.clone(),
                vec![ordered("danial", Some(1)), ordered("alice", None), ordered("alice", Some(2))],
            );
            r.run(rows, TransactionKind::Write).await.unwrap();
            assert_eq!(alices_orders().await, 2);
            reset().await;
            r.db.execute_raw(
                r#"match $danial isa account, has code "danial";
                put $first isa order, links (buyer: $danial), has total 1;
                match $alice isa account, has code "alice";
                put $open isa order, links (buyer: $alice);
                put $second isa order, links (buyer: $alice), has total 2;"#,
                TxType::Write,
            )
            .await
            .unwrap();
            assert_eq!(alices_orders().await, 2);
            reset().await;

            let account = ty("account");
            let owned = |name| OwnsFactId::new(account.clone(), attr(name)).unwrap();
            let opened = |name: &str, smallest: Option<i64>| -> Row {
                std::iter::once((owned("code"), code(name)))
                    .chain(smallest.map(|n| (owned("smallest-total"), number(n))))
                    .collect::<Vec<_>>()
                    .into()
            };
            r.assert_duplicate_key(put_many(
                account.clone(),
                vec![opened("Ant", Some(1)), opened("Bee", None), opened("Bee", Some(2))],
            ))
            .await;
            let raw = r
                .db
                .execute_raw(
                    r#"put $ant isa account, has code "Ant", has smallest-total 1;
                    put $bee isa account, has code "Bee";
                    put $second isa account, has code "Bee", has smallest-total 2;"#,
                    TxType::Write,
                )
                .await
                .unwrap_err();
            assert!(raw.to_string().contains("CNT9"), "{raw}");
            let new_accounts = r#"match $a isa account, has code $c; { $c == "Ant"; } or { $c == "Bee"; }; select $a;"#;
            assert_eq!(super::row_count(r.db, new_accounts).await, 0);
        },
    )
    .await;
}

/// Jack's wish list holds the IIDs of the Pen and the Coke, the Pen saved
/// twice. TypeDB refuses a variable IID (`$item iid $given` is `TQL0`), so
/// the set is raw `match $item isa item; { $item iid PEN; } or { $item iid
/// COKE; } or { $item iid PEN; };`: two items, the Pen once, on 3.16.
/// An empty list has no TypeQL spelling (there is no empty `or`):
/// it matches nothing, so nothing is sent, the read answers no items and
/// the delete deletes none.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn a_wish_list_of_iids_reads_what_the_raw_or_reads() {
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_steps::{Condition, Value};
    use type_bridge_orm::session::backend::QueryResult;
    each_route_in(
        (SHOP_YAML, SHOP_DEFINE),
        (SHOP_RESET, SHOP_SEED),
        async |r| {
            let item = Thing::exact(ty("item"));
            let by_name = item
                .step()
                .sort(vec![(item.field(attr("name")), OrderDirection::Ascending)]);
            let stock = r.run(by_name, TransactionKind::Read).await.unwrap();
            let iid = |row: usize| stock["rows"][row][0][1].as_str().unwrap().to_owned();
            // Coke, Mug, Pen by name.
            let (coke, pen) = (iid(0), iid(2));
            let wished = |iids: &[&str]| {
                let item = Thing::exact(ty("item"));
                let pins = iids
                    .iter()
                    .map(|iid| {
                        item.iid().compare(
                            ValueComparator::Equal,
                            &Value::literal(super::text(iid).unwrap()),
                        )
                    })
                    .collect();
                item.and(Condition::any(pins))
            };
            let names = |answer: &Json| {
                let mut names = answer["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row[0].to_string())
                    .map(|cell| {
                        ["Coke", "Mug", "Pen"]
                            .into_iter()
                            .find(|name| cell.contains(&format!("\"{name}\"")))
                            .unwrap()
                    })
                    .collect::<Vec<_>>();
                names.sort_unstable();
                names
            };

            let list = wished(&[&pen, &coke, &pen]);
            let read = select(vec![Column::Model(list.clone())]);
            let typeql = r.typeql(&read);
            assert_eq!(typeql.matches("} or {").count(), 2, "{typeql}");
            let answer = r.run(read, TransactionKind::Read).await.unwrap();
            assert_eq!(names(&answer), ["Coke", "Pen"]);
            let counted = r.run(list.step().count(), TransactionKind::Read).await;
            assert_eq!(counted.unwrap()["value"], 2);

            let raw_or = format!(
                "match $item isa item; {{ $item iid {pen}; }} or {{ $item iid {coke}; }} \
                 or {{ $item iid {pen}; }}; $item has name $name;"
            );
            let QueryResult::Rows(rows) =
                r.db.execute_raw(&format!("{raw_or} select $name;"), TxType::Read)
                    .await
                    .unwrap()
            else {
                panic!("rows")
            };
            let mut raw_names = rows
                .iter()
                .map(|row| row["name"]["value"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            raw_names.sort_unstable();
            assert_eq!(raw_names, ["Coke", "Pen"]);

            // An empty list: nothing is sent, as an empty insert_many.
            let none = wished(&[]);
            let read = select(vec![Column::Model(none.clone())]);
            assert_eq!(r.typeql(&read), "");
            let answer = r.run(read, TransactionKind::Read).await.unwrap();
            assert_eq!(answer["rows"], json!([]));
            let counted = r.run(none.step().count(), TransactionKind::Read).await;
            assert_eq!(counted.unwrap()["value"], 0);
            assert_eq!(r.typeql(&none.delete().count()), "");
            let deleted = r.run(none.delete().count(), TransactionKind::Write).await;
            assert_eq!(deleted.unwrap()["value"], 0);
            let left = r.run(item.step().count(), TransactionKind::Read).await;
            assert_eq!(left.unwrap()["value"], 3);
        },
    )
    .await;
}

/// The lint warnings `stage` emits on the `type_bridge.plan` target, by code.
fn lint_warnings<T>(stage: impl FnOnce() -> T) -> (T, Vec<String>) {
    let (codes, subscriber) = lint_codes();
    let result = tracing::subscriber::with_default(subscriber, stage);
    let codes = codes.lock().unwrap().clone();
    (result, codes)
}

/// A subscriber keeping the codes of the lint warnings on the
/// `type_bridge.plan` target.
fn lint_codes() -> (
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    impl tracing::Subscriber + Send + Sync,
) {
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::layer::{Context, SubscriberExt};

    struct Codes(Arc<Mutex<Vec<String>>>);
    struct Code(Option<String>);
    impl tracing::field::Visit for Code {
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            if field.name() == "code" {
                self.0 = Some(value.to_owned());
            }
        }
        fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
    }
    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Codes {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            if event.metadata().target() == "type_bridge.plan"
                && *event.metadata().level() == tracing::Level::WARN
            {
                let mut code = Code(None);
                event.record(&mut code);
                self.0.lock().unwrap().extend(code.0);
            }
        }
    }
    let codes = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(Codes(Arc::clone(&codes)));
    (codes, subscriber)
}

/// A client sends `match $p isa! person, has code $c; delete $p;`
/// answering `$c`, as bytes: TypeDB answers the codes its match read
/// before the delete. Under `deny` the plan is refused before anything is
/// staged; under `warn` it warns once with
/// `lint_deleted_value`, over a proxy too, whose server stages it at
/// `allow`, and answers A's and B's codes.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn codes_of_deleted_people_sent_as_bytes_are_refused_or_warn_once() {
    use type_bridge_contract::query_plan::lint::{LintLevel, LintLevels};
    use type_bridge_contract::query_plan::{PlanBuilder, decode_query_plan};
    use type_bridge_orm::session::staged::{PendingError, PlanAnswer};
    let (_, declared) = projection(YAML);
    each_route(async |r| {
        let route = if r.proxy.is_some() { "proxy" } else { "direct" };
        // The semantics of a statement built under the installed registry.
        let semantics = StepProgram::new(
            r.installed.shared_match_registry().unwrap(),
            Thing::exact(ty("person")).step().count().record().unwrap(),
        )
        .unwrap()
        .plans()[0]
            .managed_semantics()
            .clone();
        let mut builder = PlanBuilder::new();
        let person = builder.exact(ty("person"));
        let code = builder.field(person, attr("code"));
        builder.delete(person).returning(vec![code]);
        let bytes = builder
            .build(&declared, semantics)
            .unwrap()
            .canonical_bytes()
            .unwrap();
        let plan = decode_query_plan(&bytes, &declared).unwrap();
        let people = "match $p isa! person;";
        for level in [LintLevel::Deny, LintLevel::Warn] {
            let options = TransactionOptions::default()
                .with_kind(TransactionKind::Write)
                .with_lints(LintLevels::new(level));
            let mut tx = match r.proxy {
                Some(proxy) => proxy.transaction(options),
                None => r.db.transaction(options),
            };
            // One thread runs the test and the proxy's server: the server's
            // warnings would be kept here too.
            let (codes, subscriber) = lint_codes();
            let guard = tracing::subscriber::set_default(subscriber);
            let staged = tx.stage_plan(&plan);
            if level == LintLevel::Deny {
                drop(guard);
                let Err(PendingError::InvalidPlan(refused)) = staged else {
                    panic!("{route}: deny refuses the plan: {staged:?}");
                };
                assert_eq!(refused.code().as_str(), "lint_deleted_value");
                assert!(format!("{tx:?}").contains("staged_queries: 0"), "{tx:?}");
                drop(tx);
                assert!(codes.lock().unwrap().is_empty());
                continue;
            }
            let pending = staged.unwrap();
            tx.commit().await.unwrap();
            drop(guard);
            assert_eq!(*codes.lock().unwrap(), ["lint_deleted_value"], "{route}");
            let answer = pending.get().unwrap();
            let PlanAnswer::Rows(rows) = answer.as_ref() else {
                panic!("{route}: a delete returning codes answers rows: {answer:?}");
            };
            assert_eq!(rows.len(), 2, "{route}: {rows:?}");
            assert_eq!(super::row_count(r.db, people).await, 0, "{route}");
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn two_people_cut_from_an_unsorted_list_warn_refuse_or_stay_silent() {
    use type_bridge_contract::query_plan::lint::{LintLevel, LintLevels};
    each_route(async |r| {
        let people = Thing::subtypes(ty("person"));
        let program = StepProgram::new(
            r.installed.shared_match_registry().unwrap(),
            people.step().limit(2).record().unwrap(),
        )
        .unwrap();
        // Which two people TypeDB keeps is its own order: a lint, listed by
        // explain whatever the level.
        let explained = program.explain().unwrap();
        assert_eq!(explained.lints.len(), 1);
        assert_eq!(explained.lints[0].code, "lint_window_order");
        for (level, warnings, runs) in [
            (LintLevel::Warn, 1, true),
            (LintLevel::Allow, 0, true),
            (LintLevel::Deny, 0, false),
        ] {
            let options = TransactionOptions::default()
                .with_kind(TransactionKind::Read)
                .with_lints(LintLevels::new(level));
            let mut tx = match r.proxy {
                Some(proxy) => proxy.transaction(options),
                None => r.db.transaction(options),
            };
            let (staged, codes) = lint_warnings(|| program.stage(&mut tx, Default::default()));
            assert_eq!(codes, vec!["lint_window_order".to_owned(); warnings]);
            match staged {
                Ok(pending) => {
                    assert!(runs);
                    tx.commit().await.unwrap();
                    let outcome = pending.outcome().unwrap();
                    assert_eq!(outcome.to_json()["rows"], 2);
                }
                Err(refused) => {
                    assert!(!runs);
                    assert!(refused.to_string().contains("not fixed"), "{refused}");
                    // Refused before anything was queued: nothing reaches the server.
                    assert!(format!("{tx:?}").contains("staged_queries: 0"), "{tx:?}");
                }
            }
        }
        // A database handle's levels reach the transactions it opens.
        if r.proxy.is_none() {
            let denied = r.db.with_lints(LintLevels::new(LintLevel::Deny));
            let mut tx = denied.transaction(TransactionOptions::default());
            assert!(program.stage(&mut tx, Default::default()).is_err());
        }
    })
    .await;
}

/// Ada placed two orders, of 30 and 45; Bo one, of 20. Setting each
/// account's balance from its orders' totals sets Ada's twice, once per
/// row: TypeDB keeps the last row's total, as the same raw TypeQL does,
/// and the statement warns once with `lint_set_values`.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn each_account_s_balance_from_its_orders_keeps_the_last_order_s_total() {
    use type_bridge_contract::schema::OwnsFactId;
    const YAML: &str = "format: typebridge.schema/v2
attributes:
  name: { value: string }
  balance: { value: integer }
  total: { value: integer }
entities:
  account:
    owns: { name: { key: true }, balance: {} }
relations:
  order:
    relates: { buyer: {} }
    owns: { total: {} }
plays:
  account:
    order:
      buyer: {}
";
    const DEFINE: &str = "define attribute name, value string;
attribute balance, value integer; attribute total, value integer;
entity account, owns name @key, owns balance @card(0..1), plays order:buyer;
relation order, relates buyer, owns total @card(0..1);";
    const SEED: &str = r#"insert $ada isa account, has name "Ada"; $bo isa account, has name "Bo";
$o1 isa order, links (buyer: $ada), has total 30;
$o2 isa order, links (buyer: $ada), has total 45;
$o3 isa order, links (buyer: $bo), has total 20;"#;
    const RESET: &str = "match { $x isa order; } or { $x isa account; }; delete $x;";
    const RAW: &str =
        "match $o isa order, links (buyer: $a), has total $t; update $a has balance == $t;";
    async fn balance(db: &Database, name: &str) -> i64 {
        let mut found = Vec::new();
        for total in [20, 30, 45] {
            let query = format!(r#"match $a isa account, has name "{name}", has balance {total};"#);
            if super::row_count(db, &query).await == 1 {
                found.push(total);
            }
        }
        assert_eq!(found.len(), 1, "{name} has one balance: {found:?}");
        found[0]
    }
    each_route_in((YAML, DEFINE), (RESET, SEED), async |r| {
        let account = Thing::exact(ty("account"));
        let order = Thing::exact(TypeId::new(TypeKind::Relation, "order").unwrap());
        let order = order.and(order.links(RoleId::new("order", "buyer").unwrap(), &account));
        let balance_field = OwnsFactId::new(ty("account"), attr("balance")).unwrap();
        let program = StepProgram::new(
            r.installed.shared_match_registry().unwrap(),
            order
                .step()
                .set(&account, vec![(balance_field, order.field(attr("total")))])
                .record()
                .unwrap(),
        )
        .unwrap();
        let explained = program.explain().unwrap();
        let codes: Vec<&str> = explained.lints.iter().map(|l| l.code.as_str()).collect();
        assert_eq!(codes, ["lint_set_values"]);
        let options = TransactionOptions::default().with_kind(TransactionKind::Write);
        let mut tx = match r.proxy {
            Some(proxy) => proxy.transaction(options),
            None => r.db.transaction(options),
        };
        let (staged, warned) = lint_warnings(|| program.stage(&mut tx, Default::default()));
        assert_eq!(warned, ["lint_set_values"]);
        let pending = staged.unwrap();
        tx.commit().await.unwrap();
        pending.outcome().unwrap();
        let stepped = balance(r.db, "Ada").await;
        assert_eq!(balance(r.db, "Bo").await, 20);

        r.db.execute_raw(RESET, TxType::Write).await.unwrap();
        r.db.execute_raw(SEED, TxType::Write).await.unwrap();
        r.db.execute_raw(RAW, TxType::Write).await.unwrap();
        let raw = balance(r.db, "Ada").await;
        eprintln!(
            "route {}: Ada's balance {stepped} by the step, {raw} by raw TypeQL",
            if r.proxy.is_some() { "proxy" } else { "direct" }
        );
        assert_eq!(stepped, raw, "the step keeps the row TypeDB keeps");
        assert_eq!(balance(r.db, "Bo").await, 20);
    })
    .await;
}

/// Every item beside every store: nothing relates the two, so TypeDB
/// answers every pair, as many rows as the raw match of both (five items,
/// two stores). The statement warns once with `lint_disconnected`; written
/// with `cross`, which says the pairs are meant, it answers the same rows
/// and does not warn.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn every_item_beside_every_store_is_every_pair() {
    use super::shop;
    use type_bridge_contract::query_steps::{Column, cross, select};
    let reset = "match { $x isa listing; } or { $x isa item; } or { $x isa store; }; delete $x;";
    each_route_in(
        (shop::SOURCE, shop::SCHEMA_TYPEQL),
        (reset, shop::SEED),
        async |r| {
            let item = Thing::exact(shop::entity("item"));
            let store = Thing::exact(shop::entity("store"));
            let pairs = super::row_count(r.db, "match $i isa item; $s isa store;").await;
            assert_eq!(pairs, 10);
            let apart = select(vec![
                Column::Model(item.clone()),
                Column::Model(store.clone()),
            ]);
            for (step, warned) in [
                (apart, vec!["lint_disconnected".to_owned()]),
                (cross(&item, &store), vec![]),
            ] {
                let program = StepProgram::new(
                    r.installed.shared_match_registry().unwrap(),
                    step.record().unwrap(),
                )
                .unwrap();
                let explained = program.explain().unwrap();
                let listed: Vec<String> = explained.lints.into_iter().map(|l| l.code).collect();
                assert_eq!(listed, warned);
                let options = TransactionOptions::default().with_kind(TransactionKind::Read);
                let mut tx = match r.proxy {
                    Some(proxy) => proxy.transaction(options),
                    None => r.db.transaction(options),
                };
                let (staged, codes) = lint_warnings(|| program.stage(&mut tx, Default::default()));
                assert_eq!(codes, warned);
                let pending = staged.unwrap();
                tx.commit().await.unwrap();
                let answer = pending.outcome().unwrap().to_json();
                assert_eq!(answer["rows"], pairs, "{answer}");
            }
        },
    )
    .await;
}

/// B-bay clears the two cheapest listings of its sold-out shelf. Paperback
/// (12) is the cheapest; Iced tea and Lemonade tie at 15 for the second
/// place, and TypeDB picks one. The delete answers the two it deleted, and
/// lints: the snapshot orders the tie by IID so its capture and its delete
/// agree, but which one the caller meant is not fixed. The same read with
/// the tie-break step answers Paperback and the one of Iced tea and
/// Lemonade whose listing has the lower IID, and does not lint.
#[tokio::test]
#[ignore = "requires a live TypeDB"]
async fn b_bay_clears_its_two_cheapest_sold_out_listings() {
    use super::shop;
    use type_bridge_contract::{
        migration_assertion::ValueComparator::Equal, query_steps::Value, value::CanonicalValue,
    };
    let seed = format!(
        "{}\n$lemon isa item, has name \"Lemonade\", has price 15;\n\
         $l7 isa listing, links (seller: $bay, product: $lemon), has stock 0;",
        shop::SEED
    );
    let reset = "match { $x isa listing; } or { $x isa item; } or { $x isa store; }; delete $x;";
    each_route_in(
        (shop::SOURCE, shop::SCHEMA_TYPEQL),
        (reset, &seed),
        async |r| {
            let bay = Thing::get(
                shop::entity("store"),
                attr("name"),
                Value::literal(super::text("B-bay").unwrap()),
            );
            let item = Thing::exact(shop::entity("item"));
            let listing = Thing::exact(shop::listing_type());
            let sold_out = listing
                .and(listing.links(shop::role("seller"), &bay))
                .and(listing.links(shop::role("product"), &item))
                .and(
                    listing
                        .field(attr("stock"))
                        .compare(Equal, &Value::literal(CanonicalValue::Long(0))),
                );
            let by_price = sold_out
                .step()
                .sort(vec![(item.field(attr("price")), OrderDirection::Ascending)]);
            let lints = |step: &Step| -> Vec<String> {
                StepProgram::new(
                    r.installed.shared_match_registry().unwrap(),
                    step.record().unwrap(),
                )
                .unwrap()
                .explain()
                .unwrap()
                .lints
                .into_iter()
                .map(|lint| lint.code)
                .collect()
            };
            let iids = |answer: &Json| -> Vec<String> {
                answer["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row[0][1].as_str().unwrap().to_owned())
                    .collect()
            };
            let read = TransactionKind::Read;

            let mut listed = Vec::new();
            for name in ["Paperback", "Iced tea", "Lemonade"] {
                let named = sold_out.and(
                    item.field(attr("name"))
                        .compare(Equal, &Value::literal(super::text(name).unwrap())),
                );
                listed.extend(iids(&r.run(named.step(), read).await.unwrap()));
            }
            let [paperback, iced_tea, lemonade] = <[String; 3]>::try_from(listed).unwrap();
            // The tie-break's sort ends with the listing's IID, then the
            // item's; B-bay, found by its key, needs none. TypeDB 3.16
            // answers these ties in the listings' order even without it, so
            // the statement shows what the tie-break adds.
            let cheapest = by_price.tie_break().limit(2);
            assert_eq!(lints(&cheapest), Vec::<String>::new());
            let typeql = r.typeql(&cheapest);
            assert!(
                typeql.contains("sort $item_price asc, $listing_iid asc, $item_iid asc; limit 2;"),
                "{typeql}"
            );
            assert_eq!(
                iids(&r.run(cheapest, read).await.unwrap()),
                [paperback, iced_tea.min(lemonade)]
            );

            let shelf = iids(&r.run(sold_out.step(), read).await.unwrap());
            assert_eq!(shelf.len(), 5, "Coke, Iced tea, Paperback, Gift card, Lemonade");
            let cleared = by_price.limit(2).delete(&listing);
            assert_eq!(lints(&cleared), ["lint_window_order"]);
            let mut deleted = iids(&r.run(cleared, TransactionKind::Write).await.unwrap());
            let left = iids(&r.run(sold_out.step(), read).await.unwrap());
            let mut gone: Vec<String> = shelf.into_iter().filter(|iid| !left.contains(iid)).collect();
            deleted.sort();
            gone.sort();
            assert_eq!(deleted, gone);
            let listed = |item: &str| {
                format!(
                    r#"match $l isa listing, links (seller: $s, product: $i); $s has name "B-bay"; $i has name "{item}"; select $l;"#
                )
            };
            assert_eq!(super::row_count(r.db, &listed("Paperback")).await, 0);
            let tied = super::row_count(r.db, &listed("Iced tea")).await
                + super::row_count(r.db, &listed("Lemonade")).await;
            assert_eq!(tied, 1, "one of the two at 15 is left");
        },
    )
    .await;
}
