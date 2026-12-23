//! Opt-in proof that `query-plan/v3` programs execute staged against TypeDB 3.16.
#![cfg(feature = "typedb")]
#[path = "support/live_database.rs"]
mod live_database;
#[path = "support/plan_race.rs"]
mod race;

use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{RoleId, TypeId, TypeKind};
use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
use type_bridge_contract::query_plan::Operation;
use type_bridge_contract::schema::{DocumentId, OwnsFactId};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_orm::session::backend::QueryResult;
use type_bridge_orm::session::staged::{PlanAnswer, StagedQuery, TransactionOptions};
use type_bridge_orm::{
    ConnectOptions, Database, InstalledRuntimeProjection, ProjectedAttributeValue, ProjectedCreate,
    ProjectedCrudExecutor, ProjectedReference, TxType,
};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

fn rows(answer: &QueryResult) -> usize {
    match answer {
        QueryResult::Rows(rows) => rows.len(),
        other => panic!("expected rows, got {other:?}"),
    }
}

/// Connect to the opt-in live server with a fresh database name, or `None`
/// when the live address is unset or the server cannot carry `given` plans.
async fn live_database(stem: &str) -> Option<Database> {
    let address = std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS").ok()?;
    let name = live_database::name(stem);
    let db = Database::connect_with_options(
        &address,
        &name,
        &std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into()),
        &std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into()),
        {
            let mut options = ConnectOptions::default();
            options.http_port = std::env::var("TYPEDB_HTTP_PORT")
                .unwrap_or_else(|_| "8000".into())
                .parse()
                .expect("valid TypeDB HTTP port");
            options.tls = false;
            options.server_version = Some(
                std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_VERSION")
                    .unwrap_or_else(|_| "3.16.0-rc1".into())
                    .parse()
                    .unwrap(),
            );
            options
        },
    )
    .await
    .unwrap();
    // Plan inputs travel as `given` rows (TypeDB 3.12+ over band 10).
    if !db.supports_given_stage() {
        println!("skipped: TypeDB at {address} cannot carry the given stage plans need");
        return None;
    }
    db.create_database().await.unwrap();
    Some(db)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_query_purchase_and_write_plans_resolve_at_commit() {
    let Some(db) = live_database("plans").await else {
        return;
    };
    db.execute_raw(race::SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        r#"insert $i isa item, has item-id "I1", has stock 1, has price 40;
           $a isa account, has account-id "A1", has balance 100;
           $d isa doctor, has name "alice", has on-call true;"#,
        TxType::Write,
    )
    .await
    .unwrap();

    let mut tx = db.transaction(TransactionOptions::default());
    let bought = tx
        .stage_plan(&race::implicit_purchase("O1", "I1", "A1"))
        .unwrap();
    tx.commit().await.unwrap();
    let PlanAnswer::Matched(count) = *bought.get().unwrap() else {
        panic!("purchase must answer a matched count");
    };
    let expected: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/contracts/sdk_conformance/writes/purchase/expected.json"
    ))
    .unwrap();
    assert_eq!(
        serde_json::json!(["count", count]),
        expected["results"]["program"]["purchase"]
    );

    // Stock is now 0: the same pipeline matches no row and writes nothing.
    let refused = tx.stage_plan(&race::purchase("O2", "I1", "A1")).unwrap();
    let orders = tx
        .stage(StagedQuery::new("match $p isa purchase; select $p;", false))
        .unwrap();
    let stock = tx
        .stage(StagedQuery::new(
            "match $i isa item, has stock 0; $a isa account, has balance 60; select $i, $a;",
            false,
        ))
        .unwrap();
    let stocked = tx.stage_plan(&race::stock_read(Operation::Rows)).unwrap();
    tx.commit().await.unwrap();
    assert_eq!(*refused.get().unwrap(), PlanAnswer::Matched(0));
    assert_eq!(rows(&orders.get().unwrap()), 1);
    assert_eq!(rows(&stock.get().unwrap()), 1);
    assert!(matches!(&*stocked.get().unwrap(), PlanAnswer::Rows(rows) if rows.len() == 1));

    let touched = tx.stage_plan(&race::touch_rows()).unwrap();
    let touch = tx.stage_plan(&race::touch()).unwrap();
    let dropped = tx.stage_plan(&race::drop_price()).unwrap();
    let exists = tx.stage_plan(&race::stock_read(Operation::Exists)).unwrap();
    let count = tx.stage_plan(&race::stock_read(Operation::Count)).unwrap();
    tx.commit().await.unwrap();
    assert!(matches!(&*touched.get().unwrap(), PlanAnswer::Rows(rows) if rows.len() == 1));
    assert_eq!(*touch.get().unwrap(), PlanAnswer::Matched(1));
    assert_eq!(*dropped.get().unwrap(), PlanAnswer::Matched(1));
    assert_eq!(*exists.get().unwrap(), PlanAnswer::Exists(true));
    assert_eq!(*count.get().unwrap(), PlanAnswer::Count(1));
    let prices = db
        .execute_raw("match $i isa item, has price $p; select $i;", TxType::Read)
        .await
        .unwrap();
    assert_eq!(rows(&prices), 0);
    let on_call = db
        .execute_raw(
            "match $d isa doctor, has on-call true; select $d;",
            TxType::Read,
        )
        .await
        .unwrap();
    assert_eq!(rows(&on_call), 1);

    db.delete_database().await.unwrap();
    db.close().unwrap();
}

const PARTY_SCHEMA_YAML: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  note: { value: string }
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
    owns:
      note: { card: { min: 0, max: 1 } }
    relates:
      member: { card: { min: 1, max: 2 } }
plays:
  party:
    membership: [member]
"#;

const PARTY_SCHEMA_TYPEQL: &str = "define
attribute identifier, value string; attribute note, value string;
entity party @abstract, owns identifier @key, plays membership:member;
entity person sub party; entity company sub party;
relation membership, relates member @card(1..2), owns note @card(0..1);";

async fn raw_entity_rows(
    db: &Database,
    descriptor: &type_bridge_orm::_descriptor::EntityDescriptor,
    predicate: &str,
) -> Vec<type_bridge_orm::_dynamic::DynamicEntityRow> {
    let query = format!(
        "match $e isa! $t; $t sub person; {predicate} fetch {{ \"_iid\": iid($e), \"_type\": label($t), \"attributes\": {{ $e.* }} }};"
    );
    let QueryResult::Documents(documents) = db.execute_raw(&query, TxType::Read).await.unwrap()
    else {
        panic!("raw entity fetch must return documents");
    };
    documents
        .iter()
        .map(|document| {
            type_bridge_orm::_manager::hydration::hydrate_dynamic_entity(descriptor, document)
                .unwrap()
        })
        .collect()
}

async fn raw_relation_rows(
    db: &Database,
    descriptor: &type_bridge_orm::_descriptor::RelationDescriptor,
    excluded_player: &str,
) -> Vec<type_bridge_orm::_dynamic::DynamicRelationRow> {
    let query = format!(
        r#"match $r isa! $t; $t sub membership;
            not {{ $r links (member: $excluded); iid($excluded) == "{excluded_player}"; }};
            fetch {{ "_iid": iid($r), "_type": label($t), "attributes": {{ $r.* }},
                "_role_0_players": [ match $r links (member: $p); $p isa! $pt;
                    fetch {{ "_iid": iid($p), "_type": label($pt), "attributes": {{ $p.* }} }};
                ]
            }};"#
    );
    let QueryResult::Documents(documents) = db.execute_raw(&query, TxType::Read).await.unwrap()
    else {
        panic!("raw relation fetch must return documents");
    };
    documents
        .iter()
        .map(|document| {
            type_bridge_orm::_manager::hydration::hydrate_dynamic_relation(descriptor, document)
                .unwrap()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_managers_and_nested_iids_match_raw_builder_results() {
    use std::sync::Arc;
    use type_bridge_orm::_dynamic::{DynamicComparisonOp, DynamicExpr, DynamicRolePlayerInput};
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};
    let Some(db) = live_database("managers").await else {
        return;
    };
    let typeql = PARTY_SCHEMA_TYPEQL.replace(
        "plays membership:member;",
        "plays membership:member, plays employment:employee;",
    ) + " relation employment sub membership, relates employee as member @card(1..2);";
    db.execute_raw(&typeql, TxType::Schema).await.unwrap();
    let yaml = PARTY_SCHEMA_YAML.replace("plays:\n", "  employment:\n    sub: membership\n    relates:\n      employee: { as: member, card: { min: 1, max: 2 } }\nplays:\n")
        .replace("    membership: [member]", "    membership: [member]\n    employment: [employee]");
    let installed = party_projection_for_schema(&yaml);
    let registry = Arc::new(installed.match_registry().unwrap());
    let person = registry.entity("person").unwrap();
    let planned =
        DynamicEntityManager::from_registry(&db, Arc::clone(&registry), Arc::clone(&person));
    let first = planned
        .insert(&vec![(
            "identifier".into(),
            type_bridge_orm::AttributeValue::String("A".into()),
        )])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let second = planned
        .insert(&vec![(
            "identifier".into(),
            type_bridge_orm::AttributeValue::String("B".into()),
        )])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    assert_eq!(planned.count().await.unwrap(), 2);
    let iid_expression = db
        .execute_raw(
            &format!("match $p isa person; iid($p) == \"{first}\"; select $p;"),
            TxType::Read,
        )
        .await;
    assert!(
        iid_expression.is_ok(),
        "native IID expression comparison: {iid_expression:?}"
    );
    let inside_try = db.execute_raw(&format!("match $p isa person; try {{ $p has identifier $key; iid($p) == \"{first}\"; }}; select $p;"), TxType::Read).await;
    assert!(
        inside_try.is_ok(),
        "IID predicate inside Try: {inside_try:?}"
    );
    assert_eq!(
        planned.all().await.unwrap(),
        raw_entity_rows(&db, &person, "").await
    );
    for (expression, predicate) in [
        (
            DynamicExpr::Or {
                exprs: vec![
                    DynamicExpr::Iid { iid: first.clone() },
                    DynamicExpr::Iid {
                        iid: second.clone(),
                    },
                ],
            },
            format!("{{ $e iid {first}; }} or {{ $e iid {second}; }};"),
        ),
        (
            DynamicExpr::Not {
                expr: Box::new(DynamicExpr::Iid { iid: first.clone() }),
            },
            format!("not {{ $e iid {first}; }};"),
        ),
    ] {
        assert_eq!(
            planned
                .get_with_query(std::slice::from_ref(&expression), &[], None, None)
                .await
                .unwrap(),
            raw_entity_rows(&db, &person, &predicate).await
        );
    }
    assert!(
        planned
            .exists_exact_with_query(&[DynamicExpr::Compare {
                attr_name: "identifier".into(),
                operator: DynamicComparisonOp::Eq,
                value: type_bridge_orm::AttributeValue::String("A".into())
            }])
            .await
            .unwrap()
    );
    let membership = registry.relation("membership").unwrap();
    let relations =
        DynamicRelationManager::from_registry(&db, Arc::clone(&registry), Arc::clone(&membership));
    let relation_iid = relations
        .insert(
            &vec![(
                "note".into(),
                type_bridge_orm::AttributeValue::String("joined".into()),
            )],
            &[DynamicRolePlayerInput {
                role_name: "member".into(),
                player_type_name: "person".into(),
                iid: Some(first.clone()),
                key: None,
            }],
        )
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let lookup = DynamicExpr::RolePlayer {
        role_name: "member".into(),
        expr: Box::new(DynamicExpr::Iid { iid: first.clone() }),
    };
    let resolved = relations
        .get_exact_with_query(&[lookup], &[], Some(1), None)
        .await
        .expect("keyless relation resolves by role-player IID");
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].iid.as_deref(), Some(relation_iid.as_str()));
    let expression = DynamicExpr::Not {
        expr: Box::new(DynamicExpr::RolePlayer {
            role_name: "member".into(),
            expr: Box::new(DynamicExpr::Iid {
                iid: second.clone(),
            }),
        }),
    };
    assert_eq!(
        relations
            .get_with_query(std::slice::from_ref(&expression), &[], None, None)
            .await
            .unwrap(),
        raw_relation_rows(&db, &membership, &second).await
    );
    assert_eq!(
        relations
            .get_by_iid_exact(&relation_iid)
            .await
            .unwrap()
            .len(),
        1
    );
    relations.delete_by_iid_exact(&relation_iid).await.unwrap();
    planned.delete_by_iid_exact(&first).await.unwrap();
    planned.delete_by_iid_exact(&second).await.unwrap();
    assert_eq!(planned.count().await.unwrap(), 0);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_manager_heterogeneous_subtypes_keep_selection_evidence() {
    use std::sync::Arc;
    use type_bridge_orm::_manager::DynamicEntityManager;
    use type_bridge_orm::AttributeValue;
    let Some(db) = live_database("heterogeneous").await else {
        return;
    };
    db.execute_raw(
        &PARTY_SCHEMA_TYPEQL.replace(
            "entity company sub party;",
            "entity company sub party, owns note @card(0..1);",
        ),
        TxType::Schema,
    )
    .await
    .unwrap();
    let installed = party_projection_for_schema(&PARTY_SCHEMA_YAML.replace(
        "  company:\n    sub: party",
        "  company:\n    sub: party\n    owns:\n      note: { card: { min: 0, max: 1 } }",
    ));
    let registry = Arc::new(installed.match_registry().unwrap());
    let mut expected = Vec::new();
    for name in ["person", "company"] {
        let manager = DynamicEntityManager::from_registry(
            &db,
            Arc::clone(&registry),
            registry.entity(name).unwrap(),
        );
        expected.push(
            manager
                .insert(&vec![(
                    "identifier".into(),
                    AttributeValue::String(name.into()),
                )])
                .await
                .unwrap()
                .item()
                .expect("one inserted root")
                .iid
                .clone()
                .unwrap(),
        );
    }
    let manager = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("party").unwrap(),
    );
    let found = manager
        .get_with_query(&[], &[], Some(2), None)
        .await
        .expect("heterogeneous model partitions keep an independent root selection");
    let mut actual = found
        .iter()
        .map(|row| row.iid.clone().unwrap())
        .collect::<Vec<_>>();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn specialized_role_queries_keep_legacy_subtype_contract() {
    use std::sync::Arc;
    use type_bridge_orm::_dynamic::{DynamicExpr, DynamicRolePlayerInput};
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};
    use type_bridge_orm::AttributeValue;
    let Some(db) = live_database("specialized_contract").await else {
        return;
    };
    let typeql = PARTY_SCHEMA_TYPEQL.replace(
        "plays membership:member;",
        "plays membership:member, plays employment:employee;",
    ) + " relation employment sub membership, relates employee as member @card(1..2);";
    db.execute_raw(&typeql, TxType::Schema).await.unwrap();
    let yaml = PARTY_SCHEMA_YAML.replace("plays:\n", "  employment:\n    sub: membership\n    relates:\n      employee: { as: member, card: { min: 1, max: 2 } }\nplays:\n")
        .replace("    membership: [member]", "    membership: [member]\n    employment: [employee]");
    let installed = party_projection_for_schema(&yaml);
    let registry = Arc::new(installed.match_registry().unwrap());
    let people = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    let person = people
        .insert(&vec![(
            "identifier".into(),
            AttributeValue::String("P".into()),
        )])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let player = |role: &str| DynamicRolePlayerInput {
        role_name: role.into(),
        player_type_name: "person".into(),
        iid: Some(person.clone()),
        key: None,
    };
    let legacy = DynamicRelationManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.relation("membership").unwrap(),
    );
    let membership = legacy
        .insert(&vec![], &[player("member")])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let employment = DynamicRelationManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.relation("employment").unwrap(),
    )
    .insert(&vec![], &[player("employee")])
    .await
    .unwrap()
    .item()
    .expect("one inserted root")
    .iid
    .clone()
    .unwrap();
    let planned = DynamicRelationManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.relation("membership").unwrap(),
    );
    let predicate = DynamicExpr::RolePlayer {
        role_name: "member".into(),
        expr: Box::new(DynamicExpr::Iid {
            iid: person.clone(),
        }),
    };
    let exact = planned
        .get_exact_with_query(std::slice::from_ref(&predicate), &[], None, None)
        .await
        .unwrap();
    let inclusive = planned
        .get_with_query(&[predicate], &[], None, None)
        .await
        .unwrap();
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].iid.as_deref(), Some(membership.as_str()));
    assert_eq!(
        inclusive
            .iter()
            .map(|row| row.iid.clone().unwrap())
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from([membership, employment])
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_returning_deletes_hydrate_before_commit_on_both_execution_paths() {
    let Some(db) = live_database("tb_returning_helpers").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let installed = party_projection();
    let crud = ProjectedCrudExecutor::new(&installed);
    let person_type = party_type(TypeKind::Entity, "person");
    let relation_type = party_type(TypeKind::Relation, "membership");
    for controlled in [false, true] {
        let create = ProjectedCreate::try_new(
            &installed,
            person_type.clone(),
            vec![(
                OwnsFactId::new(
                    person_type.clone(),
                    type_bridge_contract::id::AttributeId::new("identifier").unwrap(),
                )
                .unwrap(),
                vec![party_text(
                    &installed,
                    "identifier",
                    if controlled { "controlled" } else { "direct" },
                )],
            )],
            vec![],
        )
        .unwrap();
        let person = crud
            .insert_entity(&db, &create)
            .await
            .unwrap()
            .into_items()
            .pop()
            .expect("one written root");
        let relation = crud
            .insert_relation(
                &db,
                &membership(
                    &installed,
                    person.try_to_reference(&installed).unwrap(),
                    "snapshot",
                ),
            )
            .await
            .unwrap()
            .into_items()
            .pop()
            .expect("one written root");
        let deleted = if controlled {
            crud.delete_relation_by_iid_returning_controlled(
                &db,
                &relation_type,
                relation.iid(),
                Default::default(),
                Default::default(),
            )
            .await
        } else {
            crud.delete_relation_by_iid_returning(&db, &relation_type, relation.iid())
                .await
        }
        .unwrap()
        .into_items()
        .pop()
        .unwrap();
        assert!(deleted.is_deleted());
        assert_eq!(deleted.fields(), relation.fields());
        let member = RoleId::new("membership", "member").unwrap();
        assert_eq!(deleted.roles()[&member][0].iid(), person.iid());
        assert!(
            crud.get_relation_by_iid(&db, &relation_type, relation.iid())
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            crud.get_entity_by_iid(&db, &person_type, person.iid())
                .await
                .unwrap()
                .is_some()
        );
        let deleted = if controlled {
            crud.delete_entity_by_iid_returning_controlled(
                &db,
                &person_type,
                person.iid(),
                Default::default(),
                Default::default(),
            )
            .await
        } else {
            crud.delete_entity_by_iid_returning(&db, &person_type, person.iid())
                .await
        }
        .unwrap()
        .into_items()
        .pop()
        .unwrap();
        assert_eq!(deleted.type_id(), &person_type);
        assert_eq!(deleted.fields(), person.fields());
        assert!(deleted.is_deleted());
        assert!(
            crud.get_entity_by_iid(&db, &person_type, person.iid())
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            crud.delete_entity_by_iid_returning(&db, &person_type, person.iid())
                .await
                .unwrap()
                .into_items()
                .pop()
                .is_none()
        );
    }
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dynamic_returning_deletes_preserve_subtype_and_relation_players() {
    use std::sync::Arc;
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};

    let Some(db) = live_database("tb_returning_dynamic").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let installed = party_projection();
    let crud = ProjectedCrudExecutor::new(&installed);
    let person_type = party_type(TypeKind::Entity, "person");
    let relation_type = party_type(TypeKind::Relation, "membership");
    let create = ProjectedCreate::try_new(
        &installed,
        person_type.clone(),
        vec![(
            OwnsFactId::new(
                person_type.clone(),
                type_bridge_contract::id::AttributeId::new("identifier").unwrap(),
            )
            .unwrap(),
            vec![party_text(&installed, "identifier", "dynamic")],
        )],
        vec![],
    )
    .unwrap();
    let person = crud
        .insert_entity(&db, &create)
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    let relation = crud
        .insert_relation(
            &db,
            &membership(
                &installed,
                person.try_to_reference(&installed).unwrap(),
                "snapshot",
            ),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    let relations = DynamicRelationManager::from_registry(
        &db,
        installed.manager_registry().unwrap(),
        Arc::new(
            installed
                .relation_descriptor(&relation_type)
                .unwrap()
                .clone(),
        ),
    );
    let snapshots = relations
        .delete_many_by_iid_exact_returning(&[relation.iid().to_owned()])
        .await
        .unwrap();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0]["_type"], "membership");
    let players = snapshots[0]["role_players"].as_array().unwrap();
    assert_eq!(players.len(), 1);
    assert_eq!(players[0]["iid"], person.iid());
    assert_eq!(players[0]["attributes"]["identifier"], "dynamic");
    assert!(
        crud.get_relation_by_iid(&db, &relation_type, relation.iid())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        crud.get_entity_by_iid(&db, &person_type, person.iid())
            .await
            .unwrap()
            .is_some()
    );
    let people = DynamicEntityManager::from_registry(
        &db,
        installed.manager_registry().unwrap(),
        Arc::new(installed.entity_descriptor(&person_type).unwrap().clone()),
    );
    let snapshots = people
        .delete_many_by_iid_exact_returning(&[person.iid().to_owned()])
        .await
        .unwrap();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0]["_type"], "person");
    assert!(
        crud.get_entity_by_iid(&db, &person_type, person.iid())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        people
            .delete_many_by_iid_exact_returning(&[person.iid().to_owned()])
            .await
            .unwrap()
            .is_empty()
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

fn party_projection() -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("plan-execute-live-party.yaml").unwrap(),
        PARTY_SCHEMA_YAML,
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
            &[ProjectionHandler::python_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap()
}

fn party_projection_with_authority() -> InstalledRuntimeProjection {
    party_projection_for_schema(PARTY_SCHEMA_YAML)
}

fn party_projection_for_schema(yaml: &str) -> InstalledRuntimeProjection {
    party_projection_for_profile(yaml, "typedb-3.13.6/v1")
}

fn party_projection_for_profile(yaml: &str, profile: &str) -> InstalledRuntimeProjection {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("authority.yaml").unwrap(), yaml)]).unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let profile = SemanticProfileId::new(profile).unwrap();
    let resolved = resolve(&declared, &profile).unwrap();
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
    let context = type_bridge_schema::ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new("manager-live").unwrap(),
        profile,
        type_bridge_schema::schema_authority_capability_vocabulary(),
    );
    let authority = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &context,
    )
    .unwrap();
    installed.with_schema_authority(&authority)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_exact_updates_clear_optional_entity_and_relation_fields() {
    use std::sync::Arc;
    use type_bridge_orm::_dynamic::DynamicRolePlayerInput;
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};
    use type_bridge_orm::AttributeValue;
    let Ok(address) = std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS") else {
        return;
    };
    let name = live_database::name("clear");
    let version = std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_VERSION").unwrap();
    let db = Database::connect_with_options(&address, &name, "admin", "password", {
        let mut options = ConnectOptions::default();
        options.http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap().parse().unwrap();
        options.tls = false;
        options.server_version = Some(version.parse().unwrap());
        options
    })
    .await
    .unwrap();
    db.create_database().await.unwrap();
    db.execute_raw(
        &PARTY_SCHEMA_TYPEQL.replace(
            "entity person sub party;",
            "entity person sub party, owns note @card(0..1);",
        ),
        TxType::Schema,
    )
    .await
    .unwrap();
    let profile = "typedb-3.13.6/v1";
    let installed = party_projection_for_profile(
        &PARTY_SCHEMA_YAML.replace(
            "  person:\n    sub: party",
            "  person:\n    sub: party\n    owns:\n      note: { card: { min: 0, max: 1 } }",
        ),
        profile,
    );
    let registry = Arc::new(installed.match_registry().unwrap());
    let people = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    let relations = DynamicRelationManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.relation("membership").unwrap(),
    );
    let iid = people
        .insert(&vec![
            ("identifier".into(), AttributeValue::String("clear".into())),
            ("note".into(), AttributeValue::String("before".into())),
        ])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let player = DynamicRolePlayerInput {
        role_name: "member".into(),
        player_type_name: "person".into(),
        iid: Some(iid.clone()),
        key: None,
    };
    let relation = relations
        .insert(
            &vec![("note".into(), AttributeValue::String("before".into()))],
            std::slice::from_ref(&player),
        )
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    people.update_exact(&iid, &vec![]).await.unwrap();
    relations
        .update_exact(&relation, &vec![], &[player])
        .await
        .unwrap();
    let people_after = people.get_by_iid_exact(&iid).await.unwrap().unwrap();
    assert_eq!(
        people_after.attributes,
        vec![("identifier".into(), AttributeValue::String("clear".into()))]
    );
    let relations_after = relations.get_by_iid_exact(&relation).await.unwrap();
    assert_eq!(relations_after.len(), 1);
    assert!(relations_after[0].attributes.is_empty());
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

