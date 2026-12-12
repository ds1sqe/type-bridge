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
use type_bridge_orm::session::{backend::QueryResult, database::Database};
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
    // Shapes TypeDB accepts: each runs as written, every write once per
    // row. Each states the rows the library answered and what it stored;
    // the TypeQL beside it, written by hand, runs on the same seed and must
    // answer as many rows and store the same.
    for (shape, step, typeql, expected) in [
        // A owns notes N and M: the put matches both, and a receipt is
        // inserted per row.
        (
            "after-put",
            plan(&[make_note().0, stamp.clone()]),
            r#"match $p isa person, has pid "A"; put $n isa note, links (owner: $p); insert $r isa receipt, links (owner: $p);"#,
            "rows=2 receipts=2 notes=2 updated=0 a-tags=2 n-peers=1 note-x=0",
        ),
        // The put matches N and M and answers A once per row.
        (
            "put-select-source",
            plan(&[make_note().0, select(vec![Column::Model(p.clone())])]),
            r#"match $p isa person, has pid "A"; put $n isa note, links (owner: $p); select $p;"#,
            "rows=2 receipts=0 notes=2 updated=0 a-tags=2 n-peers=1 note-x=0",
        ),
        // A pairs with notes N and M: two rows. The select keeps only A, so
        // the rows are equal, and the set answers A's model once per row, as
        // TypeDB answers the statement. Fails if reading the models merges
        // equal rows (rows=1).
        (
            "set-after-select",
            plan(&[
                cross(&p, &all_notes),
                select(vec![Column::Model(p.clone())]),
                p.set(vec![(field("person", "status"), text("updated"))]),
            ]),
            r#"match $p isa person, has pid "A"; $n isa note; select $p; update $p has status "updated";"#,
            "rows=2 receipts=0 notes=2 updated=1 a-tags=2 n-peers=1 note-x=0",
        ),
        // One receipt for the one row of A; the put then matches N and M.
        (
            "before-put",
            plan(&[stamp.clone(), make_note().0]),
            r#"match $p isa person, has pid "A"; insert $r isa receipt, links (owner: $p); put $n isa note, links (owner: $p);"#,
            "rows=2 receipts=1 notes=2 updated=0 a-tags=2 n-peers=1 note-x=0",
        ),
        // Clearing A's two tags answers a row per old tag: two receipts.
        (
            "after-clear",
            plan(&[clear, stamp.clone()]),
            r#"match $p isa person, has pid "A", has tag $t; delete has $t of $p; insert $r isa receipt, links (owner: $p);"#,
            "rows=2 receipts=2 notes=2 updated=0 a-tags=0 n-peers=1 note-x=0",
        ),
        (
            "after-unlink",
            plan(&[unlink, stamp.clone()]),
            r#"match $n isa note, has pid "N"; $p isa person, has pid "A"; delete links (peer: $p) of $n; insert $r isa receipt, links (owner: $p);"#,
            "rows=1 receipts=1 notes=2 updated=0 a-tags=2 n-peers=0 note-x=0",
        ),
        // Both persons are updated; the window keeps one row for the second
        // set.
        (
            "window-between",
            plan(&[set.clone().limit(1), set.clone()]),
            r#"match $p isa person; update $p has status "updated"; limit 1; update $p has status "updated";"#,
            "rows=1 receipts=0 notes=2 updated=2 a-tags=2 n-peers=1 note-x=0",
        ),
        // No note has a status: no row, nothing written.
        (
            "set-from-unpinned",
            plan(&[
                cross(&other, &all_notes),
                other.set(vec![(
                    field("person", "status"),
                    all_notes.field(attr("status")),
                )]),
            ]),
            "match $p isa person; $n isa note; $n has status $s; update $p has status == $s;",
            "rows=0 receipts=0 notes=2 updated=0 a-tags=2 n-peers=1 note-x=0",
        ),
        // Two persons by two notes: four rows, each set runs on all of them.
        (
            "different-unpinned",
            plan(&[
                cross(&other, &all_notes),
                set.clone(),
                all_notes.set(vec![(field("note", "status"), text("x"))]),
            ]),
            r#"match $p isa person; $n isa note; update $p has status "updated"; update $n has status "x";"#,
            "rows=4 receipts=0 notes=2 updated=2 a-tags=2 n-peers=1 note-x=2",
        ),
        // The receipt for A is inserted for A's one row; the set's persons
        // are matched after it, so it then runs on both: one receipt.
        (
            "once-before-unpinned",
            plan(&[stamp.clone(), set.clone()]),
            r#"match $a isa person, has pid "A"; insert $r isa receipt, links (owner: $a); match $p isa person; update $p has status "updated";"#,
            "rows=2 receipts=1 notes=2 updated=2 a-tags=2 n-peers=1 note-x=0",
        ),
        // A multi-valued field binds one row per value (verdict H07c): A's
        // two tags give two receipts, each with its tag as status.
        (
            "multi-valued",
            receipt(&p, None, Some(p.field(attr("tag")))),
            r#"match $p isa person, has pid "A", has tag $t; insert $r isa receipt, links (owner: $p), has status == $t;"#,
            "rows=2 receipts=2 notes=2 updated=0 a-tags=2 n-peers=1 note-x=0",
        ),
        // A's status is set once per tag: two rows, and the last row's tag
        // stays.
        (
            "set-from-multi-valued-field",
            p.set(vec![(field("person", "status"), p.field(attr("tag")))]),
            r#"match $p isa person, has pid "A", has tag $t; update $p has status == $t;"#,
            "rows=2 receipts=0 notes=2 updated=0 a-tags=2 n-peers=1 note-x=0",
        ),
        // Both persons are updated; the sort after the write reads one row
        // per tag: 3.
        (
            "multi-valued-sort",
            set.clone()
                .sort(vec![(other.field(attr("tag")), OrderDirection::Ascending)]),
            r#"match $p isa person; update $p has status "updated"; match $p has tag $t; sort $t;"#,
            "rows=3 receipts=0 notes=2 updated=2 a-tags=2 n-peers=1 note-x=0",
        ),
    ] {
        reset(db).await?;
        let program = build(step).expect(shape);
        let answer = match db.write_step(&program, Default::default()).await {
            Ok(StepOutcome::Models(m)) => format!("rows={}", m.row_count()),
            Ok(other) => format!("{other:?}"),
            Err(error) => format!("error={error:?}"),
        };
        assert_eq!(
            format!("{answer} {}", stored(db).await),
            expected,
            "{shape}"
        );
        reset(db).await?;
        let QueryResult::Rows(rows) = db.execute_raw(typeql, TxType::Write).await? else {
            panic!("{shape}: a write pipeline answers rows");
        };
        assert_eq!(
            format!("rows={} {}", rows.len(), stored(db).await),
            expected,
            "{shape} by hand"
        );
    }
    // A write's exists is its count above zero (verdict H05): the set ran
    // on both persons. A sort on the multi-valued tag reads one row per tag
    // (A's x and y, B's x: 3), as `match $p isa person, has tag $t; sort
    // $t;` does (verdict H07a), and its count counts them.
    reset(db).await?;
    let ran = db
        .write_step(&build(set.clone().exists()).unwrap(), Default::default())
        .await
        .unwrap();
    assert!(matches!(ran, StepOutcome::Exists(true)), "{ran:?}");
    assert_eq!(
        stored(db).await,
        "receipts=0 notes=2 updated=2 a-tags=2 n-peers=1 note-x=0"
    );
    let sorted = other
        .step()
        .sort(vec![(other.field(attr("tag")), OrderDirection::Ascending)]);
    let rows = db
        .read_step(&build(sorted.clone()).unwrap(), Default::default())
        .await
        .unwrap();
    assert!(
        matches!(&rows, StepOutcome::Models(m) if m.row_count() == 3),
        "{rows:?}"
    );
    let counted = db
        .read_step(&build(sorted.count()).unwrap(), Default::default())
        .await
        .unwrap();
    assert!(matches!(counted, StepOutcome::Count(3)), "{counted:?}");
    reset(db).await?;
    // Claim: TypeDB answers a count after a write and a delete, but not the
    // deleted thing (`FER5` for a fetch, `REP18` for a select; verdict
    // H06), so the library refuses it where it cannot fetch the thing
    // before the delete: a write before the delete would run twice. Fails
    // if TypeDB runs the raw statement (the library then follows it) or
    // the library builds the step.
    let raw = r#"match $p isa person; update $p has status "updated"; delete $p; fetch { "p": { $p.* } };"#;
    let refused = db.execute_raw(raw, TxType::Write).await.expect_err(raw);
    assert!(format!("{refused:?}").contains("FER5"), "{refused:?}");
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
    // The literal insert runs once per person row: with two persons the
    // second insert of pid "C" fails the commit on the key, and nothing is
    // stored.
    let program = build(plan(&[set, literal]).count()).unwrap();
    let Err(StepError::Commit(error)) = db.write_step(&program, Default::default()).await else {
        panic!("the second insert of pid C breaks its key");
    };
    assert!(format!("{error:?}").contains("CNT9"), "{error:?}");
    assert_eq!(
        stored(db).await,
        "receipts=0 notes=2 updated=0 a-tags=2 n-peers=1 note-x=0"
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
    // N links each person as a peer: one row per person, counted.
    assert!(matches!(rows, StepOutcome::Count(2)), "{rows:?}");
    assert_eq!(
        staged_live::row_count(
            db,
            r#"match $n isa note, has pid "N", links (peer:$p); select $p; distinct;"#
        )
        .await,
        2
    );
    for expander in ["clear", "unlink", "put"] {
        for terminal in ["select", "one", "first", "count", "distinct-one"] {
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
            let selected = select(vec![Column::Model(model)]);
            let s = plan(&[stage.clone(), selected.clone()]);
            let s = match terminal {
                "one" => s.one(),
                "first" => s.first(),
                "count" => stage.count(),
                "distinct-one" => plan(&[stage, selected.distinct()]).one(),
                _ => s,
            };
            // Each expander answers two rows: A's two old tags, N's two
            // peers, the two notes the put matches. `one()` then fails and
            // rolls the write back; `first()` answers one row. After
            // `select` and `distinct` of the written thing, A and N are one
            // row each and `one()` holds; the put's two notes stay two.
            let one_fails = terminal == "one" || (terminal == "distinct-one" && expander == "put");
            let (query, written, untouched) = match expander {
                "clear" => (
                    r#"match $p isa person, has pid "A", has tag $t; select $t;"#,
                    0,
                    2,
                ),
                "unlink" => (
                    r#"match $n isa note, has pid "N", links (peer: $p); select $p;"#,
                    0,
                    2,
                ),
                _ => ("match $n isa note; select $n;", 2, 2),
            };
            let program = build(s).unwrap();
            let outcome = db.write_step(&program, Default::default()).await;
            if one_fails {
                let Err(StepError::Commit(error)) = outcome else {
                    panic!("{expander}: two rows refuse the commit, got {outcome:?}");
                };
                assert_eq!(
                    error.diagnostic().code().as_str(),
                    "query_model_exactly_one"
                );
                assert_eq!(staged_live::row_count(db, query).await, untouched);
                continue;
            }
            let rows = match outcome.unwrap() {
                StepOutcome::Models(m) => m.row_count(),
                StepOutcome::Count(n) => n as usize,
                o => panic!("{o:?}"),
            };
            let answered = if matches!(terminal, "first" | "distinct-one") {
                1
            } else {
                2
            };
            assert_eq!(rows, answered, "{expander}-{terminal}");
            assert_eq!(staged_live::row_count(db, query).await, written);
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
    // The clear answers a row per old tag of A: two rows of (A, receipt).
    assert!(matches!(answer, StepOutcome::Models(m) if m.row_count() == 2));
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

/// What the table's database holds, in one line.
async fn stored(db: &Database) -> String {
    let count = |query| staged_live::row_count(db, query);
    format!(
        "receipts={} notes={} updated={} a-tags={} n-peers={} note-x={}",
        count("match $r isa receipt; select $r;").await,
        count("match $n isa note; select $n;").await,
        count(r#"match $p isa person, has status "updated"; select $p;"#).await,
        count(r#"match $p isa person, has pid "A", has tag $t; select $t;"#).await,
        count(r#"match $n isa note, has pid "N", links (peer: $p); select $p;"#).await,
        count(r#"match $n isa note, has status "x"; select $n;"#).await,
    )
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
    // Two stored values per domain; the key literal matches one of them.
    // A double cannot be a key.
    for (i, (domain, a, b, literal)) in [
        (
            "datetime-tz",
            "2026-01-01T09:00:00+01:00",
            "2026-01-01T08:00:00Z",
            V::DateTimeTz("2026-01-01T08:00:00Z".parse().unwrap()),
        ),
        (
            "double",
            "0.0",
            "-0.0",
            V::Double(CanonicalDouble::new(0.0).unwrap()),
        ),
        (
            "decimal",
            "1.0dec",
            "2.0dec",
            V::Decimal(DecimalValue::new("1.00").unwrap()),
        ),
        (
            "string",
            r#""x""#,
            r#""X""#,
            V::String(CanonicalString::new("x").unwrap()),
        ),
        ("integer", "1", "2", V::Long(1)),
        ("boolean", "true", "false", V::Boolean(true)),
        (
            "date",
            "2026-01-01",
            "2026-01-02",
            V::Date("2026-01-01".parse().unwrap()),
        ),
        (
            "datetime",
            "2026-01-01T08:00:00",
            "2026-01-01T08:00:01",
            V::DateTime("2026-01-01T08:00:00".parse().unwrap()),
        ),
        (
            "duration",
            "P1M",
            "P30D",
            V::Duration("P1M".parse().unwrap()),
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
        // A key lookup answers a list of rows, as any match does.
        assert!(matches!(
            k.step().record().unwrap().result,
            type_bridge_contract::query_steps::StepResult::Rows(_)
        ));
        let p = get("person", "A");
        let s = plan(&[cross(&p, &k), receipt(&p, None, None), k.delete()]).count();
        let s = if domain == "double" { k.step() } else { s };
        let program = s.record().and_then(|r| StepProgram::new(registry, r));
        // The key literal equals one of the two stored keys, so the
        // statement has one row and inserts one receipt; the two
        // datetime-tz values name one instant and the literal still matches
        // one thing (measured on 3.16).
        let receipts = match program {
            Err(error) => {
                // Claim: a double cannot be a key (`SVL26` above), and the
                // library refuses a key lookup on it, although TypeDB runs
                // the lookup and answers the one thing of 0.0, not the one
                // of -0.0. Fails if the library builds it or TypeDB answers
                // otherwise.
                assert_eq!(domain, "double");
                assert_eq!(error.code().as_str(), "query_plan_step_get_non_key");
                let raw = format!("match $k isa {owner}, has {field_name} == {a};");
                let QueryResult::Rows(rows) = db.execute_raw(&raw, TxType::Read).await? else {
                    panic!("{raw}: a match answers rows");
                };
                assert_eq!(rows.len(), 1, "{raw}");
                0
            }
            Ok(program) => {
                let outcome = db.write_step(&program, Default::default()).await.unwrap();
                assert!(
                    matches!(outcome, StepOutcome::Count(1)),
                    "{domain}: {outcome:?}"
                );
                1
            }
        };
        let count = staged_live::row_count(db, "match $r isa receipt; select $r;").await;
        assert_eq!(count, receipts, "{domain}");
        db.execute_raw("match $r isa receipt; delete $r;", TxType::Write)
            .await?;
    }
    Ok(())
}
