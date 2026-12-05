//! Count writes after a match or an expanding write stage. For refused cells
//! even a provider that would make the same update twice must see no write.
#[path = "support/staged_live.rs"]
mod staged_live;

use futures::FutureExt;
use std::sync::Arc;
use type_bridge_contract::{
    fingerprint::SemanticProfileId,
    id::{AttributeId, RoleId, TypeId, TypeKind},
    projection::{BindingTarget, ProjectionConfig, ProjectionHandler},
    query_plan::OrderDirection,
    query_steps::{Column, Step, Thing, Value, cross, insert, plan, put, select},
    schema::{DocumentId, OwnsFactId},
    value::{CanonicalString, CanonicalValue},
};
use type_bridge_orm::session::database::Database;
use type_bridge_orm::{
    InstalledRuntimeProjection, TxType,
    step_program::{StepError, StepOutcome, StepProgram},
};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

const SCHEMA: &str = "format: typebridge.schema/v2
attributes:
  pid: { value: string }
  tag: { value: string }
  status: { value: string }
entities:
  person:
    owns: { pid: { key: true }, tag: { card: { min: 0, max: 3 } }, status: {} }
relations:
  note:
    owns: { pid: { key: true }, status: {} }
    relates: { owner: {}, peer: { card: { min: 0, max: 3 } } }
  receipt:
    owns: { status: {} }
    relates: { owner: {}, note: {} }
plays:
  person:
    note: { owner: {}, peer: {} }
    receipt: { owner: {} }
  note:
    receipt: { note: {} }
";
const DEFINE: &str = "define attribute pid, value string; attribute tag, value string;
attribute status, value string; relation receipt, owns status, relates owner, relates note;
relation note, owns pid @key, owns status, relates owner, relates peer @card(0..3), plays receipt:note;
entity person, owns pid @key, owns tag @card(0..3), owns status, plays note:owner,
plays note:peer, plays receipt:owner;";
const SEED: &str = r#"insert $a isa person, has pid "A", has tag "x", has tag "y", has status "old";
$b isa person, has pid "B", has tag "x";
$n isa note, has pid "N", links (owner: $a, peer: $a);
$m isa note, has pid "M", links (owner: $a);"#;

fn text(s: &str) -> Value {
    Value::literal(CanonicalValue::String(CanonicalString::new(s).unwrap()))
}
fn ty(label: &str) -> TypeId {
    TypeId::new(
        if label == "person" {
            TypeKind::Entity
        } else {
            TypeKind::Relation
        },
        label,
    )
    .unwrap()
}
fn attr(label: &str) -> AttributeId {
    AttributeId::new(label).unwrap()
}
fn field(owner: &str, label: &str) -> OwnsFactId {
    OwnsFactId::new(ty(owner), attr(label)).unwrap()
}
fn role(relation: &str, label: &str) -> RoleId {
    RoleId::new(relation, label).unwrap()
}
fn get(label: &str, key: &str) -> Thing {
    Thing::get(ty(label), attr("pid"), text(key))
}