fn party_type(kind: TypeKind, label: &str) -> TypeId {
    TypeId::new(kind, label).unwrap()
}

fn party_text(
    installed: &InstalledRuntimeProjection,
    attribute: &str,
    value: &str,
) -> ProjectedAttributeValue {
    ProjectedAttributeValue::try_new(
        installed,
        party_type(TypeKind::Attribute, attribute),
        CanonicalValue::String(CanonicalString::new(value).unwrap()),
    )
    .unwrap()
}

fn membership(
    installed: &InstalledRuntimeProjection,
    reference: ProjectedReference,
    note: &str,
) -> ProjectedCreate {
    let membership = party_type(TypeKind::Relation, "membership");
    let note_field = OwnsFactId::new(
        membership.clone(),
        type_bridge_contract::id::AttributeId::new("note").unwrap(),
    )
    .unwrap();
    ProjectedCreate::try_new(
        installed,
        membership,
        vec![(note_field, vec![party_text(installed, "note", note)])],
        vec![(
            RoleId::new("membership", "member").unwrap(),
            vec![reference],
        )],
    )
    .unwrap()
}

fn key_reference(
    installed: &InstalledRuntimeProjection,
    label: &str,
    key: &str,
) -> ProjectedReference {
    let referenced = party_type(TypeKind::Entity, label);
    let party = party_type(TypeKind::Entity, "party");
    let field = OwnsFactId::new(
        party,
        type_bridge_contract::id::AttributeId::new("identifier").unwrap(),
    )
    .unwrap();
    let field = installed.projection().models()[&referenced]
        .query_tokens()
        .fields()
        .values()
        .find(|token| token.declaring_id() == &field)
        .map(|token| token.id().clone())
        .unwrap();
    ProjectedReference::try_new(
        installed,
        referenced,
        None,
        vec![(field, party_text(installed, "identifier", key))],
    )
    .unwrap()
}