fn receipt(person: &Thing, note: Option<&Thing>, value: Option<Value>) -> Step {
    let fields = value
        .into_iter()
        .map(|v| (field("receipt", "status"), v))
        .collect();
    let mut players = vec![(role("receipt", "owner"), person.clone())];
    if let Some(note) = note {
        players.push((role("receipt", "note"), note.clone()));
    }
    insert(ty("receipt"), fields, players).0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB"]
async fn step_write_stage_multiplicity_table() {
    let prefix = std::env::var("TB_STAGED_DATABASE_PREFIX").expect("lane database prefix");
    let db = staged_live::connect(&format!("{prefix}write_table_{}", std::process::id())).await;
    db.create_database().await.unwrap();
    let result = std::panic::AssertUnwindSafe(run_table(&db))
        .catch_unwind()
        .await;
    staged_live::drop_database(db).await;
    result.unwrap().unwrap();
}

async fn run_table(db: &Database) -> Result<(), type_bridge_orm::OrmError> {
    let docs =
        SchemaDocumentSet::parse([(DocumentId::new("write-table.yaml").unwrap(), SCHEMA)]).unwrap();
    let declared = normalize_documents(&docs).unwrap();
    let resolved = resolve(
        &declared,
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let registry = InstalledRuntimeProjection::try_new(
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
    .manager_registry()
    .unwrap();
    let build = |s: Step| {
        s.record()
            .and_then(|r| StepProgram::new(Arc::clone(&registry), r))
    };
    let p = get("person", "A");
    let note = get("note", "N");
    let other = Thing::exact(ty("person"));
    db.execute_raw(DEFINE, TxType::Schema).await?;
    db.execute_raw(SEED, TxType::Write).await?;
    let make_note = || put(ty("note"), vec![], vec![(role("note", "owner"), p.clone())]);
    let set = other.set(vec![(field("person", "status"), text("updated"))]);
    let stamp = receipt(&p, None, None);
    let all_notes = Thing::exact(ty("note"));
    let clear = p.unset(vec![field("person", "tag")]);
    let unlink = note.step().link(&note, role("note", "peer"), &p, true);
    for (shape, step) in [
        ("after-put", plan(&[make_note().0, stamp.clone()])),
        (
            "put-select-source",
            plan(&[make_note().0, select(vec![Column::Model(p.clone())])]),
        ),
        ("before-put", plan(&[stamp.clone(), make_note().0])),
        ("after-clear", plan(&[clear, stamp.clone()])),
        ("after-unlink", plan(&[unlink, stamp.clone()])),
        ("window-between", plan(&[set.clone().limit(1), set.clone()])),
        (
            "multi-valued",
            receipt(&p, None, Some(p.field(attr("tag")))),
        ),
        (
            "set-from-multi-valued-field",
            get("person", "A").set(vec![(
                field("person", "status"),
                get("person", "A").field(attr("tag")),
            )]),
        ),
        (
            "multi-valued-sort",
            set.clone()
                .sort(vec![(other.field(attr("tag")), OrderDirection::Ascending)]),
        ),
        (
            "set-from-unpinned",
            plan(&[
                cross(&other, &all_notes),
                other.set(vec![(
                    field("person", "status"),
                    all_notes.field(attr("status")),
                )]),
            ]),
        ),
        ("exists", set.exists()),
        (
            "different-unpinned",
            plan(&[
                cross(&other, &all_notes),
                set.clone(),
                all_notes.set(vec![(field("note", "status"), text("x"))]),
            ]),
        ),
        ("once-before-unpinned", plan(&[stamp.clone(), set.clone()])),
    ] {
        let diagnostic = build(step).err().expect(shape);
        assert_eq!(
            diagnostic.code().as_str(),
            "query_plan_step_write_multiplies",
            "{shape}"
        );
    }
    let sorted = other
        .step()
        .sort(vec![(other.field(attr("tag")), OrderDirection::Ascending)]);
    for step in [sorted.clone(), sorted.count()] {
        assert_eq!(
            build(step)
                .err()
                .expect("multi-valued sort")
                .code()
                .as_str(),
            "non_scalar_order_field"
        );
    }
    let deleted = build(plan(&[set.clone(), other.delete()]))
        .err()
        .expect("a deletion snapshot requires a read-only prefix");
    assert_eq!(deleted.code().as_str(), "query_plan_fetch_delete_prefix");
    let literal = insert(
        ty("person"),
        vec![(field("person", "pid"), text("C"))],
        vec![],
    )
    .0;
    let proxy = staged_live::proxy_with(
        db.database_name(),
        staged_live::LivePolicy {
            vouch: true,
            ..Default::default()
        },
        false,
        declared,
        "typebridge-projection-plan-authority",
    )
    .await;
    for proxy in [None, Some(&proxy)] {
        for (key, expected) in [("missing", 0), ("A", 1)] {
            let matched =
                get("person", key).set(vec![(field("person", "status"), text("updated"))]);
            let program = build(plan(&[matched, literal.clone()])).unwrap();
            let mut tx = proxy.map_or_else(
                || db.transaction(Default::default()),
                |p| p.transaction(Default::default()),
            );
            let pending = program.stage(&mut tx, Default::default()).unwrap();
            tx.commit().await.unwrap();
            assert!(
                matches!(pending.outcome().unwrap(), StepOutcome::Models(m) if m.row_count() == expected)
            );
            assert_eq!(
                staged_live::row_count(db, r#"match $p isa person, has pid "C"; select $p;"#).await,
                expected
            );
        }
        reset(db).await?;
    }
    let program = build(plan(&[set, literal]).count()).unwrap();
    let outcome = db.write_step(&program, Default::default()).await.unwrap();
    assert!(matches!(outcome, StepOutcome::Count(1)));
    assert_eq!(
        staged_live::row_count(
            db,
            r#"match $p isa person, has status "updated"; select $p;"#
        )
        .await,
        2
    );
    assert_eq!(
        staged_live::row_count(db, r#"match $p isa person, has pid "C"; select $p;"#).await,
        1
    );
    reset(db).await?;
    let links = note
        .step()
        .link(&note, role("note", "peer"), &other, false)
        .sort(vec![(other.field(attr("pid")), OrderDirection::Ascending)]);
    let rows = db
        .write_step(&build(links.count()).unwrap(), Default::default())
        .await
        .unwrap();
    assert!(matches!(rows, StepOutcome::Count(1)));
    assert_eq!(
        staged_live::row_count(
            db,
            r#"match $n isa note, has pid "N", links (peer:$p); select $p; distinct;"#
        )
        .await,
        2
    );
    for expander in ["clear", "unlink", "put"] {
        for terminal in ["select", "one", "first", "count"] {
            reset(db).await?;
            let (stage, model) = match expander {
                "clear" => (p.unset(vec![field("person", "tag")]), p.clone()),
                "unlink" => {
                    db.execute_raw(r#"match $n isa note, has pid "N"; $b isa person, has pid "B"; insert $n links (peer: $b);"#,TxType::Write).await?;
                    let n = note.and(note.links(role("note", "peer"), &other));
                    (n.step().link(&n, role("note", "peer"), &other, true), n)
                }
                _ => make_note(),
            };
            let count = stage.count();
            let s = plan(&[stage, select(vec![Column::Model(model)])]);
            let s = match terminal {
                "one" => s.one(),
                "first" => s.first(),
                "count" => count,
                _ => s,
            };
            let program = build(s).unwrap();
            let outcome = db.write_step(&program, Default::default()).await;
            if expander == "put" && terminal == "one" {
                let Err(StepError::Commit(error)) = outcome else {
                    panic!("expected two put matches to refuse commit, got {outcome:?}");
                };
                assert_eq!(
                    error.diagnostic().code().as_str(),
                    "query_model_exactly_one"
                );
                assert_eq!(
                    staged_live::row_count(db, "match $n isa note; select $n;").await,
                    2
                );
                continue;
            }
            let outcome = outcome.unwrap();
            let rows = match outcome {
                StepOutcome::Models(m) => m.row_count(),
                StepOutcome::Count(n) => n as usize,
                o => panic!("{o:?}"),
            };
            assert_eq!(
                rows,
                if expander == "put" && matches!(terminal, "count" | "select") {
                    2
                } else {
                    1
                },
                "{expander}-{terminal}"
            );
            let (query, expected) = match expander {
                "clear" => (
                    r#"match $p isa person, has pid "A", has tag $t; select $t;"#,
                    0,
                ),
                "unlink" => (
                    r#"match $n isa note, has pid "N", links (peer: $p); select $p;"#,
                    0,
                ),
                _ => ("match $n isa note; select $n;", 2),
            };
            assert_eq!(staged_live::row_count(db, query).await, expected);
            println!("terminal-{expander}-{terminal}: rows={rows} durable={expected}");
        }
    }
    reset(db).await?;
    let (ticket, r) = insert(
        ty("receipt"),
        vec![],
        vec![(role("receipt", "owner"), p.clone())],
    );
    let pair = plan(&[
        ticket,
        p.unset(vec![field("person", "tag")]),
        select(vec![Column::Model(p.clone()), Column::Model(r)]),
    ]);
    let answer = db
        .write_step(&build(pair).unwrap(), Default::default())
        .await
        .unwrap();
    assert!(matches!(answer,StepOutcome::Models(m) if m.row_count()==1));
    println!("terminal-clear-pair: 1");
    for terminal in ["models", "one", "delete"] {
        reset(db).await?;
        db.execute_raw(r#"match $n isa note, has pid "N"; $b isa person, has pid "B"; insert $n links (peer: $b);"#, TxType::Write).await?;
        let write = note.set(vec![(field("note", "status"), text("written"))]);
        let s = match terminal {
            "one" => write.one(),
            "delete" => note.delete(),
            _ => write,
        };
        let result = db
            .write_step(&build(s).unwrap(), Default::default())
            .await
            .unwrap();
        let StepOutcome::Models(models) = result else {
            panic!("expected relation models")
        };
        assert_eq!(models.row_count(), 1);
        let type_bridge_orm::session::staged::PlanAnswer::Documents(docs) = models.selection()
        else {
            panic!("expected documents")
        };
        let peers = docs[0]["_role_1_players"].as_array().unwrap();
        assert_eq!(peers.len(), 2);
        assert_ne!(peers[0]["_iid"], peers[1]["_iid"]);
        assert_eq!(
            staged_live::row_count(db, r#"match $n isa note, has status "written"; select $n;"#)
                .await,
            usize::from(terminal != "delete")
        );
        assert_eq!(
            staged_live::row_count(db, "match $n isa note; select $n;").await,
            if terminal == "delete" { 1 } else { 2 }
        );
        println!("two-peers-{terminal}: one model with two peers");
    }
    Ok(())
}

async fn reset(db: &Database) -> Result<(), type_bridge_orm::OrmError> {
    db.execute_raw("match $p isa person; delete $p;", TxType::Write)
        .await?;
    db.execute_raw("match $n isa note; delete $n;", TxType::Write)
        .await?;
    db.execute_raw("match $r isa receipt; delete $r;", TxType::Write)
        .await?;
    db.execute_raw(SEED, TxType::Write).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB"]
async fn key_equality_table() {
    let prefix = std::env::var("TB_STAGED_DATABASE_PREFIX").unwrap();
    let db = staged_live::connect(&format!("{prefix}key_table_{}", std::process::id())).await;
    db.create_database().await.unwrap();
    let result = std::panic::AssertUnwindSafe(key_equalities(&db))
        .catch_unwind()
        .await;
    staged_live::drop_database(db).await;
    result.unwrap().unwrap();
}

async fn key_equalities(db: &Database) -> Result<(), type_bridge_orm::OrmError> {
    use CanonicalValue as V;
    use type_bridge_contract::value::{CanonicalDouble, DecimalValue};
    db.execute_raw(DEFINE, TxType::Schema).await?;
    db.execute_raw(SEED, TxType::Write).await?;
    for (i, (domain, a, b, literal, pinned)) in [
        (
            "datetime-tz",
            "2026-01-01T09:00:00+01:00",
            "2026-01-01T08:00:00Z",
            V::DateTimeTz("2026-01-01T08:00:00Z".parse().unwrap()),
            false,
        ),
        (
            "double",
            "0.0",
            "-0.0",
            V::Double(CanonicalDouble::new(0.0).unwrap()),
            false,
        ),
        (
            "decimal",
            "1.0dec",
            "2.0dec",
            V::Decimal(DecimalValue::new("1.00").unwrap()),
            true,
        ),
        (
            "string",
            r#""x""#,
            r#""X""#,
            V::String(CanonicalString::new("x").unwrap()),
            true,
        ),
        ("integer", "1", "2", V::Long(1), true),
        ("boolean", "true", "false", V::Boolean(true), true),
        (
            "date",
            "2026-01-01",
            "2026-01-02",
            V::Date("2026-01-01".parse().unwrap()),
            true,
        ),
        (
            "datetime",
            "2026-01-01T08:00:00",
            "2026-01-01T08:00:01",
            V::DateTime("2026-01-01T08:00:00".parse().unwrap()),
            true,
        ),
        (
            "duration",
            "P1M",
            "P30D",
            V::Duration("P1M".parse().unwrap()),
            true,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let field_name = format!("k{i}");
        let owner = format!("owner{i}");
        let ddl = format!(
            "define attribute {field_name}, value {domain}; entity {owner}, owns {field_name}"
        );
        if domain == "double" {
            assert!(
                db.execute_raw(&format!("{ddl} @key;"), TxType::Schema)
                    .await
                    .is_err()
            );
        }
        let key = if domain == "double" { "" } else { " @key" };
        db.execute_raw(&format!("{ddl}{key};"), TxType::Schema)
            .await?;
        db.execute_raw(
            &format!(
                "insert $a isa {owner}, has {field_name} {a}; $b isa {owner}, has {field_name} {b};"
            ),
            TxType::Write,
        )
        .await?;
        let source = SCHEMA
            .replace(
                "attributes:",
                &format!("attributes:\n  {field_name}: {{ value: {domain} }}"),
            )
            .replace(
                "entities:",
                &format!(
                    "entities:\n  {owner}:\n    owns: {{ {field_name}: {{ {} }} }}",
                    if domain == "double" { "" } else { "key: true" }
                ),
            );
        let docs =
            SchemaDocumentSet::parse([(DocumentId::new("keys.yaml").unwrap(), source.as_str())])
                .unwrap();
        let registry = InstalledRuntimeProjection::try_new(
            project(
                &resolve(
                    &normalize_documents(&docs).unwrap(),
                    &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                )
                .unwrap(),
                BindingTarget::Python,
                &ProjectionConfig::python(),
                &[ProjectionHandler::python_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap()
        .manager_registry()
        .unwrap();
        let k = Thing::get(
            TypeId::new(TypeKind::Entity, owner.as_str()).unwrap(),
            attr(&field_name),
            Value::literal(literal),
        );
        // A key lookup answers rows whether or not the key pins its thing;
        // the pin shows only in whether the write below may run.
        assert!(matches!(
            k.step().record().unwrap().result,
            type_bridge_contract::query_steps::StepResult::Rows(_)
        ));
        let p = get("person", "A");
        let s = plan(&[cross(&p, &k), receipt(&p, None, None), k.delete()]).count();
        let s = if domain == "double" { k.step() } else { s };
        let program = s.record().and_then(|r| StepProgram::new(registry, r));
        if pinned {
            assert!(matches!(
                db.write_step(&program.unwrap(), Default::default())
                    .await
                    .unwrap(),
                StepOutcome::Count(1)
            ));
        } else {
            let expected = if domain == "double" {
                "query_plan_step_get_non_key"
            } else {
                "query_plan_step_write_multiplies"
            };
            assert_eq!(program.err().unwrap().code().as_str(), expected);
        }
        let count = staged_live::row_count(db, "match $r isa receipt; select $r;").await;
        println!("key {domain}: pinned={pinned} durable receipts={count}");
        assert_eq!(count, usize::from(pinned));
        db.execute_raw("match $r isa receipt; delete $r;", TxType::Write)
            .await?;
    }
    Ok(())
}