/// Relation inserts resolve exact, polymorphic and IID references inside the
/// write's own pipeline; a missing reference writes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_relation_inserts_resolve_references_inside_the_write() {
    let Some(db) = live_database("tb_plan_references").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        r#"insert $p isa person, has identifier "ada"; $c isa company, has identifier "acme";"#,
        TxType::Write,
    )
    .await
    .unwrap();
    let installed = party_projection();
    let crud = ProjectedCrudExecutor::new(&installed);
    let member = RoleId::new("membership", "member").unwrap();
    let membership_type = party_type(TypeKind::Relation, "membership");

    // Exact: one candidate type.
    let exact = crud
        .insert_relation(
            &db,
            &membership(
                &installed,
                key_reference(&installed, "person", "ada"),
                "exact",
            ),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    // Hydrated from the write's own fetch, equal to a separate read.
    let read = crud
        .get_relation_by_iid(&db, &membership_type, exact.iid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.fields(), exact.fields());
    assert_eq!(read.roles(), exact.roles());
    let ada = &exact.roles()[&member][0];
    assert_eq!(ada.type_id(), &party_type(TypeKind::Entity, "person"));

    // Polymorphic: the abstract `party` resolves through a disjunction.
    let polymorphic = crud
        .insert_relation(
            &db,
            &membership(
                &installed,
                key_reference(&installed, "party", "acme"),
                "polymorphic",
            ),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(
        polymorphic.roles()[&member][0].type_id(),
        &party_type(TypeKind::Entity, "company")
    );

    // By IID, through the abstract type as well.
    let by_iid = ProjectedReference::try_new(
        &installed,
        party_type(TypeKind::Entity, "party"),
        Some(ada.iid().to_owned()),
        vec![],
    )
    .unwrap();
    let again = crud
        .insert_relation(&db, &membership(&installed, by_iid, "iid"))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(again.roles()[&member][0].iid(), ada.iid());

    // Repeated references follow TypeQL semantics and report the actual player set.
    let party_iid = ProjectedReference::try_new(
        &installed,
        party_type(TypeKind::Entity, "party"),
        Some(ada.iid().to_owned()),
        vec![],
    )
    .unwrap();
    let doubled = ProjectedCreate::try_new(
        &installed,
        membership_type.clone(),
        vec![],
        vec![(
            member.clone(),
            vec![party_iid, key_reference(&installed, "party", "ada")],
        )],
    )
    .unwrap();
    let duplicate = crud.insert_relation(&db, &doubled).await.unwrap();
    assert_eq!(duplicate.count(), 1);
    assert_eq!(duplicate.item().unwrap().roles()[&member].len(), 1);
    assert_eq!(
        duplicate.item().unwrap().roles()[&member][0].iid(),
        ada.iid()
    );

    // Missing: the write matches no row, so nothing is stored.
    let missing = crud
        .insert_relation(
            &db,
            &membership(
                &installed,
                key_reference(&installed, "party", "nobody"),
                "missing",
            ),
        )
        .await
        .unwrap();
    assert_eq!(missing.count(), 0);
    assert_eq!(
        crud.count_relations(&db, &membership_type).await.unwrap(),
        4
    );

    db.delete_database().await.unwrap();
    db.close().unwrap();
}

const PERSON_SCHEMA_YAML: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  email: { value: string }
  nickname: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
      email: { card: { min: 0, max: 1 } }
      nickname: { card: { min: 0 } }
  employee:
    sub: person
"#;

const PERSON_SCHEMA_TYPEQL: &str = "define
attribute identifier, value string; attribute email, value string;
attribute nickname, value string;
entity person, owns identifier @key, owns email @card(0..1), owns nickname @card(0..);
entity employee sub person;";

fn person_projection() -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("plan-execute-live-person.yaml").unwrap(),
        PERSON_SCHEMA_YAML,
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
            &[ProjectionHandler::python_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap()
}

fn person_field(name: &str) -> OwnsFactId {
    OwnsFactId::new(
        party_type(TypeKind::Entity, "person"),
        type_bridge_contract::id::AttributeId::new(name).unwrap(),
    )
    .unwrap()
}

fn person(
    installed: &InstalledRuntimeProjection,
    key: &str,
    email: Option<&str>,
) -> ProjectedCreate {
    let mut fields = vec![(
        person_field("identifier"),
        vec![party_text(installed, "identifier", key)],
    )];
    if let Some(email) = email {
        fields.push((
            person_field("email"),
            vec![party_text(installed, "email", email)],
        ));
    }
    ProjectedCreate::try_new(
        installed,
        party_type(TypeKind::Entity, "person"),
        fields,
        vec![],
    )
    .unwrap()
}

fn texts(thing: &type_bridge_orm::ProjectedThing, field: &str) -> Vec<String> {
    thing
        .fields()
        .get(
            &OwnsFactId::new(
                thing.type_id().clone(),
                type_bridge_contract::id::AttributeId::new(field).unwrap(),
            )
            .unwrap(),
        )
        .map(|values| {
            values
                .iter()
                .map(|value| match value.value() {
                    CanonicalValue::String(text) => text.as_str().to_owned(),
                    other => panic!("expected text, got {other:?}"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A put is one plan: it creates a new key, replaces every non-key field of
/// an existing one (omitted fields are cleared, as the helper always did),
/// and two puts racing on one new key serialize on its `@key` lock.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_put_is_one_plan_with_replace_semantics_and_key_races() {
    let Some(db) = live_database("tb_plan_put").await else {
        return;
    };
    db.execute_raw(PERSON_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let installed = person_projection();
    let crud = ProjectedCrudExecutor::new(&installed);
    let person_type = party_type(TypeKind::Entity, "person");

    // New key: inserted.
    let created = crud
        .put_entity(&db, &person(&installed, "ada", Some("a@example.test")))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(texts(&created, "email"), ["a@example.test"]);
    db.execute_raw(
        r#"match $p isa person, has identifier "ada"; insert $p has nickname "A", has nickname "Ad";"#,
        TxType::Write,
    )
    .await
    .unwrap();

    // Existing key, different fields: updated in place; the omitted
    // multi-valued nickname is cleared.
    let updated = crud
        .put_entity(&db, &person(&installed, "ada", Some("b@example.test")))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(updated.iid(), created.iid());
    assert_eq!(texts(&updated, "email"), ["b@example.test"]);
    let read = crud
        .get_entity_by_iid(&db, &person_type, updated.iid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.fields(), updated.fields());
    assert!(texts(&updated, "nickname").is_empty());

    // Partial attribute set (key only): the stored email is cleared, not kept.
    let partial = crud
        .put_entity(&db, &person(&installed, "ada", None))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(partial.iid(), created.iid());
    assert!(texts(&partial, "email").is_empty());
    assert_eq!(crud.count_entities(&db, &person_type).await.unwrap(), 1);

    // Two puts of one new key in overlapping transactions: the first commit
    // wins, the second is rejected and stores nothing.
    let first = db.transaction_context(TxType::Write).await.unwrap();
    let second = db.transaction_context(TxType::Write).await.unwrap();
    crud.put_entity_in_transaction(&first, &person(&installed, "bob", Some("1@example.test")))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    crud.put_entity_in_transaction(&second, &person(&installed, "bob", Some("2@example.test")))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    first.commit_classified().await.unwrap();
    assert!(second.commit_classified().await.is_err());
    assert_eq!(crud.count_entities(&db, &person_type).await.unwrap(), 2);
    let bob = db
        .execute_raw(
            r#"match $p isa person, has identifier "bob", has email "1@example.test"; select $p;"#,
            TxType::Read,
        )
        .await
        .unwrap();
    assert_eq!(rows(&bob), 1);

    // A subtype instance holding the key is not a match for the exact
    // type: the put inserts, collides on the key, and leaves it untouched.
    db.execute_raw(
        r#"insert $e isa employee, has identifier "emp", has email "e@example.test";"#,
        TxType::Write,
    )
    .await
    .unwrap();
    let error = crud
        .put_entity(&db, &person(&installed, "emp", Some("x@example.test")))
        .await
        .unwrap_err();
    assert_eq!(error.code().as_str(), "provider_operation_failed");
    assert_eq!(error.failure().unwrap().code(), Some("CNT9"));
    let employee = db
        .execute_raw(
            r#"match $e isa! employee, has identifier "emp", has email "e@example.test"; select $e;"#,
            TxType::Read,
        )
        .await
        .unwrap();
    assert_eq!(rows(&employee), 1);

    db.delete_database().await.unwrap();
    db.close().unwrap();
}

fn person_with(
    installed: &InstalledRuntimeProjection,
    key: &str,
    email: Option<&str>,
    nicknames: &[&str],
) -> ProjectedCreate {
    let mut fields = vec![(
        person_field("identifier"),
        vec![party_text(installed, "identifier", key)],
    )];
    if let Some(email) = email {
        fields.push((
            person_field("email"),
            vec![party_text(installed, "email", email)],
        ));
    }
    fields.push((
        person_field("nickname"),
        nicknames
            .iter()
            .map(|nickname| party_text(installed, "nickname", nickname))
            .collect(),
    ));
    ProjectedCreate::try_new(
        installed,
        party_type(TypeKind::Entity, "person"),
        fields,
        vec![],
    )
    .unwrap()
}

fn sorted(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values
}

/// Insert, update, put and delete are one plan each, with the helpers'
/// complete-replacement semantics, multi-valued fields and relation roles.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_single_writes_are_one_plan_each() {
    let Some(db) = live_database("tb_plan_single").await else {
        return;
    };
    db.execute_raw(PERSON_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let installed = person_projection();
    let crud = ProjectedCrudExecutor::new(&installed);
    let person_type = party_type(TypeKind::Entity, "person");

    let inserted = crud
        .insert_entity(
            &db,
            &person_with(&installed, "ada", Some("a@x.test"), &["x", "y"]),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(sorted(texts(&inserted, "nickname")), ["x", "y"]);
    let updated = crud
        .update_entity(
            &db,
            inserted.iid(),
            &person_with(&installed, "ada", Some("b@x.test"), &["z"]),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(texts(&updated, "email"), ["b@x.test"]);
    assert_eq!(texts(&updated, "nickname"), ["z"]);
    let read = crud
        .get_entity_by_iid(&db, &person_type, inserted.iid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.fields(), updated.fields());
    // A put giving a multi-valued field replaces its values in one plan.
    let put = crud
        .put_entity(&db, &person_with(&installed, "ada", None, &["p", "q"]))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(put.iid(), inserted.iid());
    assert_eq!(sorted(texts(&put, "nickname")), ["p", "q"]);
    assert!(texts(&put, "email").is_empty());
    crud.delete_entity_by_iid(&db, &person_type, inserted.iid())
        .await
        .unwrap();
    assert!(
        crud.get_entity_by_iid(&db, &person_type, inserted.iid())
            .await
            .unwrap()
            .is_none()
    );
    // Deleting an absent thing is not an error.
    crud.delete_entity_by_iid(&db, &person_type, inserted.iid())
        .await
        .unwrap();
    // In a transaction the delete lands at commit; absent is not an error.
    let staged = crud
        .insert_entity(&db, &person_with(&installed, "bob", None, &[]))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    let tx = db.transaction_context(TxType::Write).await.unwrap();
    for _ in 0..2 {
        crud.delete_entity_by_iid_in_transaction(&tx, &person_type, staged.iid())
            .await
            .unwrap();
    }
    assert!(
        crud.get_entity_by_iid(&db, &person_type, staged.iid())
            .await
            .unwrap()
            .is_some()
    );
    tx.commit_classified().await.unwrap();
    assert!(
        crud.get_entity_by_iid(&db, &person_type, staged.iid())
            .await
            .unwrap()
            .is_none()
    );
    db.delete_database().await.unwrap();

    let Some(db) = live_database("tb_plan_single_rel").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        r#"insert $p isa person, has identifier "ada"; $c isa company, has identifier "acme";"#,
        TxType::Write,
    )
    .await
    .unwrap();
    let installed = party_projection();
    let crud = ProjectedCrudExecutor::new(&installed);
    let member = RoleId::new("membership", "member").unwrap();
    let membership_type = party_type(TypeKind::Relation, "membership");
    let relation = crud
        .insert_relation(
            &db,
            &membership(
                &installed,
                key_reference(&installed, "person", "ada"),
                "first",
            ),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    // Relation update clears the role and attaches the new player.
    let moved = crud
        .update_relation(
            &db,
            relation.iid(),
            &membership(
                &installed,
                key_reference(&installed, "party", "acme"),
                "second",
            ),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(moved.iid(), relation.iid());
    assert_eq!(moved.roles()[&member].len(), 1);
    assert_eq!(
        moved.roles()[&member][0].type_id(),
        &party_type(TypeKind::Entity, "company")
    );
    let read = crud
        .get_relation_by_iid(&db, &membership_type, relation.iid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.fields(), moved.fields());
    assert_eq!(read.roles(), moved.roles());
    for _ in 0..2 {
        crud.delete_relation_by_iid(&db, &membership_type, relation.iid())
            .await
            .unwrap();
    }
    assert_eq!(
        crud.count_relations(&db, &membership_type).await.unwrap(),
        0
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

const TAGGING_SCHEMA_YAML: &str = r#"format: typebridge.schema/v2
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
"#;

/// Replaces the notes and members of one membership that holds `size` old
/// notes and `size` members, first with `update`, then with a keyed `put`,
/// keeping the first `kept` members, and checks the answer: one model with
/// the kept members and the one new note.
async fn wide_relation_replacement_case(size: usize, kept: usize) -> Option<()> {
    let db = live_database("wide_clears").await?;
    db.execute_raw(
        &PARTY_SCHEMA_TYPEQL
            .replace("relates member @card(1..2)", "relates member @card(1..)")
            .replace(
                "owns note @card(0..1)",
                "owns identifier @key, owns note @card(0..)",
            ),
        TxType::Schema,
    )
    .await
    .unwrap();
    let installed = party_projection_for_schema(
        &PARTY_SCHEMA_YAML
            .replace(
                "member: { card: { min: 1, max: 2 } }",
                "member: { card: { min: 1 } }",
            )
            .replace(
                "      note: { card: { min: 0, max: 1 } }",
                "      identifier: { key: true }\n      note: { card: { min: 0 } }",
            ),
    );
    let people = (0..size)
        .map(|i| format!("$p{i} isa person, has identifier \"p{i}\";"))
        .collect::<Vec<_>>()
        .join(" ");
    let links = (0..size)
        .map(|i| format!("member: $p{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    db.execute_raw(
        &format!("insert {people} $r isa membership, has identifier \"wide\", links ({links});"),
        TxType::Write,
    )
    .await
    .unwrap();
    let crud = ProjectedCrudExecutor::new(&installed);
    let kind = party_type(TypeKind::Relation, "membership");
    let role = RoleId::new("membership", "member").unwrap();
    let field = |owner: &TypeId, name: &str| {
        OwnsFactId::new(
            owner.clone(),
            type_bridge_contract::id::AttributeId::new(name).unwrap(),
        )
        .unwrap()
    };
    let QueryResult::Documents(people) = db
        .execute_raw(
            "match $p isa person; fetch { \"iid\": iid($p) };",
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("documents");
    };
    let references = people
        .iter()
        .map(|person| {
            ProjectedReference::try_new(
                &installed,
                party_type(TypeKind::Entity, "person"),
                Some(person["iid"].as_str().unwrap().to_owned()),
                vec![],
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let input = |prefix: &str| {
        let fields = vec![
            (
                field(&kind, "identifier"),
                vec![party_text(&installed, "identifier", "wide")],
            ),
            (
                field(&kind, "note"),
                vec![party_text(&installed, "note", prefix)],
            ),
        ];
        ProjectedCreate::try_new(
            &installed,
            kind.clone(),
            fields,
            vec![(role.clone(), references[..kept].to_vec())],
        )
        .unwrap()
    };
    let QueryResult::Documents(relations) = db
        .execute_raw(
            "match $r isa membership; fetch { \"iid\": iid($r) };",
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("documents");
    };
    let iid = relations[0]["iid"].as_str().unwrap();
    for put in [false, true] {
        let notes = (0..size)
            .map(|i| format!("has note \"old{i}\""))
            .collect::<Vec<_>>()
            .join(", ");
        db.execute_raw(
            &format!("match $r isa membership, iid {iid}; insert $r {notes};"),
            TxType::Write,
        )
        .await
        .unwrap();
        let restore_players = format!(
            "match $r isa membership, iid {iid}; $p isa person; insert $r links (member: $p);"
        );
        db.execute_raw(&restore_players, TxType::Write)
            .await
            .unwrap();
        let replacement = input(if put { "put" } else { "new" });
        let result = if put {
            crud.put_relation_controlled(&db, &replacement, Default::default(), Default::default())
                .await
        } else {
            crud.update_relation_controlled(
                &db,
                iid,
                &replacement,
                Default::default(),
                Default::default(),
            )
            .await
        }
        .unwrap();
        assert_eq!(result.count(), 1, "put={put}");
        assert_eq!(
            result.item().unwrap().roles()[&role].len(),
            kept,
            "put={put}"
        );
        assert_eq!(
            result.item().unwrap().fields()[&field(&kind, "note")].len(),
            1,
            "put={put}"
        );
    }
    db.delete_database().await.unwrap();
    db.close().unwrap();
    Some(())
}

/// The update and the keyed put of a relation clear its old notes (a list
/// field) and members (a role) in one statement, then attach the
/// replacement. That statement reads the product of the old values, as
/// TypeDB does for it: measured on 3.16.0-rc0 in raw TypeQL, 150 notes by
/// 150 members is 22,500 rows and about 0.3 s, and the projected calls took
/// about 20 s each at that size. Twelve notes by twelve members (144 rows)
/// keeps the test to a few seconds and still has several old values of
/// both; keeping one member and keeping all twelve checks that the answer
/// is one model with exactly the kept members and the one new note.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn projected_wide_relation_update_and_put_answer_one_model_with_the_kept_members() {
    for kept in [1, 12] {
        if wide_relation_replacement_case(12, kept).await.is_none() {
            return;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expired_staged_write_does_not_wait_for_busy_provider_rollback() {
    let Some(db) = live_database("deadline_cleanup").await else {
        return;
    };
    db.execute_raw(
        "define attribute tag, value string; entity thing, owns tag @card(0..);",
        TxType::Schema,
    )
    .await
    .unwrap();
    // 200 x 200 pairs keep the provider busy far beyond the 100 ms deadline
    // even on a fast, idle host; 50 x 50 finished in time on CI runners.
    let tags = (0..200)
        .map(|i| format!("has tag \"tag{i}\""))
        .collect::<Vec<_>>()
        .join(", ");
    db.execute_raw(&format!("insert $x isa thing, {tags};"), TxType::Write)
        .await
        .unwrap();
    let mut transaction = db.transaction(
        TransactionOptions::default()
            .with_timeout(type_bridge_orm::QueryTimeout::from_milliseconds(100)),
    );
    transaction.stage(StagedQuery::new("match $x isa thing; try { $x has tag $a; }; try { $x has tag $b; }; delete if { isset $a; } then { has $a of $x; }; if { isset $b; } then { has $b of $x; };", true)).unwrap();
    let started = std::time::Instant::now();
    let error = transaction.commit().await.unwrap_err();
    assert_eq!(
        error.diagnostic().code().as_str(),
        "transaction_deadline_exceeded"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    let result = db
        .execute_raw(
            "match $x isa thing, has tag $tag; select $tag;",
            TxType::Read,
        )
        .await
        .unwrap();
    assert_eq!(rows(&result), 200);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn projected_updates_write_changed_keys_and_typedb_refuses_a_shared_key() {
    let Some(db) = live_database("changed_keys").await else {
        return;
    };
    db.execute_raw(
        &PARTY_SCHEMA_TYPEQL.replace(
            "entity person sub party;",
            "entity person sub party, owns note @card(0..1);",
        ),
        TxType::Schema,
    )
    .await
    .unwrap();
    let installed = party_projection_for_schema(&PARTY_SCHEMA_YAML.replace(
        "  person:\n    sub: party",
        "  person:\n    sub: party\n    owns:\n      note: { card: { min: 0, max: 1 } }",
    ));
    let crud = ProjectedCrudExecutor::new(&installed);
    let kind = party_type(TypeKind::Entity, "person");
    let field = |name| {
        OwnsFactId::new(
            kind.clone(),
            type_bridge_contract::id::AttributeId::new(name).unwrap(),
        )
        .unwrap()
    };
    let input = |key, note| {
        ProjectedCreate::try_new(
            &installed,
            kind.clone(),
            vec![
                (
                    field("identifier"),
                    vec![party_text(&installed, "identifier", key)],
                ),
                (field("note"), vec![party_text(&installed, "note", note)]),
            ],
            vec![],
        )
        .unwrap()
    };
    // TypeDB refuses the write itself: `[CNT9] Constraint '@unique' has
    // been violated`, passed on as the provider's refusal.
    let assert_unique_refusal =
        |error: &type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic| {
            assert_eq!(error.code().as_str(), "provider_operation_failed");
            let detail = |name| {
                format!(
                    "{:?}",
                    error.details().get(
                        &type_bridge_contract::sdk_diagnostic::SdkDiagnosticName::new(name)
                            .unwrap()
                    )
                )
            };
            assert!(detail("provider_code").contains("\"CNT9\""), "{error:?}");
            assert!(detail("rejection").contains("\"unique\""), "{error:?}");
        };
    let key_of =
        |thing: &type_bridge_orm::ProjectedThing| thing.fields()[&field("identifier")][0].clone();
    let inserted = crud
        .insert_entity(&db, &input("first", "before"))
        .await
        .unwrap();
    let iid = inserted.item().unwrap().iid().to_owned();
    // An update may change the key, as in TypeDB: the new key is written.
    for (controlled, key) in [(false, "first-renamed"), (true, "first-renamed-again")] {
        let replacement = input(key, "renamed");
        let updated = if controlled {
            crud.update_entity_controlled(
                &db,
                &iid,
                &replacement,
                Default::default(),
                Default::default(),
            )
            .await
        } else {
            crud.update_entity(&db, &iid, &replacement).await
        }
        .unwrap();
        assert_eq!(
            key_of(updated.item().unwrap()),
            party_text(&installed, "identifier", key)
        );
        let stored = crud
            .get_entity_by_iid(&db, &kind, &iid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(key_of(&stored), party_text(&installed, "identifier", key));
        // An IID that matches nothing writes nothing and answers no thing.
        let absent = crud.update_entity(&db, "0x00", &replacement).await.unwrap();
        assert_eq!(absent.count(), 0);
    }
    let second = crud
        .insert_entity(&db, &input("second", "before"))
        .await
        .unwrap();
    let second_iid = second.item().unwrap().iid().to_owned();
    let control = || {
        type_bridge_orm::ProjectedBatchInvocationControl::capture(
            Default::default(),
            Default::default(),
        )
    };
    let batch = |rows: Vec<(&str, &'static str)>| {
        type_bridge_orm::ProjectedBatch::try_new(
            &installed,
            kind.clone(),
            type_bridge_orm::ProjectedBatchOperation::Update,
            rows.into_iter()
                .map(|(iid, key)| type_bridge_orm::ProjectedBatchRow::Update {
                    iid: iid.into(),
                    replacement: input(key, "batch"),
                })
                .collect(),
        )
        .unwrap()
    };
    // Two keys change in one batch.
    let written = type_bridge_orm::ProjectedBatchExecutor::new(&installed)
        .execute(
            &db,
            &batch(vec![(&iid, "a"), (&second_iid, "b")]),
            control(),
        )
        .await
        .unwrap();
    let type_bridge_orm::ProjectedBatchResult::Things(written) = written else {
        panic!("written things");
    };
    assert_eq!(written.count(), 2);
    // A write that leaves two things with one key is TypeDB's to refuse;
    // the caller gets that refusal and nothing is written.
    let clash = crud
        .update_entity(&db, &second_iid, &input("a", "clash"))
        .await
        .unwrap_err();
    assert_unique_refusal(&clash);
    let stored = crud
        .get_entity_by_iid(&db, &kind, &second_iid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(key_of(&stored), party_text(&installed, "identifier", "b"));
    let filter =
        type_bridge_orm::ProjectedManagerFilter::try_new(&installed, kind.clone()).unwrap();
    let clash = type_bridge_orm::ProjectedManagerFilterExecutor::new(&installed)
        .update_on_target(
            type_bridge_orm::QueryTarget::Database(&db),
            &filter,
            input("everyone", "clash"),
            type_bridge_orm::ProjectedManagerFilterInvocationControl::capture(
                Default::default(),
                Default::default(),
            ),
        )
        .await
        .unwrap_err()
        .into_diagnostic(type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write);
    assert_unique_refusal(&clash);
    let stored = crud
        .get_entity_by_iid(&db, &kind, &iid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(key_of(&stored), party_text(&installed, "identifier", "a"));
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

/// Relation updates with several players stay one document set; an update
/// with no players runs the released path, which refuses it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_relation_updates_with_many_players_and_none() {
    let Some(db) = live_database("tb_plan_rel_update").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        r#"insert $p isa person, has identifier "ada"; $c isa company, has identifier "acme";"#,
        TxType::Write,
    )
    .await
    .unwrap();
    let installed = party_projection();
    let crud = ProjectedCrudExecutor::new(&installed);
    let member = RoleId::new("membership", "member").unwrap();
    let two = |installed: &InstalledRuntimeProjection, note: &str| {
        let mut create = membership(installed, key_reference(installed, "person", "ada"), note);
        create = ProjectedCreate::try_new(
            installed,
            party_type(TypeKind::Relation, "membership"),
            create
                .fields()
                .iter()
                .map(|(f, v)| (f.clone(), v.clone()))
                .collect(),
            vec![(
                member.clone(),
                vec![
                    key_reference(installed, "person", "ada"),
                    key_reference(installed, "party", "acme"),
                ],
            )],
        )
        .unwrap();
        create
    };
    let relation = crud
        .insert_relation(&db, &two(&installed, "a"))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(relation.roles()[&member].len(), 2);
    // Two old players times two new ones: still one relation document set.
    let updated = crud
        .update_relation(&db, relation.iid(), &two(&installed, "b"))
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    assert_eq!(updated.roles()[&member].len(), 2);
    db.delete_database().await.unwrap();

    let Some(db) = live_database("tb_plan_rel_empty").await else {
        return;
    };
    db.execute_raw(
        "define attribute identifier, value string; \
         entity person, owns identifier @key, plays tagging:target; \
         relation tagging, relates target @card(0..2);",
        TxType::Schema,
    )
    .await
    .unwrap();
    db.execute_raw(
        r#"insert $p isa person, has identifier "ada";"#,
        TxType::Write,
    )
    .await
    .unwrap();
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("plan-execute-live-tagging.yaml").unwrap(),
        TAGGING_SCHEMA_YAML,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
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
    let crud = ProjectedCrudExecutor::new(&installed);
    let tagging = party_type(TypeKind::Relation, "tagging");
    let target = RoleId::new("tagging", "target").unwrap();
    let ada = ProjectedReference::try_new(
        &installed,
        party_type(TypeKind::Entity, "person"),
        None,
        vec![(
            person_field("identifier"),
            party_text(&installed, "identifier", "ada"),
        )],
    )
    .unwrap();
    let _tagged = crud
        .insert_relation(
            &db,
            &ProjectedCreate::try_new(
                &installed,
                tagging.clone(),
                vec![],
                vec![(target, vec![ada])],
            )
            .unwrap(),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    // A tagging with no player is a value; this executor's own write plan
    // still refuses it before sending, and one tagging stays.
    let empty = ProjectedCreate::try_new(&installed, tagging.clone(), vec![], vec![]).unwrap();
    let refused = crud.insert_relation(&db, &empty).await.unwrap_err();
    assert_eq!(refused.code().as_str(), "write_plan_invalid");
    assert_eq!(crud.count_relations(&db, &tagging).await.unwrap(), 1);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetch_documents_resolve_and_enforce_answer_limits_before_commit() {
    use type_bridge_orm::session::backend::BoundedAnswerLimits;
    let Some(db) = live_database("tb_fetch_documents").await else {
        return;
    };
    db.execute_raw(race::SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let plan = race::insert_doctor_fetch("alice");
    let mut tx = db.transaction(TransactionOptions::default());
    let pending = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    let answer = pending.get().unwrap();
    let PlanAnswer::Documents(documents) = answer.as_ref() else {
        panic!("{answer:?}");
    };
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0]["_type"], "doctor");
    assert_eq!(
        documents[0]["attributes"]["name"],
        serde_json::json!("alice")
    );
    let wire = answer.to_staged(&plan).unwrap();
    assert_eq!(PlanAnswer::from_staged(&wire, &plan).unwrap(), *answer);
    for (max_items, max_bytes, code) in [
        (
            0,
            4096,
            type_bridge_contract::error_code::ErrorCode::QUERY_REMOTE_LIMITS,
        ),
        (
            10,
            1,
            type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT,
        ),
    ] {
        let mut tx = db.transaction(TransactionOptions::default().with_answer_limits(
            BoundedAnswerLimits {
                max_items,
                max_bytes,
                ..Default::default()
            },
        ));
        tx.stage_plan(&race::touch_fetch()).unwrap();
        assert_eq!(tx.commit().await.unwrap_err().diagnostic().code(), code);
    }
    db.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deletion_snapshots_return_pre_images_and_rollback_with_the_stack() {
    use type_bridge_orm::session::backend::BoundedAnswerLimits;
    let Some(db) = live_database("tb_delete_snapshots").await else {
        return;
    };
    db.execute_raw(race::SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        "insert $d isa doctor, has name \"alice\", has on-call true;",
        TxType::Write,
    )
    .await
    .unwrap();
    let plan = race::delete_doctors_returning();
    let mut tight = db.transaction(TransactionOptions::default().with_answer_limits(
        BoundedAnswerLimits {
            max_items: 0,
            ..Default::default()
        },
    ));
    tight.stage_plan(&plan).unwrap();
    assert_eq!(
        tight
            .commit()
            .await
            .unwrap_err()
            .diagnostic()
            .code()
            .as_str(),
        type_bridge_contract::error_code::ErrorCode::QUERY_REMOTE_LIMITS.as_str()
    );
    let mut failed = db.transaction(TransactionOptions::default());
    let pending = failed.stage_plan(&plan).unwrap();
    failed
        .stage(StagedQuery::new(
            "match $d isa nonexistent_snapshot_type;",
            false,
        ))
        .unwrap();
    assert!(failed.commit().await.is_err());
    assert!(pending.get().is_err());
    assert_eq!(
        rows(
            &db.execute_raw("match $d isa doctor; select $d;", TxType::Read)
                .await
                .unwrap()
        ),
        1
    );
    let mut tx = db.transaction(TransactionOptions::default());
    let pending = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    let answer = pending.get().unwrap();
    let PlanAnswer::Documents(documents) = answer.as_ref() else {
        panic!("{answer:?}");
    };
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0]["_type"], "doctor");
    assert_eq!(documents[0]["attributes"]["name"], "alice");
    assert_eq!(documents[0]["attributes"]["on-call"], true);
    assert_eq!(
        rows(
            &db.execute_raw("match $d isa doctor; select $d;", TxType::Read)
                .await
                .unwrap()
        ),
        0
    );
    let empty = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        empty.get().unwrap().as_ref(),
        &PlanAnswer::Documents(vec![])
    );
    db.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deletion_snapshots_list_absent_players_and_respect_explicit_links() {
    let Some(db) = live_database("tb_delete_snapshot_roles").await else {
        return;
    };
    db.execute_raw(race::SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw("insert $i isa item, has item-id \"I1\", has stock 1; $p isa purchase, links (item: $i), has order-id \"O1\";", TxType::Write).await.unwrap();
    let mut required = db.transaction(TransactionOptions::default());
    let skipped = required
        .stage_plan(&race::delete_purchases_returning(true))
        .unwrap();
    required.commit().await.unwrap();
    assert_eq!(
        skipped.get().unwrap().as_ref(),
        &PlanAnswer::Documents(vec![])
    );
    assert_eq!(
        rows(
            &db.execute_raw("match $p isa purchase; select $p;", TxType::Read)
                .await
                .unwrap()
        ),
        1
    );
    let mut tx = db.transaction(TransactionOptions::default());
    let pending = tx
        .stage_plan(&race::delete_purchases_returning(false))
        .unwrap();
    tx.commit().await.unwrap();
    let answer = pending.get().unwrap();
    let PlanAnswer::Documents(documents) = answer.as_ref() else {
        panic!("{answer:?}");
    };
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0]["_type"], "purchase");
    assert_eq!(documents[0]["attributes"]["order-id"], "O1");
    assert_eq!(documents[0]["_role_0_players"], serde_json::json!([]));
    assert_eq!(documents[0]["_role_1_players"][0]["_type"], "item");
    assert_eq!(
        documents[0]["_role_1_players"][0]["attributes"]["item-id"],
        "I1"
    );
    assert_eq!(
        rows(
            &db.execute_raw("match $p isa purchase; select $p;", TxType::Read)
                .await
                .unwrap()
        ),
        0
    );
    assert_eq!(
        rows(
            &db.execute_raw("match $i isa item; select $i;", TxType::Read)
                .await
                .unwrap()
        ),
        1
    );
    db.delete_database().await.unwrap();
}

const NATIVE_BATCH_YAML: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  tag: { value: string }
  score: { value: integer }
entities:
  person:
    owns:
      identifier: { key: true }
      tag: { card: { min: 0 } }
      score: { card: { min: 0 } }
relations:
  pair:
    owns:
      identifier: { key: true }
    relates:
      left: { card: { min: 0, max: 4 } }
      right: { card: { min: 0, max: 4 } }
plays:
  person:
    pair: [left, right]
"#;

fn native_batch_projection() -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("native-batch.yaml").unwrap(),
        NATIVE_BATCH_YAML,
    )])
    .unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
    let resolved = resolve(&declared, &profile).unwrap();
    InstalledRuntimeProjection::try_new(
        project(
            &resolved,
            BindingTarget::Python,
            &ProjectionConfig::python(),
            &[ProjectionHandler::python_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_batches_keep_key_identity_replace_players_and_collect_without_cartesian_rows() {
    use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
    use type_bridge_contract::query_plan::{
        DocumentScalar, Expr, Pattern, PlanSpec, QueryPlan, Stage, ThingDocument,
    };
    use type_bridge_contract::query_plan::{QueryOutput, QueryPattern};
    use type_bridge_orm::{
        ProjectedBatch, ProjectedBatchExecutor, ProjectedBatchOperation as Op,
        ProjectedBatchResult, ProjectedBatchRow as Row, ProjectedThing,
    };
    let Some(db) = live_database("native_batches").await else {
        return;
    };
    db.execute_raw("define attribute identifier, value string; attribute tag, value string; attribute score, value integer; entity person, owns identifier @key, owns tag @card(0..), owns score @card(0..), plays pair:left, plays pair:right; relation pair, owns identifier @key, relates left @card(0..4), relates right @card(0..4);", TxType::Schema).await.unwrap();
    let installed = native_batch_projection();
    assert_schema_less_typed_read_refuses(&db, &installed).await;
    let executor = ProjectedBatchExecutor::new(&installed);
    let person = party_type(TypeKind::Entity, "person");
    let pair = party_type(TypeKind::Relation, "pair");
    let id_field = |owner: &TypeId| {
        OwnsFactId::new(
            owner.clone(),
            type_bridge_contract::id::AttributeId::new("identifier").unwrap(),
        )
        .unwrap()
    };
    let create_person = |key: &str| {
        ProjectedCreate::try_new(
            &installed,
            person.clone(),
            vec![(
                id_field(&person),
                vec![party_text(&installed, "identifier", key)],
            )],
            vec![],
        )
        .unwrap()
    };
    let batch = |model: &TypeId, operation, rows| {
        ProjectedBatch::try_new(&installed, model.clone(), operation, rows).unwrap()
    };
    let things = |result| {
        let ProjectedBatchResult::Things(things) = result else {
            panic!("expected things")
        };
        assert_eq!(
            things.input_indexes(),
            (0..things.count()).collect::<Vec<_>>()
        );
        things.into_items()
    };
    let people = things(
        executor
            .execute(
                &db,
                &batch(
                    &person,
                    Op::Insert,
                    (0..6)
                        .map(|index| Row::Create(create_person(&format!("p{index}"))))
                        .collect(),
                ),
                type_bridge_orm::ProjectedBatchInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                ),
            )
            .await
            .unwrap(),
    );
    assert_eq!(people.len(), 6);
    let create_pair = |key: &str, left: &[usize], right: &[usize]| {
        ProjectedCreate::try_new(
            &installed,
            pair.clone(),
            vec![(
                id_field(&pair),
                vec![party_text(&installed, "identifier", key)],
            )],
            [("left", left), ("right", right)]
                .into_iter()
                .map(|(name, indices)| {
                    (
                        RoleId::new("pair", name).unwrap(),
                        indices
                            .iter()
                            .map(|index| people[*index].try_to_reference(&installed).unwrap())
                            .collect(),
                    )
                })
                .collect(),
        )
        .unwrap()
    };
    let pairs = things(
        executor
            .execute(
                &db,
                &batch(
                    &pair,
                    Op::Insert,
                    vec![
                        Row::Create(create_pair("A", &[0, 1, 2], &[3, 4, 5])),
                        Row::Create(create_pair("empty", &[0], &[])),
                    ],
                ),
                type_bridge_orm::ProjectedBatchInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                ),
            )
            .await
            .unwrap(),
    );
    assert_eq!(pairs.len(), 2);
    let old_iid = pairs[0].iid().to_owned();
    let left = RoleId::new("pair", "left").unwrap();
    let right = RoleId::new("pair", "right").unwrap();
    assert_eq!(pairs[0].roles()[&left].len(), 3);
    assert_eq!(pairs[0].roles()[&right].len(), 3);
    assert!(pairs[1].roles().get(&right).is_none_or(Vec::is_empty));
    // The same terminal shape used by the batch emits one root and charges six player documents.
    let root = BindingId::new(0).unwrap();
    let ordinal = BindingId::new(1).unwrap();
    let mut document = ThingDocument::new(root, vec![left.clone(), right.clone()]);
    document.scalars.push(DocumentScalar {
        key: QueryVariable::new("ordinal").unwrap(),
        binding: ordinal,
    });
    let declared = normalize_documents(
        &SchemaDocumentSet::parse([(
            DocumentId::new("native-batch.yaml").unwrap(),
            NATIVE_BATCH_YAML,
        )])
        .unwrap(),
    )
    .unwrap();
    let plan = QueryPlan::new(
        PlanSpec {
            bindings: vec![
                AssertionBinding::new(root, QueryVariable::new("pair").unwrap()),
                AssertionBinding::new(ordinal, QueryVariable::new("ordinal").unwrap()),
            ],
            inputs: vec![],
            given_rows: None,
            operation: Operation::Rows,
            pipeline: vec![
                Stage::Match {
                    patterns: vec![
                        QueryPattern::Isa {
                            binding: root,
                            type_id: pair.clone(),
                            include_subtypes: false,
                        }
                        .into(),
                        Pattern::Iid {
                            binding: root,
                            iid: old_iid.clone(),
                        },
                        Pattern::Let {
                            binding: ordinal,
                            expr: Expr::Operand(
                                type_bridge_contract::query_plan::QueryOperand::Literal {
                                    value: CanonicalValue::Long(0),
                                },
                            ),
                        },
                    ],
                },
                Stage::Fetch(document),
            ],
            output: QueryOutput::Rows { columns: vec![] },
            managed_semantics:
                type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint::compute(
                    SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                    b"batch-live",
                )
                .unwrap(),
            functions: vec![],
        },
        &declared,
    )
    .unwrap();
    let mut tx = db.transaction(TransactionOptions::default());
    let pending = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    let answer = pending.get().unwrap();
    let PlanAnswer::Documents(documents) = answer.as_ref() else {
        panic!("documents")
    };
    assert_eq!(documents.len(), 1);
    let wire = answer.to_staged(&plan).unwrap();
    assert_eq!(wire.item_count(), 7);
    assert_eq!(wire.resource_counts(), [7, 7, 13, 6]);
    println!("collected role items: 7 (1 root + 6 players); Cartesian triples: 9 root documents");
    let mut tight = db.transaction(TransactionOptions::default().with_answer_limits(
        type_bridge_orm::session::backend::BoundedAnswerLimits {
            max_items: 6,
            ..Default::default()
        },
    ));
    tight.stage_plan(&plan).unwrap();
    assert_eq!(
        tight
            .commit()
            .await
            .unwrap_err()
            .diagnostic()
            .code()
            .as_str(),
        type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT.as_str()
    );
    let put = things(
        executor
            .execute(
                &db,
                &batch(
                    &pair,
                    Op::Put,
                    vec![
                        Row::Create(create_pair("A", &[5], &[0])),
                        Row::Create(create_pair("new", &[1], &[2])),
                    ],
                ),
                type_bridge_orm::ProjectedBatchInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                ),
            )
            .await
            .unwrap(),
    );
    assert_eq!(put[0].iid(), old_iid);
    assert_eq!(put[0].roles()[&left].len(), 1);
    assert_eq!(put[0].roles()[&left][0].iid(), people[5].iid());
    assert_eq!(put[0].roles()[&right][0].iid(), people[0].iid());
    assert_eq!(put[1].roles()[&left][0].iid(), people[1].iid());
    // Clearing two multi-valued fields must keep one root between deletes and preserve immutable key ownership.
    let mut replacement = vec![(
        id_field(&person),
        vec![party_text(&installed, "identifier", "p0")],
    )];
    for (attribute, values) in [
        ("tag", vec!["a", "b", "c"]),
        ("score", vec!["1", "2", "3", "4"]),
    ] {
        let values = values
            .into_iter()
            .map(|value| {
                if attribute == "tag" {
                    party_text(&installed, attribute, value)
                } else {
                    ProjectedAttributeValue::try_new(
                        &installed,
                        party_type(TypeKind::Attribute, attribute),
                        CanonicalValue::Long(value.parse().unwrap()),
                    )
                    .unwrap()
                }
            })
            .collect();
        replacement.push((
            OwnsFactId::new(
                person.clone(),
                type_bridge_contract::id::AttributeId::new(attribute).unwrap(),
            )
            .unwrap(),
            values,
        ));
    }
    let target = people[0].iid().to_owned();
    let update = |create| {
        batch(
            &person,
            Op::Update,
            vec![Row::Update {
                iid: target.clone(),
                replacement: create,
            }],
        )
    };
    let changed = things(
        executor
            .execute(
                &db,
                &update(
                    ProjectedCreate::try_new(&installed, person.clone(), replacement, vec![])
                        .unwrap(),
                ),
                type_bridge_orm::ProjectedBatchInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                ),
            )
            .await
            .unwrap(),
    );
    assert_eq!(changed[0].iid(), target);
    let cleared: Vec<ProjectedThing> = things(
        executor
            .execute(
                &db,
                &update(create_person("p0")),
                type_bridge_orm::ProjectedBatchInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                ),
            )
            .await
            .unwrap(),
    );
    assert_eq!(cleared[0].fields().len(), 3);
    for attribute in ["tag", "score"] {
        let field = OwnsFactId::new(
            person.clone(),
            type_bridge_contract::id::AttributeId::new(attribute).unwrap(),
        )
        .unwrap();
        assert!(
            cleared[0].fields()[&field].is_empty(),
            "cleared {attribute}"
        );
    }
    assert_eq!(rows(&db.execute_raw("match $p isa person, has identifier \"p0\"; { $p has tag $v; } or { $p has score $v; }; select $p;", TxType::Read).await.unwrap()), 0);
    assert_schema_less_typed_read_refuses(&db, &installed).await;
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

async fn assert_schema_less_typed_read_refuses(
    db: &Database,
    installed: &InstalledRuntimeProjection,
) {
    use std::sync::Arc;
    use type_bridge_orm::match_request::SessionHandle;
    let registry = Arc::new(installed.match_registry().unwrap());
    let session = SessionHandle::new(Arc::clone(&registry));
    let person = session.exact("person").unwrap();
    let query = session
        .query(session.positional([person.one()]).unwrap())
        .unwrap();
    let request = query.validate_count_by(&person).unwrap();
    let type_bridge_orm::OrmError::Match(error) =
        db.execute_match(&registry, &request).await.unwrap_err()
    else {
        panic!("expected typed refusal")
    };
    assert_eq!(error.code().as_str(), "schema_authority_required");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playerless_relations_do_not_survive_commit() {
    let Some(db) = live_database("playerless").await else {
        return;
    };
    db.execute_raw(
        "define relation optional-pair, relates left @card(0..), relates right @card(0..);",
        TxType::Schema,
    )
    .await
    .unwrap();
    let inserted = db
        .execute_raw("insert $r isa optional-pair;", TxType::Write)
        .await;
    let persisted = rows(
        &db.execute_raw("match $r isa optional-pair; select $r;", TxType::Read)
            .await
            .unwrap(),
    );
    assert_eq!(
        persisted, 0,
        "native playerless creation requires a capability if this profile can persist it"
    );
    println!(
        "playerless relation: insert_refused={}, persisted_after_commit={persisted}",
        inserted.is_err()
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn negated_given_role_iid_preserves_the_provider_connection() {
    let Some(db) = live_database("negated_given_iid").await else {
        return;
    };
    db.execute_raw(race::SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(r#"insert $i isa item, has item-id "I1"; $a isa account, has account-id "A1"; $p isa purchase, links (buyer: $a, item: $i), has order-id "O1";"#, TxType::Write).await.unwrap();
    let QueryResult::Documents(accounts) = db
        .execute_raw(
            r#"match $a isa account; fetch {"iid":iid($a)};"#,
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("account identity");
    };
    let iid = accounts[0]["iid"].as_str().unwrap();
    let mut tx = db.transaction(TransactionOptions::default());
    for (negative, optional, expected) in [(false, false, 1), (false, true, 1), (true, false, 0)] {
        let staged = tx.stage_plan(&race::scoped_given_iid(iid, negative, optional));
        if negative
            && !type_bridge_contract::query_plan::supports_negated_given_iid(
                db.server_version()
                    .as_ref()
                    .and_then(type_bridge_core_lib::version::semantic_profile_id),
            )
        {
            let Err(type_bridge_orm::session::staged::PendingError::InvalidPlan(diagnostic)) =
                staged
            else {
                panic!("unsupported negated given IID must refuse before dispatch");
            };
            assert_eq!(
                diagnostic.code().as_str(),
                "query_plan_negated_given_iid_unsupported"
            );
            continue;
        }
        let pending = staged.unwrap();
        tx.commit().await.unwrap();
        assert!(
            matches!(&*pending.get().unwrap(), PlanAnswer::Rows(rows) if rows.len() == expected)
        );
    }
    if type_bridge_contract::query_plan::supports_negated_given_iid(
        db.server_version()
            .as_ref()
            .and_then(type_bridge_core_lib::version::semantic_profile_id),
    ) {
        use type_bridge_contract::query_plan::InputRow;
        use type_bridge_contract::value::{CanonicalString, CanonicalValue};
        let upper = format!("0x{}", iid.strip_prefix("0x").unwrap().to_ascii_uppercase());
        assert_ne!(upper, iid);
        for value in [
            None,
            Some(CanonicalValue::String(CanonicalString::new(upper).unwrap())),
        ] {
            let plan = race::scoped_given_iid_input(iid, true, false, true)
                .with_given_rows(vec![InputRow::new(vec![value])], &race::schema())
                .unwrap();
            let pending = tx.stage_plan(&plan).unwrap();
            tx.commit().await.unwrap();
            assert!(matches!(&*pending.get().unwrap(), PlanAnswer::Rows(rows) if rows.len() == 1));
        }
    }
    assert_eq!(
        rows(
            &db.execute_raw("match $p isa purchase; select $p;", TxType::Read)
                .await
                .unwrap()
        ),
        1
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[derive(Debug)]
struct HandwrittenParty {
    iid: Option<String>,
    concrete: String,
    identifier: String,
}
impl type_bridge_orm::_entity::TypeBridgeEntity for HandwrittenParty {
    const TYPE_NAME: &'static str = "party";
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
    fn from_document(
        document: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self, type_bridge_orm::OrmError> {
        Ok(Self {
            iid: None,
            concrete: document["_type"].as_str().unwrap().to_owned(),
            identifier: document["identifier"].as_str().unwrap().to_owned(),
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handwritten_returning_delete_dispatches_exact_subtypes_and_preserves_relation_players() {
    use std::sync::Arc;
    use type_bridge_orm::_manager::{EntityManager, RelationManager};
    let Some(db) = live_database("handwritten_returning").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let installed = party_projection_with_authority();
    let registry = Arc::new(installed.match_registry().unwrap());
    let crud = ProjectedCrudExecutor::new(&installed);
    let mut parties = Vec::new();
    for (name, key) in [("person", "p"), ("company", "c")] {
        let kind = party_type(TypeKind::Entity, name);
        let create = ProjectedCreate::try_new(
            &installed,
            kind.clone(),
            vec![(
                OwnsFactId::new(
                    kind,
                    type_bridge_contract::id::AttributeId::new("identifier").unwrap(),
                )
                .unwrap(),
                vec![party_text(&installed, "identifier", key)],
            )],
            vec![],
        )
        .unwrap();
        parties.push(
            crud.insert_entity(&db, &create)
                .await
                .unwrap()
                .into_items()
                .pop()
                .expect("one written root"),
        );
    }
    let relation = crud
        .insert_relation(
            &db,
            &membership(
                &installed,
                parties[0].try_to_reference(&installed).unwrap(),
                "preimage",
            ),
        )
        .await
        .unwrap()
        .into_items()
        .pop()
        .expect("one written root");
    #[derive(Debug)]
    struct MembershipSnapshot {
        iid: Option<String>,
        players: Vec<String>,
    }
    impl type_bridge_orm::_relation::TypeBridgeRelation for MembershipSnapshot {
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
        fn from_document(
            document: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<Self, type_bridge_orm::OrmError> {
            Ok(Self {
                iid: None,
                players: document["role_players"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|player| player["player_iid"].as_str().unwrap().to_owned())
                    .collect(),
            })
        }
    }
    let exact = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    for (ids, code) in [
        (
            vec![
                parties[0].iid().into(),
                parties[0].iid().into(),
                "invalid".into(),
            ],
            "duplicate_batch_target",
        ),
        (
            vec![
                "invalid".into(),
                parties[0].iid().into(),
                parties[0].iid().into(),
            ],
            "query_plan_invalid_iid",
        ),
    ] {
        let type_bridge_orm::OrmError::Match(error) = exact
            .delete_many_by_iid_exact_returning(&ids)
            .await
            .unwrap_err()
        else {
            panic!("expected deletion argument error");
        };
        assert_eq!(error.code().as_str(), code);
    }
    // A relation and an entity of another concrete type both survive. The
    // typed managers below subsequently verify their complete snapshots.
    assert!(
        exact
            .delete_many_by_iid_exact_returning(&[relation.iid().into(), parties[1].iid().into(),])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        exact
            .delete_many_by_iid_exact_returning(&["0xAB".into(), "0xCD".into()])
            .await
            .unwrap()
            .is_empty()
    );
    let relations =
        RelationManager::<MembershipSnapshot>::from_registry(&db, Arc::clone(&registry)).unwrap();
    let snapshots = relations
        .delete_many_returning(&[MembershipSnapshot {
            iid: Some(relation.iid().into()),
            players: vec![],
        }])
        .await
        .unwrap();
    assert_eq!(snapshots[0].iid.as_deref(), Some(relation.iid()));
    assert_eq!(snapshots[0].players, [parties[0].iid()]);
    assert!(
        exact
            .delete_many_by_iid_exact_returning(&[relation.iid().into(), "0x10".into()])
            .await
            .unwrap()
            .is_empty()
    );
    let manager = EntityManager::<HandwrittenParty>::from_registry(&db, registry).unwrap();
    let input = parties
        .iter()
        .map(|party| HandwrittenParty {
            iid: Some(party.iid().into()),
            concrete: String::new(),
            identifier: String::new(),
        })
        .collect::<Vec<_>>();
    let deleted = manager.delete_many_returning(&input).await.unwrap();
    assert_eq!(
        deleted
            .iter()
            .map(|party| party.concrete.as_str())
            .collect::<Vec<_>>(),
        ["person", "company"]
    );
    assert_eq!(
        deleted
            .iter()
            .map(|party| party.identifier.as_str())
            .collect::<Vec<_>>(),
        ["p", "c"]
    );
    assert_eq!(
        rows(
            &db.execute_raw("match $p isa party; select $p;", TxType::Read)
                .await
                .unwrap()
        ),
        0
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test]
async fn native_batches_preserve_integer_keys_and_model_ownership_constraints() {
    use type_bridge_contract::id::AttributeId;
    use type_bridge_orm::session::backend::AnswerCancellation;
    use type_bridge_orm::{
        ProjectedBatch, ProjectedBatchExecutor, ProjectedBatchInvocationControl,
        ProjectedBatchOperation, ProjectedBatchResult, ProjectedBatchRow,
        QueryExecutionResourceLimits,
    };
    let Some(db) = live_database("integer_key_batch").await else {
        return;
    };
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("models.yaml").unwrap(),
        include_str!("../../../../tests/contracts/sdk_conformance/models/schema.yaml"),
    )])
    .unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
    let resolved = resolve(&declared, &profile).unwrap();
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
    let context = type_bridge_schema::ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new("integer-key-batch").unwrap(),
        profile,
        type_bridge_schema::schema_authority_capability_vocabulary(),
    );
    let authority = type_bridge_schema::build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &context,
    )
    .unwrap();
    let installed = installed.with_schema_authority(&authority);
    db.execute_raw(
        include_str!("../../../../tests/contracts/sdk_conformance/models/provider.tql"),
        TxType::Schema,
    )
    .await
    .unwrap();
    let create = |model: &TypeId, fields: Vec<(&str, CanonicalValue)>| {
        ProjectedCreate::try_new(
            &installed,
            model.clone(),
            fields
                .into_iter()
                .map(|(label, value)| {
                    (
                        OwnsFactId::new(model.clone(), AttributeId::new(label).unwrap()).unwrap(),
                        vec![
                            ProjectedAttributeValue::try_new(
                                &installed,
                                party_type(TypeKind::Attribute, label),
                                value,
                            )
                            .unwrap(),
                        ],
                    )
                })
                .collect(),
            vec![],
        )
        .unwrap()
    };
    let batch = |model: &TypeId, operation, rows| {
        ProjectedBatch::try_new(&installed, model.clone(), operation, rows).unwrap()
    };
    let control = || {
        ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        )
    };
    let things = |result| {
        let ProjectedBatchResult::Things(things) = result else {
            panic!("model batch result");
        };
        assert_eq!(
            things.input_indexes(),
            (0..things.count()).collect::<Vec<_>>()
        );
        things.into_items()
    };
    let text = |value: &str| CanonicalValue::String(CanonicalString::new(value).unwrap());
    let executor = ProjectedBatchExecutor::new(&installed);
    let robot = party_type(TypeKind::Entity, "robot");
    let input = create(
        &robot,
        vec![
            ("robot_id", CanonicalValue::Long(100)),
            ("val_constrained", CanonicalValue::Long(10)),
        ],
    );
    let inserted = things(
        executor
            .execute(
                &db,
                &batch(
                    &robot,
                    ProjectedBatchOperation::Insert,
                    vec![ProjectedBatchRow::Create(input)],
                ),
                control(),
            )
            .await
            .unwrap(),
    );
    assert_eq!(inserted.len(), 1);
    let iid = inserted[0].iid().to_owned();
    let replacement = create(
        &robot,
        vec![
            ("robot_id", CanonicalValue::Long(100)),
            ("val_constrained", CanonicalValue::Long(11)),
            ("nickname", text("Ada")),
        ],
    );
    let updated = things(
        executor
            .execute(
                &db,
                &batch(
                    &robot,
                    ProjectedBatchOperation::Update,
                    vec![ProjectedBatchRow::Update {
                        iid: iid.clone(),
                        replacement,
                    }],
                ),
                control(),
            )
            .await
            .unwrap(),
    );
    assert_eq!(updated[0].iid(), iid);
    assert_eq!(texts(&updated[0], "nickname"), ["Ada"]);
    let replacement = create(
        &robot,
        vec![
            ("robot_id", CanonicalValue::Long(100)),
            ("val_constrained", CanonicalValue::Long(12)),
        ],
    );
    let replaced = things(
        executor
            .execute(
                &db,
                &batch(
                    &robot,
                    ProjectedBatchOperation::Put,
                    vec![ProjectedBatchRow::Create(replacement)],
                ),
                control(),
            )
            .await
            .unwrap(),
    );
    assert_eq!(replaced[0].iid(), iid);
    assert!(texts(&replaced[0], "nickname").is_empty());
    assert_eq!(
        ProjectedCrudExecutor::new(&installed)
            .count_entities(&db, &robot)
            .await
            .unwrap(),
        1
    );

    let employee = party_type(TypeKind::Entity, "employee");
    let input = create(
        &employee,
        vec![
            ("identifier", text("native-employee")),
            ("party_name", text("Native")),
            ("rank", CanonicalValue::Long(1)),
        ],
    );
    let inserted = things(
        executor
            .execute(
                &db,
                &batch(
                    &employee,
                    ProjectedBatchOperation::Put,
                    vec![ProjectedBatchRow::Create(input)],
                ),
                control(),
            )
            .await
            .unwrap(),
    );
    let iid = inserted[0].iid().to_owned();
    let replacement = create(
        &employee,
        vec![
            ("identifier", text("native-employee")),
            ("party_name", text("Replaced")),
            ("rank", CanonicalValue::Long(2)),
        ],
    );
    let replaced = things(
        executor
            .execute(
                &db,
                &batch(
                    &employee,
                    ProjectedBatchOperation::Put,
                    vec![ProjectedBatchRow::Create(replacement)],
                ),
                control(),
            )
            .await
            .unwrap(),
    );
    assert_eq!(replaced[0].iid(), iid);
    assert_eq!(texts(&replaced[0], "party_name"), ["Replaced"]);
    assert_eq!(
        ProjectedCrudExecutor::new(&installed)
            .count_entities(&db, &employee)
            .await
            .unwrap(),
        1
    );
    db.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_relation_updates_follow_typeql_player_and_root_matching() {
    use std::sync::Arc;
    use type_bridge_orm::_dynamic::DynamicRolePlayerInput;
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};
    use type_bridge_orm::AttributeValue;
    let Some(db) = live_database("missing_update_players").await else {
        return;
    };
    db.execute_raw(
        &PARTY_SCHEMA_TYPEQL
            .replace(
                "owns note @card(0..1)",
                "owns identifier @key, owns note @card(0..1)",
            )
            .replace(
                "entity person sub party;",
                "entity person sub party, owns note @card(0..1);",
            ),
        TxType::Schema,
    )
    .await
    .unwrap();
    let installed = party_projection_for_schema(
        &PARTY_SCHEMA_YAML
            .replace(
                "      note: { card: { min: 0, max: 1 } }",
                "      identifier: { key: true }\n      note: { card: { min: 0, max: 1 } }",
            )
            .replace(
                "  person:\n    sub: party",
                "  person:\n    sub: party\n    owns:\n      note: { card: { min: 0, max: 1 } }",
            ),
    );
    let registry = Arc::new(installed.match_registry().unwrap());
    let people = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    let person = people
        .insert(&vec![
            (
                "identifier".into(),
                AttributeValue::String("existing".into()),
            ),
            ("note".into(), AttributeValue::String("shared".into())),
        ])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    people
        .insert(&vec![
            ("identifier".into(), AttributeValue::String("other".into())),
            ("note".into(), AttributeValue::String("shared".into())),
        ])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let relations = DynamicRelationManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.relation("membership").unwrap(),
    );
    let valid = DynamicRolePlayerInput {
        role_name: "member".into(),
        player_type_name: "person".into(),
        iid: Some(person),
        key: None,
    };
    let note = |value: &str| vec![("note".into(), AttributeValue::String(value.into()))];
    let mut initial = note("before");
    initial.push((
        "identifier".into(),
        AttributeValue::String("relation".into()),
    ));
    let iid = relations
        .insert(&initial, std::slice::from_ref(&valid))
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let missing_iid = DynamicRolePlayerInput {
        iid: Some("0x00".into()),
        ..valid.clone()
    };
    let missing_key = DynamicRolePlayerInput {
        iid: None,
        key: Some(("identifier".into(), AttributeValue::String("absent".into()))),
        ..valid.clone()
    };
    // Each result counts the rows of its TypeQL statement. Both updates
    // answer one document per matching person, even for the same relation
    // IID. The keyed put answers the one relation with both players.
    // Verify the stored state independently after each write.
    macro_rules! check {
        ($label:expr, $call:expr, $count:expr, $players:expr, $note:expr) => {{
            let written = $call.await.unwrap();
            assert_eq!(written.count(), $count, "{} count", $label);
            assert_eq!(
                written.item().is_some(),
                $count == 1,
                "{} single result",
                $label
            );
            let row = relations.get_by_iid_exact(&iid).await.unwrap();
            assert_eq!(row.len(), 1, "{} rows", $label);
            assert_eq!(row[0].role_players.len(), $players, "{} players", $label);
            for result in written.items() {
                assert_eq!(result.iid.as_deref(), Some(iid.as_str()), "{} IID", $label);
                assert!(
                    result.attributes.contains(&note($note)[0]),
                    "{} result note",
                    $label
                );
                assert_eq!(
                    result.role_players.len(),
                    $players,
                    "{} returned players",
                    $label
                );
                for player in &row[0].role_players {
                    assert!(
                        result.role_players.contains(player),
                        "{} missing player",
                        $label
                    );
                }
            }
            assert!(
                row[0].attributes.contains(&note($note)[0]),
                "{} note: {:?}",
                $label,
                row[0].attributes
            );
        }};
    }
    for player in [missing_iid, missing_key] {
        let player = std::slice::from_ref(&player);
        check!(
            "missing update",
            relations.update(Some(&iid), &note("after"), player),
            0,
            1,
            "before"
        );
        check!(
            "missing update_exact",
            relations.update_exact(&iid, &note("after"), player),
            0,
            1,
            "before"
        );
        check!(
            "missing players-only update",
            relations.update(Some(&iid), &vec![], player),
            0,
            1,
            "before"
        );
        check!(
            "missing put_exact",
            relations.put_exact(&initial, player),
            0,
            1,
            "before"
        );
    }
    let ambiguous = vec![DynamicRolePlayerInput {
        iid: None,
        key: Some(("note".into(), AttributeValue::String("shared".into()))),
        ..valid.clone()
    }];
    let alias = vec![
        valid.clone(),
        DynamicRolePlayerInput {
            iid: None,
            key: Some((
                "identifier".into(),
                AttributeValue::String("existing".into()),
            )),
            ..valid.clone()
        },
    ];
    check!(
        "ambiguous update",
        relations.update(Some(&iid), &note("after"), &ambiguous),
        2,
        1,
        "after"
    );
    check!(
        "ambiguous update_exact",
        relations.update_exact(&iid, &note("after"), &ambiguous),
        2,
        2,
        "after"
    );
    check!(
        "ambiguous put_exact",
        relations.put_exact(&initial, &ambiguous),
        1,
        2,
        "before"
    );
    check!(
        "alias update",
        relations.update(Some(&iid), &note("after"), &alias),
        1,
        2,
        "after"
    );
    check!(
        "alias update_exact",
        relations.update_exact(&iid, &note("after"), &alias),
        1,
        1,
        "after"
    );
    check!(
        "alias put_exact",
        relations.put_exact(&initial, &alias),
        1,
        1,
        "before"
    );
    let valid_player = std::slice::from_ref(&valid);
    for attributes in [note("after"), vec![]] {
        check!(
            "missing root update",
            relations.update(Some("0x00"), &attributes, valid_player),
            0,
            1,
            "before"
        );
    }
    check!(
        "players-only update",
        relations.update(Some(&iid), &vec![], valid_player),
        1,
        1,
        "before"
    );
    check!(
        "missing root update_exact",
        relations.update_exact("0x00", &note("after"), valid_player),
        0,
        1,
        "before"
    );
    let row = relations.get_by_iid_exact(&iid).await.unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].role_players.len(), 1);
    assert_eq!(
        row[0].role_players[0].player_iid.as_deref(),
        valid.iid.as_deref()
    );
    assert!(row[0].attributes.contains(&note("before")[0]));
    assert!(row[0].attributes.contains(&(
        "identifier".into(),
        AttributeValue::String("relation".into())
    )));
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_bulk_insert_splits_six_megabytes_and_rolls_back_later_chunk_failure() {
    use std::sync::Arc;
    use type_bridge_orm::_manager::DynamicEntityManager;
    use type_bridge_orm::AttributeValue;
    let Some(db) = live_database("large_manager_insert").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let installed = party_projection_with_authority();
    let registry = Arc::new(installed.match_registry().unwrap());
    let people = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    let items = (0..200)
        .map(|index| {
            vec![(
                "identifier".into(),
                AttributeValue::String(format!("{index:04}{}", "x".repeat(30_000))),
            )]
        })
        .collect::<Vec<_>>();
    let mut duplicates = items.clone();
    duplicates[199] = duplicates[0].clone();
    assert!(people.insert_many(&duplicates).await.is_err());
    assert_eq!(
        people.count().await.unwrap(),
        0,
        "a later failed chunk must roll back earlier writes"
    );
    let ids = people.insert_many(&items).await.unwrap();
    assert_eq!(ids.len(), 200);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        200
    );
    assert_eq!(people.count().await.unwrap(), 200);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_relation_update_emits_one_root_after_two_values_and_three_players() {
    use std::sync::Arc;
    use type_bridge_orm::_dynamic::DynamicRolePlayerInput;
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};
    use type_bridge_orm::{AttributeValue, QueryExecutionResourceLimits};
    let Some(db) = live_database("update_root_cardinality").await else {
        return;
    };
    db.execute_raw(
        &PARTY_SCHEMA_TYPEQL
            .replace("relates member @card(1..2)", "relates member @card(1..3)")
            .replace("owns note @card(0..1)", "owns note @card(0..2)"),
        TxType::Schema,
    )
    .await
    .unwrap();
    let yaml = PARTY_SCHEMA_YAML
        .replace(
            "member: { card: { min: 1, max: 2 } }",
            "member: { card: { min: 1, max: 3 } }",
        )
        .replace(
            "note: { card: { min: 0, max: 1 } }",
            "note: { card: { min: 0, max: 2 } }",
        );
    let installed = party_projection_for_schema(&yaml);
    let registry = Arc::new(installed.match_registry().unwrap());
    let people = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    let mut players = Vec::new();
    for index in 0..3 {
        let iid = people
            .insert(&vec![(
                "identifier".into(),
                AttributeValue::String(index.to_string()),
            )])
            .await
            .unwrap()
            .item()
            .expect("one inserted root")
            .iid
            .clone()
            .unwrap();
        players.push(DynamicRolePlayerInput {
            role_name: "member".into(),
            player_type_name: "person".into(),
            iid: Some(iid),
            key: None,
        });
    }
    let relations = DynamicRelationManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.relation("membership").unwrap(),
    );
    let notes = |a: &str, b: &str| {
        vec![
            ("note".into(), AttributeValue::String(a.into())),
            ("note".into(), AttributeValue::String(b.into())),
        ]
    };
    let iid = relations
        .insert(&notes("old1", "old2"), &players)
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let tx = db
        .transaction_context_with_answer_limits(
            TxType::Write,
            // The hydrated answer is 1 relation + 3 players; a 2 x 3 cross
            // product of values and players would exceed this limit.
            QueryExecutionResourceLimits {
                items: 4,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let manager = DynamicRelationManager::with_registry_transaction(
        tx.clone(),
        Arc::clone(&registry),
        registry.relation("membership").unwrap(),
    );
    let updated = manager
        .update_exact(&iid, &notes("new1", "new2"), &players)
        .await
        .unwrap();
    assert_eq!(updated.count(), 1);
    tx.commit_sdk().await.unwrap();
    let rows = db
        .execute_raw(
            &format!("match $r iid {iid}, has note $n; select $r, $n;"),
            TxType::Read,
        )
        .await
        .unwrap();
    assert_eq!(self::rows(&rows), 2);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_relation_update_without_iid_keeps_multiple_root_semantics() {
    use std::sync::Arc;
    use type_bridge_orm::_dynamic::DynamicRolePlayerInput;
    use type_bridge_orm::_manager::{DynamicEntityManager, DynamicRelationManager};
    use type_bridge_orm::AttributeValue;
    let Some(db) = live_database("multi_root_update").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let installed = party_projection_with_authority();
    let registry = Arc::new(installed.match_registry().unwrap());
    let people = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    let iid = people
        .insert(&vec![(
            "identifier".into(),
            AttributeValue::String("shared".into()),
        )])
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let player = DynamicRolePlayerInput {
        role_name: "member".into(),
        player_type_name: "person".into(),
        iid: Some(iid),
        key: None,
    };
    let relations = DynamicRelationManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.relation("membership").unwrap(),
    );
    let note = |value: &str| vec![("note".into(), AttributeValue::String(value.into()))];
    let first = relations
        .insert(&note("first"), std::slice::from_ref(&player))
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    let second = relations
        .insert(&note("second"), std::slice::from_ref(&player))
        .await
        .unwrap()
        .item()
        .expect("one inserted root")
        .iid
        .clone()
        .unwrap();
    relations
        .update(None, &note("updated"), &[player])
        .await
        .unwrap();
    for iid in [first, second] {
        let rows = relations.get_by_iid_exact(&iid).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].attributes, note("updated"));
    }
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test]
async fn native_control_authority_reads_the_frozen_schema_in_one_transaction() {
    let Some(db) = live_database("control_plans").await else {
        return;
    };
    db.execute_raw(
        type_bridge_schema_compat::MANAGED_FENCE_SCHEMA_TYPEQL,
        TxType::Schema,
    )
    .await
    .unwrap();
    db.execute_raw(
        "insert $control isa typebridge-internal-migration-control, has typebridge-internal-control-scope \"native-control\", has typebridge-internal-lease-fence \"1\", has typebridge-internal-lease-state \"free\";",
        TxType::Write,
    ).await.unwrap();
    let mut tx = db.read_transaction().await.unwrap();
    type_bridge_orm::plan_authority::verify_managed_query_control_scope(
        &mut tx,
        &type_bridge_contract::managed_scope::ManagedScopeId::new("native-control").unwrap(),
        Some(std::time::Instant::now() + std::time::Duration::from_secs(30)),
        &type_bridge_orm::AnswerCancellation::default(),
    )
    .await
    .unwrap();
    tx.close().await.unwrap();
    db.delete_database().await.unwrap();
}

const KEYLESS_PUT_YAML: &str = r#"format: typebridge.schema/v2
attributes:
  code: { value: string }
  title: { value: string }
  note: { value: string }
entities:
  member:
    owns:
      code: { key: true }
  tag:
    owns:
      title: { card: { min: 0, max: 1 } }
      note: { card: { min: 0 } }
  subtag:
    sub: tag
relations:
  tagging:
    owns:
      note: { card: { min: 0 } }
    relates:
      tagged: { card: { min: 0, max: 4 } }
plays:
  member:
    tagging: [tagged]
"#;

const KEYLESS_PUT_TYPEQL: &str = "define attribute code, value string; attribute title, value string; attribute note, value string; entity member, owns code @key, plays tagging:tagged; entity tag, owns title @card(0..1), owns note @card(0..); entity subtag sub tag; relation tagging, owns note @card(0..), relates tagged @card(0..4);";

/// Keyless put is TypeQL put on the exact type: match the whole given
/// pattern or insert it, never update. A pattern that matches several
/// things answers each of them and inserts nothing, in a single put and
/// in any row of a batch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keyless_put_matches_or_inserts_on_the_exact_type_and_answers_every_match_live() {
    use type_bridge_orm::{
        ProjectedBatch, ProjectedBatchExecutor, ProjectedBatchInvocationControl,
        ProjectedBatchOperation as Op, ProjectedBatchResult, ProjectedBatchRow as Row,
    };
    let Some(db) = live_database("keyless_put").await else {
        return;
    };
    db.execute_raw(KEYLESS_PUT_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("keyless-put.yaml").unwrap(),
        KEYLESS_PUT_YAML,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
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
    let crud = ProjectedCrudExecutor::new(&installed);
    let batches = ProjectedBatchExecutor::new(&installed);
    let tag = party_type(TypeKind::Entity, "tag");
    let tagging = party_type(TypeKind::Relation, "tagging");
    let field = |owner: &TypeId, name: &str| {
        installed.projection().models()[owner]
            .query_tokens()
            .fields()
            .values()
            .find(|token| token.declaring_id().attribute().label().as_str() == name)
            .map(|token| token.id().clone())
            .unwrap()
    };
    let label = |value: &str| {
        ProjectedCreate::try_new(
            &installed,
            tag.clone(),
            vec![(
                field(&tag, "title"),
                vec![party_text(&installed, "title", value)],
            )],
            vec![],
        )
        .unwrap()
    };
    let count = |query: &'static str| {
        let db = &db;
        async move {
            match db.execute_raw(query, TxType::Read).await.unwrap() {
                QueryResult::Rows(rows) => rows.len(),
                other => panic!("expected rows, got {other:?}"),
            }
        }
    };
    let put_many = |rows: Vec<ProjectedCreate>| {
        let batch = ProjectedBatch::try_new(
            &installed,
            tag.clone(),
            Op::Put,
            rows.into_iter().map(Row::Create).collect(),
        )
        .unwrap();
        let batches = &batches;
        let db = &db;
        async move {
            batches
                .execute(
                    db,
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .await
        }
    };
    let iids = |result: ProjectedBatchResult| {
        let ProjectedBatchResult::Things(things) = result else {
            panic!("expected things")
        };
        things
            .into_items()
            .into_iter()
            .map(|thing| thing.iid().to_owned())
            .collect::<Vec<_>>()
    };

    // Run twice: one instance, the same IID.
    let first = crud.put_entity(&db, &label("red")).await.unwrap();
    let second = crud.put_entity(&db, &label("red")).await.unwrap();
    assert_eq!(first.item().unwrap().iid(), second.item().unwrap().iid());
    assert_eq!(
        count("match $t isa tag, has title \"red\"; select $t;").await,
        1
    );

    // Identical rows chain in row order and return the same IID.
    let written = iids(
        put_many(vec![label("blue"), label("blue"), label("red")])
            .await
            .unwrap(),
    );
    assert_eq!(written.len(), 3);
    assert_eq!(written[0], written[1]);
    assert_eq!(written[2], first.item().unwrap().iid());
    assert_eq!(
        count("match $t isa tag, has title \"blue\"; select $t;").await,
        1
    );

    // A subset pattern matches an instance with more values; nothing updates.
    db.execute_raw(
        "insert $t isa tag, has title \"green\", has note \"kept\";",
        TxType::Write,
    )
    .await
    .unwrap();
    let green = crud.put_entity(&db, &label("green")).await.unwrap();
    assert_eq!(
        green.item().unwrap().fields()[&field(&tag, "note")].len(),
        1
    );
    assert_eq!(
        count("match $t isa tag, has title \"green\"; select $t;").await,
        1
    );

    // Exact type: a subtype instance is not matched; a new tag is inserted.
    db.execute_raw("insert $t isa subtag, has title \"sub\";", TxType::Write)
        .await
        .unwrap();
    let exact = crud.put_entity(&db, &label("sub")).await.unwrap();
    assert_eq!(exact.item().unwrap().type_id(), &tag);
    assert_eq!(
        count("match $t isa! tag, has title \"sub\"; select $t;").await,
        1
    );
    assert_eq!(
        count("match $t isa subtag, has title \"sub\"; select $t;").await,
        1
    );

    // Two tags titled "dup": a put of that title matches both, answers
    // both and inserts nothing; in a batch, the row answers both in its
    // place and the rows around it are put as usual.
    db.execute_raw(
        "insert $a isa tag, has title \"dup\"; $b isa tag, has title \"dup\";",
        TxType::Write,
    )
    .await
    .unwrap();
    let dup = "match $t isa tag, has title \"dup\"; select $t;";
    let single = crud.put_entity(&db, &label("dup")).await.unwrap();
    let dups = single
        .items()
        .iter()
        .map(|thing| thing.iid().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(dups.len(), 2);
    assert_ne!(dups[0], dups[1]);
    assert_eq!(count(dup).await, 2);
    let leading = iids(
        put_many(vec![label("dup"), label("lead"), label("trail")])
            .await
            .unwrap(),
    );
    assert_eq!(leading.len(), 4);
    assert_eq!(leading[..2], dups[..]);
    let middle = iids(
        put_many(vec![label("before"), label("dup"), label("after")])
            .await
            .unwrap(),
    );
    assert_eq!(middle.len(), 4);
    assert_eq!(middle[1..3], dups[..]);
    for title in [
        "match $t isa tag, has title \"lead\"; select $t;",
        "match $t isa tag, has title \"trail\"; select $t;",
        "match $t isa tag, has title \"before\"; select $t;",
        "match $t isa tag, has title \"after\"; select $t;",
    ] {
        assert_eq!(count(title).await, 1, "{title}");
    }
    assert_eq!(count(dup).await, 2);

    // Relations: the pattern holds every given field and player.
    db.execute_raw("insert $m isa member, has code \"m1\";", TxType::Write)
        .await
        .unwrap();
    let member = ProjectedReference::try_new(
        &installed,
        party_type(TypeKind::Entity, "member"),
        None,
        vec![(
            field(&party_type(TypeKind::Entity, "member"), "code"),
            party_text(&installed, "code", "m1"),
        )],
    )
    .unwrap();
    let tagged = ProjectedCreate::try_new(
        &installed,
        tagging.clone(),
        vec![],
        vec![(
            RoleId::new("tagging", "tagged").unwrap(),
            vec![member.clone(), member.clone()],
        )],
    )
    .unwrap();
    let single_player = ProjectedCreate::try_new(
        &installed,
        tagging.clone(),
        vec![],
        vec![(RoleId::new("tagging", "tagged").unwrap(), vec![member])],
    )
    .unwrap();
    assert_eq!(
        tagged.roles()[&RoleId::new("tagging", "tagged").unwrap()].len(),
        1
    );
    let one = crud.put_relation(&db, &tagged).await.unwrap();
    let two = crud.put_relation(&db, &tagged).await.unwrap();
    assert_eq!(one.item().unwrap().iid(), two.item().unwrap().iid());
    assert_eq!(count("match $r isa tagging; select $r;").await, 1);
    let batch = ProjectedBatch::try_new(
        &installed,
        tagging.clone(),
        Op::Put,
        vec![
            Row::Create(tagged.clone()),
            Row::Create(single_player.clone()),
        ],
    )
    .unwrap();
    let relations = iids(
        batches
            .execute(
                &db,
                &batch,
                ProjectedBatchInvocationControl::capture(Default::default(), Default::default()),
            )
            .await
            .unwrap(),
    );
    assert_eq!(
        relations,
        [one.item().unwrap().iid(), one.item().unwrap().iid()]
    );
    assert_eq!(count("match $r isa tagging; select $r;").await, 1);

    // The same IID may arrive with or without key evidence; all constraints survive.
    let QueryResult::Documents(members) = db
        .execute_raw(
            "match $m isa member; fetch { \"iid\": iid($m) };",
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("member IID documents")
    };
    let member_iid = members[0]["iid"].as_str().unwrap();
    let member_type = party_type(TypeKind::Entity, "member");
    let role = RoleId::new("tagging", "tagged").unwrap();
    let key_reference = single_player.roles()[&role][0].clone();
    let plain = ProjectedReference::try_new(
        &installed,
        member_type.clone(),
        Some(member_iid.into()),
        vec![],
    )
    .unwrap();
    let evidenced = ProjectedReference::try_new(
        &installed,
        member_type,
        Some(member_iid.into()),
        key_reference
            .keys()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
    .unwrap();
    let equivalent = ProjectedCreate::try_new(
        &installed,
        tagging.clone(),
        vec![],
        vec![(role.clone(), vec![plain, evidenced, key_reference])],
    )
    .unwrap();
    assert_eq!(equivalent.roles()[&role].len(), 1);
    let three = crud.put_relation(&db, &equivalent).await.unwrap();
    assert_eq!(three.item().unwrap().iid(), one.item().unwrap().iid());
    assert_eq!(count("match $r isa tagging; select $r;").await, 1);

    // Distinct rows share one put stage: 1000 rows, one commit, the models
    // in call-row order.
    let titles = (0..1000)
        .map(|row| format!("wide-{row}"))
        .collect::<Vec<_>>();
    let wide = "match $t isa tag, has title $v; $v like \"^wide-\"; select $t;";
    let ProjectedBatchResult::Things(things) =
        put_many(titles.iter().map(|title| label(title)).collect())
            .await
            .unwrap()
    else {
        panic!("expected things")
    };
    let written = things
        .items()
        .iter()
        .map(
            |thing| match thing.fields()[&field(&tag, "title")][0].value() {
                CanonicalValue::String(title) => title.as_str().to_owned(),
                other => panic!("{other:?}"),
            },
        )
        .collect::<Vec<_>>();
    assert_eq!(written, titles);
    assert_eq!(count(wide).await, 1000);
    db.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn named_timezone_values_hydrate_through_shared_manager_validation() {
    use std::sync::Arc;
    use type_bridge_orm::_manager::DynamicEntityManager;
    use type_bridge_orm::AttributeValue;
    let Some(db) = live_database("named_timezone").await else {
        return;
    };
    db.execute_raw(
        "define attribute identifier, value string; attribute seen-tz, value datetime-tz; entity person, owns identifier @key, owns seen-tz;",
        TxType::Schema,
    ).await.unwrap();
    db.execute_raw(
        "insert $p isa person, has identifier \"P\", has seen-tz 2024-01-01T00:00:00.123456789 Asia/Seoul;",
        TxType::Write,
    ).await.unwrap();
    let yaml = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  seen-tz: { value: datetime-tz }
entities:
  person:
    owns:
      identifier: { key: true }
      seen-tz: {}
"#;
    let profile = "typedb-3.13.6/v1";
    let installed = party_projection_for_profile(yaml, profile);
    let registry = Arc::new(installed.match_registry().unwrap());
    let manager = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    let result = manager.get_with_query(&[], &[], None, None).await.unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0]
            .attributes
            .iter()
            .find(|(name, _)| name == "seen-tz")
            .unwrap()
            .1,
        AttributeValue::DateTimeTZ("2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]".into(),)
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sparse_partial_put_preserves_required_fields_and_later_failure_is_atomic() {
    use std::sync::Arc;
    use type_bridge_orm::_manager::DynamicEntityManager;
    use type_bridge_orm::AttributeValue;
    let Some(db) = live_database("sparse_required_put").await else {
        return;
    };
    db.execute_raw("define attribute name, value string; attribute age, value integer; attribute department, value string; entity person, owns name @key, owns age @card(1), owns department @card(0..1);", TxType::Schema).await.unwrap();
    let installed = party_projection_for_schema(
        r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
  age: { value: integer }
  department: { value: string }
entities:
  person:
    owns:
      name: { key: true }
      age: { card: 1 }
      department: { card: { min: 0, max: 1 } }
"#,
    );
    let registry = Arc::new(installed.match_registry().unwrap());
    let manager = DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("person").unwrap(),
    );
    db.execute_raw("insert $a isa person, has name \"Alice\", has age 30; $b isa person, has name \"Bob\", has age 40;", TxType::Write).await.unwrap();
    let rows = |age, second: &str| {
        vec![
            vec![
                ("name".into(), AttributeValue::String("Alice".into())),
                ("age".into(), AttributeValue::Long(age)),
            ],
            vec![
                ("name".into(), AttributeValue::String(second.into())),
                ("department".into(), AttributeValue::String("kept".into())),
            ],
        ]
    };
    let first = manager.put_many(&rows(31, "Bob")).await.unwrap();
    assert_eq!(first.len(), 2);
    assert!(manager.put_many(&rows(32, "Carol")).await.is_err());
    let QueryResult::Documents(stored) = db.execute_raw("match $p isa person, has name $name, has age $age; fetch { \"name\": $name, \"age\": $age };", TxType::Read).await.unwrap() else { panic!("stored scalar documents") };
    let mut values = stored
        .into_iter()
        .map(|value| {
            let name = value["name"].get("value").unwrap_or(&value["name"]);
            let age = value["age"].get("value").unwrap_or(&value["age"]);
            (
                name.as_str().unwrap().to_owned(),
                age.as_i64()
                    .or_else(|| age.as_str().and_then(|value| value.parse().ok()))
                    .unwrap(),
            )
        })
        .collect::<Vec<_>>();
    values.sort();
    assert_eq!(values, [("Alice".into(), 31), ("Bob".into(), 40)]);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn count_attribute_runs_through_projected_manager_authority() {
    use std::sync::Arc;
    use type_bridge_orm::_manager::DynamicEntityManager;
    let Some(db) = live_database("count_attribute").await else {
        return;
    };
    db.execute_raw(
        "define attribute count, value integer; entity record, owns count;",
        TxType::Schema,
    )
    .await
    .unwrap();
    let profile = "typedb-3.13.6/v1";
    let installed = party_projection_for_profile(
        "format: typebridge.schema/v2\nattributes:\n  count: {value: integer}\nentities:\n  record:\n    owns: [count]\n",
        profile,
    );
    let registry = installed.manager_registry().unwrap();
    let descriptor = registry.entity("record").unwrap();
    let manager = DynamicEntityManager::from_registry(&db, Arc::clone(&registry), descriptor);
    manager
        .insert(&vec![(
            "count".into(),
            type_bridge_orm::AttributeValue::Long(7),
        )])
        .await
        .unwrap();
    assert_eq!(manager.count().await.unwrap(), 1);
    assert_eq!(manager.all().await.unwrap().len(), 1);
    let raw = db
        .execute_raw("match $x isa record, has count 7; select $x;", TxType::Read)
        .await
        .unwrap();
    assert_eq!(rows(&raw), 1);
    db.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keyless_relation_windows_and_pages_follow_iid_order() {
    use std::sync::Arc;
    use type_bridge_orm::match_request::{
        MatchResult, RowCardinality, SessionHandle, SlotValue, Window,
    };
    let Some(db) = live_database("keyless_windows").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        "insert $p isa person, has identifier \"A\"; $a isa membership, links (member: $p); $b isa membership, links (member: $p); $c isa membership, links (member: $p);",
        TxType::Write,
    ).await.unwrap();
    let profile = "typedb-3.13.6/v1";
    let installed = party_projection_for_profile(PARTY_SCHEMA_YAML, profile);
    let registry = Arc::new(installed.match_registry().unwrap());
    let session = SessionHandle::new(Arc::clone(&registry));
    let relation = session.exact("membership").unwrap();
    let person = session.exact("person").unwrap();
    let query = session
        .query(session.positional([relation.one()]).unwrap())
        .unwrap();
    let QueryResult::Documents(raw) = db
        .execute_raw(
            "match $r isa membership; let $id = iid($r); sort $id; fetch { \"iid\": $id };",
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("expected documents")
    };
    let expected: Vec<_> = raw
        .iter()
        .map(|row| row["iid"].as_str().unwrap().to_owned())
        .collect();
    let ids = |rows: &[type_bridge_orm::match_request::MatchRow]| -> Vec<String> {
        rows.iter()
            .map(|row| match &row.slots()[0] {
                SlotValue::One(thing) => thing.concept_id().as_str().to_owned(),
                other => panic!("expected singular relation: {other:?}"),
            })
            .collect()
    };
    for (offset, limit) in [(0, 3), (0, 1), (1, 1), (2, 2)] {
        let window = Window { offset, limit };
        let request = query
            .validate_fetch_rows(&[], window, RowCardinality::BoundedMany)
            .unwrap();
        let result = db.execute_match(&registry, &request).await.unwrap();
        let MatchResult::Rows { rows } = result.result() else {
            panic!("expected rows")
        };
        let wanted: Vec<_> = expected
            .iter()
            .skip(offset as usize)
            .take(limit as usize)
            .cloned()
            .collect();
        assert_eq!(ids(rows), wanted);
        let request = query
            .validate_page_by(&relation, &[], window, true)
            .unwrap();
        let result = db.execute_match(&registry, &request).await.unwrap();
        let MatchResult::Page { entries, total, .. } = result.result() else {
            panic!("expected page")
        };
        assert_eq!(ids(entries), wanted);
        assert_eq!(*total, Some(3));
    }
    let joined = session
        .query(session.positional([relation.one(), person.one()]).unwrap())
        .unwrap()
        .where_predicate(relation.role("member").unwrap().connects(&person).unwrap())
        .unwrap();
    let request = joined
        .validate_fetch_rows(
            &[],
            Window {
                offset: 0,
                limit: 10,
            },
            RowCardinality::BoundedMany,
        )
        .unwrap();
    let result = db.execute_match(&registry, &request).await.unwrap();
    let MatchResult::Rows { rows } = result.result() else {
        panic!("expected joined rows")
    };
    assert_eq!(ids(rows), expected);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn optional_sort_accepts_presence_filters_and_refuses_missing_roots() {
    use std::sync::Arc;
    use type_bridge_orm::match_request::{
        MatchResult, MissingOrder, RowCardinality, SessionHandle, SlotValue, SortDirection, Window,
    };
    let Some(db) = live_database("optional_sort").await else {
        return;
    };
    db.execute_raw(PARTY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        "insert $p isa person, has identifier \"A\"; $a isa membership, links (member: $p), has note \"B\"; $b isa membership, links (member: $p), has note \"A\"; $c isa membership, links (member: $p);", TxType::Write,
    ).await.unwrap();
    let profile = "typedb-3.13.6/v1";
    let installed = party_projection_for_profile(PARTY_SCHEMA_YAML, profile);
    let registry = Arc::new(installed.match_registry().unwrap());
    let session = SessionHandle::new(Arc::clone(&registry));
    let relation = session.exact("membership").unwrap();
    let note = relation.field("note").unwrap();
    let query = session
        .query(session.positional([relation.one()]).unwrap())
        .unwrap();
    let order = note.order(SortDirection::Ascending, MissingOrder::Reject);
    let window = Window {
        offset: 0,
        limit: 10,
    };
    let unfiltered = query
        .validate_fetch_rows(
            std::slice::from_ref(&order),
            window,
            RowCardinality::BoundedMany,
        )
        .unwrap();
    let error = db.execute_match(&registry, &unfiltered).await.unwrap_err();
    assert!(
        matches!(error, type_bridge_orm::OrmError::Match(error) if error.code().as_str() == "nullable_order_field_unsupported")
    );
    let filtered = query.where_predicate(note.presence(true)).unwrap();
    let request = filtered
        .validate_fetch_rows(&[order], window, RowCardinality::BoundedMany)
        .unwrap();
    let result = db.execute_match(&registry, &request).await.unwrap();
    let MatchResult::Rows { rows } = result.result() else {
        panic!("expected rows")
    };
    let ids: Vec<_> = rows
        .iter()
        .map(|row| match &row.slots()[0] {
            SlotValue::One(thing) => thing.concept_id().as_str().to_owned(),
            _ => panic!("expected singular relation"),
        })
        .collect();
    let QueryResult::Documents(raw) = db
        .execute_raw(
            "match $r isa membership, has note $note; sort $note; fetch { \"iid\": iid($r) };",
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("expected documents")
    };
    let expected: Vec<_> = raw
        .iter()
        .map(|row| row["iid"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, expected);
    assert_eq!(ids.len(), 2);
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

fn abstract_membership_projection() -> InstalledRuntimeProjection {
    let yaml = PARTY_SCHEMA_YAML
        .replace(
            "  membership:\n    owns:",
            "  membership:\n    abstract: true\n    owns:",
        )
        .replace(
            "plays:\n",
            "  concrete-membership:\n    sub: membership\nplays:\n",
        );
    party_projection_for_schema(&yaml)
}

#[test]
fn a_write_through_an_abstract_relation_cannot_answer_models() {
    use type_bridge_contract::query_steps::Thing;
    use type_bridge_orm::step_program::StepProgram;
    let registry = abstract_membership_projection()
        .shared_match_registry()
        .unwrap();
    let membership = Thing::subtypes(party_type(TypeKind::Relation, "membership"));
    let error = StepProgram::new(registry, membership.delete().record().unwrap())
        .err()
        .expect("abstract relation write returning models");
    assert_eq!(error.code().as_str(), "plan_returning_models_after_write");
}

/// `base-activity` is not declared abstract, but its only role is, so it
/// can have no instances of its own; TypeDB still answers
/// `match $a isa base-activity;` with every plain activity.
const ACTIVITY_SCHEMA_YAML: &str = r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
entities:
  person:
    owns:
      name: { key: true }
relations:
  base-activity:
    relates:
      participant: { abstract: true, card: 1 }
  plain-activity:
    sub: base-activity
plays:
  person:
    base-activity:
      participant: {}
"#;

const ACTIVITY_SCHEMA_TYPEQL: &str = "define
attribute name, value string;
entity person, owns name @key, plays base-activity:participant;
relation base-activity, relates participant @abstract @card(1..1);
relation plain-activity sub base-activity;";

/// Ada's plain activity, read through `base-activity` with `first()` and
/// as all rows, answers one row each, as a `plain-activity`: the read
/// follows TypeDB instead of refusing the uninstantiable type.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_through_an_uninstantiable_relation_answers_its_concrete_subtype() {
    use std::sync::Arc;
    use type_bridge_contract::query_steps::Thing;
    use type_bridge_orm::step_program::StepProgram;
    use type_bridge_orm::step_rows::{RowModels, step_rows};
    let installed = party_projection_for_schema(ACTIVITY_SCHEMA_YAML);
    let registry = installed.shared_match_registry().unwrap();
    let base = Thing::subtypes(TypeId::new(TypeKind::Relation, "base-activity").unwrap());
    let programs = [base.step().first(), base.step()].map(|step| {
        StepProgram::new(Arc::clone(&registry), step.record().unwrap())
            .expect("a read through base-activity is planned")
    });
    let Some(db) = live_database("uninstantiable").await else {
        return;
    };
    db.execute_raw(ACTIVITY_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    db.execute_raw(
        "insert $ada isa person, has name \"ada\"; $walk isa plain-activity, links (participant: $ada);",
        TxType::Write,
    )
    .await
    .unwrap();
    for program in &programs {
        let outcome = db.read_step(program, Default::default()).await.unwrap();
        let rows = step_rows(
            program,
            &outcome,
            Some(RowModels {
                installed: &installed,
                registry: &registry,
                origin: type_bridge_orm::ProjectedQueryOrigin::for_database(&db),
            }),
        )
        .unwrap()["rows"]
            .clone();
        let labels: Vec<_> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[0][0].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(labels, ["plain-activity"]);
    }
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abstract_managers_read_subtypes_and_exact_bindings_are_refused() {
    use std::sync::Arc;
    use type_bridge_orm::match_request::{
        MatchMode, MatchResult, RowCardinality, SessionHandle, Window,
    };
    use type_bridge_orm::{ProjectedManagerFilter, ProjectedManagerFilterExecutor};
    let Some(db) = live_database("abstract_reads").await else {
        return;
    };
    let typeql = PARTY_SCHEMA_TYPEQL
        .replace("relation membership,", "relation membership @abstract,")
        + " relation concrete-membership sub membership;";
    db.execute_raw(&typeql, TxType::Schema).await.unwrap();
    db.execute_raw("insert $p isa person, has identifier \"P\"; $c isa company, has identifier \"C\"; $a isa concrete-membership, links (member: $p); $b isa concrete-membership, links (member: $c);", TxType::Write).await.unwrap();
    let installed = abstract_membership_projection();
    let registry = Arc::new(installed.match_registry().unwrap());
    let session = SessionHandle::new(Arc::clone(&registry));
    let manager = ProjectedManagerFilterExecutor::new(&installed);
    for (kind, name) in [
        (TypeKind::Entity, "party"),
        (TypeKind::Relation, "membership"),
    ] {
        let model = TypeId::new(kind, name).unwrap();
        let filter = ProjectedManagerFilter::try_new(&installed, model).unwrap();
        let values = manager
            .all(&db, &filter, Default::default(), Default::default())
            .await
            .unwrap();
        assert_eq!(values.len(), 2);
        if name == "party" {
            let owner = filter.model().clone();
            let field = type_bridge_contract::projection::ProjectedTokenIdentity::Field {
                owner: owner.clone(),
                field: OwnsFactId::new(
                    owner,
                    type_bridge_contract::id::AttributeId::new("identifier").unwrap(),
                )
                .unwrap(),
            };
            let by_key = filter
                .try_and(
                    &installed,
                    &field,
                    type_bridge_orm::ProjectedManagerComparison::Eq,
                    &party_text(&installed, "identifier", "P"),
                )
                .unwrap();
            assert_eq!(
                manager
                    .all(&db, &by_key, Default::default(), Default::default())
                    .await
                    .unwrap()
                    .len(),
                1
            );
        }

        assert_eq!(
            manager
                .count(&db, &filter, Default::default(), Default::default())
                .await
                .unwrap(),
            2
        );
        assert!(
            manager
                .exists(&db, &filter, Default::default(), Default::default())
                .await
                .unwrap()
        );
        let by_iid = filter
            .try_and_iid(
                &installed,
                &type_bridge_contract::id::Iid::new(values[0].iid()).unwrap(),
            )
            .unwrap();
        assert_eq!(
            manager
                .all(&db, &by_iid, Default::default(), Default::default())
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            manager
                .first(&db, &by_iid, Default::default(), Default::default())
                .await
                .unwrap()
                .is_some()
        );
        assert!(matches!(
            session.exact(name),
            Err(type_bridge_orm::OrmError::Match(error))
                if error.code().as_str() == "query_plan_abstract_exact_read"
        ));
        let binding = session.subtypes(name).unwrap();
        let query = session
            .query(session.positional([binding.one()]).unwrap())
            .unwrap();
        let count = query.validate_count_by(&binding).unwrap();
        assert_eq!(
            count.request().plan.bindings[0].match_mode,
            MatchMode::Subtypes
        );
        ProjectedManagerFilter::try_from_validated_exact_query(&installed, &count).unwrap();
        let result = db.execute_match(&registry, &count).await.unwrap();
        assert!(matches!(
            result.result(),
            MatchResult::Count { value: 2, .. }
        ));
        let request = query
            .validate_fetch_rows(
                &[],
                Window {
                    offset: 0,
                    limit: 10,
                },
                RowCardinality::BoundedMany,
            )
            .unwrap();
        let result = db.execute_match(&registry, &request).await.unwrap();
        assert!(matches!(result.result(), MatchResult::Rows { rows } if rows.len() == 2));
    }
    let dynamic = type_bridge_orm::_manager::DynamicEntityManager::from_registry(
        &db,
        Arc::clone(&registry),
        registry.entity("party").unwrap(),
    );
    assert_eq!(
        dynamic
            .get_exact_with_query(&[], &[], None, None)
            .await
            .unwrap()
            .len(),
        2
    );
    db.delete_database().await.unwrap();
    db.close().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multivalue_predicates_use_independent_members_in_every_terminal() {
    use std::sync::Arc;
    use type_bridge_contract::projection::ProjectedTokenIdentity;
    use type_bridge_orm::match_request::{
        ComparisonOp, MatchResult, RowCardinality, SessionHandle, Window,
    };
    use type_bridge_orm::{
        AttributeValue, ProjectedManagerComparison as C, ProjectedManagerFilter,
        ProjectedManagerFilterExecutor,
    };
    let Some(db) = live_database("multivalue_predicates").await else {
        return;
    };
    let typeql = PARTY_SCHEMA_TYPEQL.replace(
        "entity person sub party;",
        "attribute tag, value string; entity person sub party, owns tag @card(0..3);",
    );
    db.execute_raw(&typeql, TxType::Schema).await.unwrap();
    db.execute_raw("insert $p isa person, has identifier \"P\", has tag \"a\", has tag \"z\"; $q isa person, has identifier \"Q\", has tag \"n\";", TxType::Write).await.unwrap();
    let yaml = PARTY_SCHEMA_YAML
        .replace(
            "  note: { value: string }",
            "  note: { value: string }\n  tag: { value: string }",
        )
        .replace(
            "  person:\n    sub: party",
            "  person:\n    sub: party\n    owns:\n      tag: { card: { min: 0, max: 3 } }",
        );
    let profile = "typedb-3.13.6/v1";
    let installed = party_projection_for_profile(&yaml, profile);
    let registry = Arc::new(installed.match_registry().unwrap());
    let session = SessionHandle::new(Arc::clone(&registry));
    let person = session.exact("person").unwrap();
    let tag = person.field("tag").unwrap();
    let model = TypeId::new(TypeKind::Entity, "person").unwrap();
    let token = |name| ProjectedTokenIdentity::Field {
        owner: model.clone(),
        field: OwnsFactId::new(
            model.clone(),
            type_bridge_contract::id::AttributeId::new(name).unwrap(),
        )
        .unwrap(),
    };
    let value = |name, text: &str| {
        ProjectedAttributeValue::try_new(
            &installed,
            TypeId::new(TypeKind::Attribute, name).unwrap(),
            CanonicalValue::String(CanonicalString::new(text).unwrap()),
        )
        .unwrap()
    };
    let manager = ProjectedManagerFilterExecutor::new(&installed);
    for (left, a, right, b, raw) in [
        (C::Eq, "a", C::Eq, "z", "$a == \"a\"; $b == \"z\";"),
        (C::Gt, "m", C::Lt, "c", "$a > \"m\"; $b < \"c\";"),
        (C::Eq, "a", C::Eq, "x", "$a == \"a\"; $b == \"x\";"),
    ] {
        let filter = ProjectedManagerFilter::try_new(&installed, model.clone())
            .unwrap()
            .try_and(
                &installed,
                &token("identifier"),
                C::Eq,
                &value("identifier", "P"),
            )
            .unwrap()
            .try_and(&installed, &token("tag"), left, &value("tag", a))
            .unwrap()
            .try_and(&installed, &token("tag"), right, &value("tag", b))
            .unwrap();
        let raw = format!(
            "match $p isa person, has identifier \"P\", has tag $a, has tag $b; {raw} select $p; distinct;"
        );
        let expected = rows(&db.execute_raw(&raw, TxType::Read).await.unwrap());
        let all = manager
            .all(&db, &filter, Default::default(), Default::default())
            .await
            .unwrap();
        assert_eq!(all.len(), expected);
        assert_eq!(
            manager
                .count(&db, &filter, Default::default(), Default::default())
                .await
                .unwrap(),
            expected as u64
        );
        assert_eq!(
            manager
                .exists(&db, &filter, Default::default(), Default::default())
                .await
                .unwrap(),
            expected != 0
        );
        assert_eq!(
            manager
                .first(&db, &filter, Default::default(), Default::default())
                .await
                .unwrap()
                .is_some(),
            expected != 0
        );
        let comparison = |op| match op {
            C::Eq => ComparisonOp::Equal,
            C::Gt => ComparisonOp::GreaterThan,
            C::Lt => ComparisonOp::LessThan,
            _ => unreachable!(),
        };
        let query = session
            .query(session.positional([person.one()]).unwrap())
            .unwrap()
            .where_predicate(
                person
                    .field("identifier")
                    .unwrap()
                    .compare_value(ComparisonOp::Equal, AttributeValue::String("P".into())),
            )
            .unwrap()
            .where_predicate(tag.compare_value(comparison(left), AttributeValue::String(a.into())))
            .unwrap()
            .where_predicate(tag.compare_value(comparison(right), AttributeValue::String(b.into())))
            .unwrap();
        for limit in [1, 10] {
            let request = query
                .validate_fetch_rows(
                    &[],
                    Window { offset: 0, limit },
                    RowCardinality::BoundedMany,
                )
                .unwrap();
            let result = db.execute_match(&registry, &request).await.unwrap();
            assert!(
                matches!(result.result(), MatchResult::Rows { rows } if rows.len() == expected)
            );
        }
        let request = query.validate_count_by(&person).unwrap();
        let result = db.execute_match(&registry, &request).await.unwrap();
        assert!(
            matches!(result.result(), MatchResult::Count { value, .. } if *value == expected as u64)
        );
        let request = query.validate_exists_by(&person).unwrap();
        let result = db.execute_match(&registry, &request).await.unwrap();
        assert!(
            matches!(result.result(), MatchResult::Exists { value, .. } if *value == (expected != 0))
        );
    }
    db.delete_database().await.unwrap();
    db.close().unwrap();
}
