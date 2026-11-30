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
    query_plan::{OrderDirection, Reducer},
    query_steps::{Column, Step, Thing, Value, cross, insert, plan, put, select},
    schema::{DocumentId, OwnsFactId},
    value::{CanonicalString, CanonicalValue},
};
use type_bridge_orm::session::database::Database;
use type_bridge_orm::{
    InstalledRuntimeProjection, TxType,
    step_program::{StepOutcome, StepProgram},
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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Write {
    Insert,
    Put,
    Set,
    Unset,
    Delete,
    Link,
    Unlink,
    Select,
}
const WRITES: [Write; 8] = [
    Write::Insert,
    Write::Put,
    Write::Set,
    Write::Unset,
    Write::Delete,
    Write::Link,
    Write::Unlink,
    Write::Select,
];

fn action(kind: Write, person: &Thing, note: &Thing) -> (Step, Thing) {
    let players = vec![(role("receipt", "owner"), person.clone())];
    match kind {
        Write::Insert | Write::Select => insert(ty("receipt"), vec![], players),
        Write::Put => put(ty("receipt"), vec![], players),
        Write::Set => (
            person.set(vec![(field("person", "status"), text("new"))]),
            person.clone(),
        ),
        Write::Unset => (
            person.unset(vec![field("person", "status")]),
            person.clone(),
        ),
        Write::Delete => (person.delete(), person.clone()),
        Write::Link | Write::Unlink => (
            note.step()
                .link(note, role("note", "peer"), person, kind == Write::Unlink),
            note.clone(),
        ),
    }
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
    let dynamic = Thing::get(ty("person"), attr("pid"), other.field(attr("pid")));
    let mut failures = Vec::new();
    db.execute_raw(DEFINE, TxType::Schema).await?;
    db.execute_raw(SEED, TxType::Write).await?;
    for kind in WRITES {
        let (first, result) = action(kind, &p, &note);
        let tag = p.field(attr("tag"));
        let (fake, fake_result) = action(
            kind,
            &Thing::get(ty("person"), attr("tag"), text("x")),
            &note,
        );
        let finish = |mut steps: Vec<Step>| {
            if kind == Write::Select {
                steps.push(select(vec![Column::Model(result.clone())]));
            }
            plan(&steps)
        };
        let mut cases = vec![
            (
                "pinned-only",
                finish(vec![
                    cross(&p, &other),
                    first.clone(),
                    receipt(&other, None, None),
                ]),
                "query_plan_step_write_multiplies",
            ),
            (
                "field-dependent-get",
                finish(vec![
                    cross(&p, &dynamic),
                    first.clone(),
                    receipt(&dynamic, None, None),
                ]),
                "query_plan_step_write_multiplies",
            ),
            (
                "non-key-get",
                if kind == Write::Select {
                    plan(&[fake, select(vec![Column::Model(fake_result)])])
                } else {
                    fake.count()
                },
                "query_plan_step_get_non_key",
            ),
            (
                "sort-by-pinned-tags",
                finish(vec![
                    first
                        .clone()
                        .sort(vec![(tag.clone(), OrderDirection::Ascending)]),
                ]),
                "query_plan_step_write_multiplies",
            ),
            (
                "second-stage-reads-tags",
                finish(vec![first.clone(), receipt(&p, None, Some(tag.clone()))]),
                "query_plan_step_write_multiplies",
            ),
        ];
        let (by_person, by_result) = action(kind, &other, &note);
        let sorted = by_person.sort(vec![(other.field(attr("tag")), OrderDirection::Ascending)]);
        cases.push((
            "sort-by-tags",
            if kind == Write::Select {
                plan(&[sorted, select(vec![Column::Model(by_result)])])
            } else {
                sorted.count()
            },
            "query_plan_step_write_multiplies",
        ));
        if kind == Write::Select {
            println!(
                "group-by-tags Select: N/A (a model select and group reduction are separate terminals)"
            );
        } else {
            cases.push((
                "group-by-tags",
                by_person.reduce(vec![other.field(attr("tag"))], vec![(Reducer::Count, None)]),
                "query_plan_step_write_multiplies",
            ));
        }
        for (shape, step, code) in cases {
            let actual = build(step).err().map(|d| d.code().as_str().to_owned());
            println!("{shape} {kind:?}: {actual:?}");
            if actual.as_deref() != Some(code) {
                failures.push(format!("{shape} {kind:?}: expected {code}, got {actual:?}"));
            }
        }
    }

    let make_note = || put(ty("note"), vec![], vec![(role("note", "owner"), p.clone())]);
    let verify_count = |name: &str, actual: usize, expected: usize, errors: &mut Vec<String>| {
        println!("{name}: actual={actual}, expected={expected}");
        if actual != expected {
            errors.push(format!("{name}: {actual} != {expected}"));
        }
    };
    for (shape, reads, later, answer_note) in [
        ("put-owner-only", false, false, false),
        ("put-next-reads-note", true, false, false),
        ("put-receipt-then-stamp", false, true, false),
        ("put-receipt-then-select-note", false, false, true),
    ] {
        let (put, n) = make_note();
        let mut steps = vec![put, receipt(&p, reads.then_some(&n), None)];
        if later {
            steps.push(receipt(&p, Some(&n), None));
        }
        let statement = if answer_note {
            steps.push(select(vec![Column::Model(n)]));
            plan(&steps)
        } else {
            plan(&steps).count()
        };
        let program = build(statement);
        if later || answer_note {
            let got = program.err().map(|d| d.code().as_str().to_owned());
            println!("{shape}: {got:?}");
            if got.as_deref() != Some("query_plan_step_write_multiplies") {
                failures.push(format!("{shape}: {got:?}"));
            }
        } else {
            let program = program.unwrap();
            let result = db.write_step(&program, Default::default()).await.unwrap();
            let n = if reads { 2 } else { 1 };
            if !matches!(result,StepOutcome::Count(count) if count==n as u64) {
                failures.push(format!("{shape}: {result:?}"));
            }
            verify_count(
                shape,
                staged_live::row_count(db, "match $r isa receipt; select $r;").await,
                n,
                &mut failures,
            );
            db.execute_raw("match $r isa receipt; delete $r;", TxType::Write)
                .await?;
        }
    }
    // A later stage reading only the put result also needs every note.
    let (put_step, n) = make_note();
    let stamp = insert(
        ty("receipt"),
        vec![],
        vec![(role("receipt", "note"), n.clone())],
    )
    .0;
    let program = build(plan(&[put_step.clone(), stamp.clone()]).count()).unwrap();
    let answer = db.write_step(&program, Default::default()).await.unwrap();
    if !matches!(answer, StepOutcome::Count(2)) {
        failures.push(format!("put-note-only: {answer:?}"));
    }
    verify_count(
        "put-note-only",
        staged_live::row_count(db, "match $r isa receipt; select $r;").await,
        2,
        &mut failures,
    );
    db.execute_raw("match $r isa receipt; delete $r;", TxType::Write)
        .await?;

    let nothing = insert(
        ty("receipt"),
        vec![],
        vec![(role("receipt", "owner"), p.clone())],
    )
    .0;
    let literal = insert(
        ty("person"),
        vec![(field("person", "pid"), text("C"))],
        vec![],
    )
    .0;
    let update = action(Write::Set, &other, &note).0;
    for (name, s) in [
        (
            "put-stamp-then-owner",
            plan(&[put_step, stamp, nothing]).count(),
        ),
        (
            "literal-before-unpinned",
            plan(&[literal.clone(), update.clone()]).count(),
        ),
        ("literal-after-unpinned", plan(&[update, literal]).count()),
    ] {
        let got = build(s).err().map(|d| d.code().as_str().to_owned());
        println!("{name}: {got:?}");
        if got.as_deref() != Some("query_plan_step_write_multiplies") {
            failures.push(format!("{name}: {got:?}"));
        }
    }

    // Two different matched players are both unlinked. The subsequent
    // insert reads only the relation and must receive one row.
    db.execute_raw(r#"match $n isa note, has pid "N"; $b isa person, has pid "B"; insert $n links (peer: $b);"#,TxType::Write).await?;
    let linked = note.and(note.links(role("note", "peer"), &other));
    let unlink = linked
        .step()
        .link(&linked, role("note", "peer"), &other, true);
    let record = insert(
        ty("receipt"),
        vec![],
        vec![(role("receipt", "note"), linked)],
    )
    .0;
    let program = build(plan(&[unlink, record]).count()).unwrap();
    let answer = db.write_step(&program, Default::default()).await.unwrap();
    if !matches!(answer, StepOutcome::Count(1)) {
        failures.push(format!("unlink-two-players: {answer:?}"));
    }
    verify_count(
        "unlink-two-players",
        staged_live::row_count(db, "match $r isa receipt; select $r;").await,
        1,
        &mut failures,
    );
    verify_count(
        "remaining-peers",
        staged_live::row_count(db, "match $n isa note, links (peer: $p); select $p;").await,
        0,
        &mut failures,
    );

    // With no leading match, the put itself can supply multiple players
    // to the following insert. Check the model answer as well as the count.
    reset(db).await?;
    let (people, person) = put(
        ty("person"),
        vec![(field("person", "tag"), text("x"))],
        vec![],
    );
    let tickets = receipt(&person, None, Some(text("ticket")));
    let program = build(plan(&[people.clone(), tickets])).unwrap();
    let outcome = db.write_step(&program, Default::default()).await;
    println!("put-without-leading-match: {outcome:?}");
    if !matches!(outcome, Ok(StepOutcome::Models(ref rows)) if rows.row_count() == 2) {
        failures.push(format!("put-without-leading-match: {outcome:?}"));
    }
    verify_count(
        "put-without-leading-match",
        staged_live::row_count(
            db,
            r#"match $r isa receipt, has status "ticket"; select $r;"#,
        )
        .await,
        2,
        &mut failures,
    );

    // No column from the put survives. Projecting the empty tuple on
    // nonempty input permits precisely one independent literal insert.
    let literal_person = insert(
        ty("person"),
        vec![(field("person", "pid"), text("C"))],
        vec![],
    )
    .0;
    let program = build(plan(&[people, literal_person]).count()).unwrap();
    let answer = db.write_step(&program, Default::default()).await.unwrap();
    if !matches!(answer, StepOutcome::Count(1)) {
        failures.push(format!("put-empty-tuple: {answer:?}"));
    }
    verify_count(
        "put-empty-tuple",
        staged_live::row_count(db, r#"match $p isa person, has pid "C"; select $p;"#).await,
        1,
        &mut failures,
    );

    // A two-match put precedes each kind of write. Keep the note only
    // for stages which consume it or for a later result.
    for kind in WRITES {
        for reads_note in [false, true] {
            reset(db).await?;
            db.execute_raw(
                r#"match $n isa note; insert $n has status "old";"#,
                TxType::Write,
            )
            .await?;
            // Both notes have the player to unlink. Link uses a new player.
            db.execute_raw(r#"match $n isa note, has pid "M"; $p isa person, has pid "A"; insert $n links (peer: $p);"#,TxType::Write).await?;
            let (make, n) = make_note();
            let target = if reads_note { &n } else { &note };
            let player = if kind == Write::Link {
                get("person", "B")
            } else {
                p.clone()
            };
            let (next, result) = match kind {
                Write::Insert | Write::Put | Write::Select => {
                    let players = if reads_note {
                        vec![(role("receipt", "note"), n.clone())]
                    } else {
                        vec![(role("receipt", "owner"), p.clone())]
                    };
                    if kind == Write::Put {
                        put(ty("receipt"), vec![], players)
                    } else {
                        insert(ty("receipt"), vec![], players)
                    }
                }
                Write::Set => (
                    target.set(vec![(field("note", "status"), text("new"))]),
                    target.clone(),
                ),
                Write::Unset => (target.unset(vec![field("note", "status")]), target.clone()),
                Write::Delete => (target.delete(), target.clone()),
                Write::Link | Write::Unlink => (
                    target.step().link(
                        target,
                        role("note", "peer"),
                        &player,
                        kind == Write::Unlink,
                    ),
                    target.clone(),
                ),
            };
            let statement = if kind == Write::Select {
                plan(&[make, next, select(vec![Column::Model(result)])])
            } else {
                plan(&[make, next]).count()
            };
            let program = build(statement).unwrap();
            let answer = db.write_step(&program, Default::default()).await.unwrap();
            let expected = if reads_note { 2 } else { 1 };
            let name = format!("put-then-{kind:?}-reads-note-{reads_note}");
            let count = match answer {
                StepOutcome::Count(n) => n as usize,
                StepOutcome::Models(m) => m.row_count(),
                other => panic!("{name}: {other:?}"),
            };
            verify_count(&format!("{name} answer"), count, expected, &mut failures);
            let (query, n) = match kind {
                Write::Insert | Write::Put | Write::Select => {
                    ("match $r isa receipt; select $r;", expected)
                }
                Write::Set => (
                    r#"match $n isa note, has status "new"; select $n;"#,
                    expected,
                ),
                Write::Unset => ("match $n isa note, has status $s; select $n;", 2 - expected),
                Write::Delete => ("match $n isa note; select $n;", 2 - expected),
                Write::Link => (
                    r#"match $n isa note, links (peer: $p); $p has pid "B"; select $n;"#,
                    expected,
                ),
                Write::Unlink => (
                    r#"match $n isa note, links (peer: $p); $p has pid "A"; select $n;"#,
                    2 - expected,
                ),
            };
            verify_count(
                &name,
                staged_live::row_count(db, query).await,
                n,
                &mut failures,
            );
        }
    }
    for clear in [true, false] {
        for kind in WRITES {
            // Deleting the pinned person also deletes its last-player relations.
            // Reseed each cell, so idempotent writes cannot hide an extra answer row.
            reset(db).await?;
            let first = if clear {
                p.unset(vec![field("person", "tag")])
            } else {
                note.step().link(&note, role("note", "peer"), &p, true)
            };
            let (next, result) = action(kind, &p, &note);
            let statement = if kind == Write::Select {
                plan(&[first, next, select(vec![Column::Model(result)])])
            } else {
                plan(&[first, next]).count()
            };
            let program = build(statement).unwrap();
            let result = db.write_step(&program, Default::default()).await;
            let name = format!("{}-then-{kind:?}", if clear { "clear" } else { "unlink" });
            let ok = matches!(&result, Ok(StepOutcome::Count(1)))
                || matches!(&result,Ok(StepOutcome::Models(m)) if m.row_count()==1);
            if !ok {
                failures.push(format!("{name}: {result:?}"));
            }
            let (query, count) = match kind {
                Write::Insert | Write::Put | Write::Select => {
                    ("match $r isa receipt; select $r;", 1)
                }
                Write::Set => (r#"match $p isa person, has status "new"; select $p;"#, 1),
                Write::Unset => ("match $p isa person, has status $s; select $p;", 0),
                Write::Delete => ("match $p isa person; select $p;", 1),
                Write::Link => ("match $n isa note, links (peer: $p); select $n;", 1),
                Write::Unlink => ("match $n isa note, links (peer: $p); select $n;", 0),
            };
            verify_count(
                &name,
                staged_live::row_count(db, query).await,
                count,
                &mut failures,
            );
        }
    }
    // A created note is a real input to both receipt stages. Sorting
    // between them must neither truncate their writes nor narrow the result.
    for (name, second, sorted, models) in [
        ("created-receipts-models", false, false, true),
        ("created-receipts-count", false, false, false),
        ("created-receipts-two", true, false, false),
        ("created-receipts-sorted", true, true, false),
    ] {
        reset(db).await?;
        let (make, n) = insert(
            ty("note"),
            vec![(field("note", "pid"), other.field(attr("pid")))],
            vec![(role("note", "owner"), other.clone())],
        );
        let ticket = || {
            insert(
                ty("receipt"),
                vec![],
                vec![(role("receipt", "note"), n.clone())],
            )
            .0
        };
        let mut steps = vec![
            cross(&other, &p),
            make,
            other.unset(vec![field("person", "tag")]),
            ticket(),
        ];
        if sorted {
            steps.push(
                p.step()
                    .sort(vec![(p.field(attr("pid")), OrderDirection::Ascending)]),
            );
        }
        if second {
            steps.push(ticket());
        }
        let statement = plan(&steps);
        let program = build(if models { statement } else { statement.count() }).unwrap();
        let outcome = db.write_step(&program, Default::default()).await.unwrap();
        let rows = match outcome {
            StepOutcome::Models(m) => m.row_count(),
            StepOutcome::Count(n) => n as usize,
            o => panic!("{name}: {o:?}"),
        };
        assert_eq!(rows, 2, "{name}");
        let durable = staged_live::row_count(db, "match $r isa receipt; select $r;").await;
        assert_eq!(durable, if second { 4 } else { 2 }, "{name}");
        println!("{name}: returned={rows} receipts={durable}");
    }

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
                _ => (make_note().0, p.clone()),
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
            let outcome = db.write_step(&program, Default::default()).await.unwrap();
            let rows = match outcome {
                StepOutcome::Models(m) => m.row_count(),
                StepOutcome::Count(n) => n as usize,
                o => panic!("{o:?}"),
            };
            assert_eq!(
                rows,
                if expander == "put" && terminal == "count" {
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
    reset(db).await?;
    let (people, who) = put(
        ty("person"),
        vec![(field("person", "tag"), text("x"))],
        vec![],
    );
    let stamp = receipt(&who, None, Some(who.field(attr("tag"))));
    let mixed = plan(&[people.clone(), receipt(&who, None, None), stamp.clone()]).count();
    assert_eq!(
        build(mixed).err().unwrap().code().as_str(),
        "query_plan_step_write_multiplies"
    );
    let answer = db
        .write_step(
            &build(plan(&[people, stamp]).count()).unwrap(),
            Default::default(),
        )
        .await
        .unwrap();
    assert!(matches!(answer, StepOutcome::Count(3)));
    assert_eq!(
        staged_live::row_count(db, "match $r isa receipt; select $r;").await,
        3
    );
    println!("put-field: 3 receipts; mixed: query_plan_step_write_multiplies");

    reset(db).await?;
    db.execute_raw(
        r#"match $b isa person, has pid "B"; insert $n isa note, has pid "O", links (owner: $b);"#,
        TxType::Write,
    )
    .await?;
    let (make, _) = put(
        ty("note"),
        vec![],
        vec![(role("note", "owner"), other.clone())],
    );
    let s = plan(&[
        make.sort(vec![(other.field(attr("pid")), OrderDirection::Ascending)])
            .limit(1),
        receipt(&other, None, None),
    ])
    .count();
    let answer = db
        .write_step(&build(s).unwrap(), Default::default())
        .await
        .unwrap();
    assert!(matches!(answer, StepOutcome::Count(1)));
    assert_eq!(
        staged_live::row_count(db, "match $r isa receipt; select $r;").await,
        1
    );
    println!("put-window: 1 receipt");

    reset(db).await?;
    let (make, who) = put(
        ty("person"),
        vec![(field("person", "pid"), text("A"))],
        vec![],
    );
    let step = plan(&[
        make.limit(1),
        receipt(&who, None, Some(who.field(attr("tag")))),
    ])
    .count();
    let outcome = db
        .write_step(&build(step).unwrap(), Default::default())
        .await
        .unwrap();
    assert!(matches!(outcome, StepOutcome::Count(1)));
    assert_eq!(
        staged_live::row_count(db, r#"match $r isa receipt, has status "x"; select $r;"#).await,
        1
    );
    println!("put-limit-field: one receipt with the first of two tags");
    for (name, step, expected) in {
        let (make, who) = put(
            ty("person"),
            vec![(field("person", "tag"), text("x"))],
            vec![],
        );
        let tag_sorted = make.sort(vec![(who.field(attr("tag")), OrderDirection::Ascending)]);
        [
            (
                "put-limit-created",
                plan(&[make.clone().limit(1), receipt(&who, None, None)]).count(),
                1,
            ),
            (
                "put-offset-unit",
                plan(&[
                    make.offset(1),
                    insert(
                        ty("person"),
                        vec![(field("person", "pid"), text("C"))],
                        vec![],
                    )
                    .0,
                ])
                .count(),
                0,
            ),
            ("put-hidden-sort-count", tag_sorted.clone().count(), 2),
            ("put-hidden-sort-first", tag_sorted.clone().first(), 1),
            ("put-hidden-sort-limit", tag_sorted.limit(3).count(), 2),
        ]
    } {
        reset(db).await?;
        let program = build(step).unwrap();
        let answer = db.write_step(&program, Default::default()).await.unwrap();
        let actual = match answer {
            StepOutcome::Models(m) => m.row_count(),
            StepOutcome::Count(n) => n as usize,
            o => panic!("{o:?}"),
        };
        assert_eq!(actual, expected, "{name}");
        assert_eq!(
            staged_live::row_count(db, "match $r isa receipt; select $r;").await,
            usize::from(name == "put-limit-created")
        );
        assert_eq!(
            staged_live::row_count(db, "match $p isa person; select $p;").await,
            2
        );
        println!("{name}: {actual}");
    }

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
    assert!(failures.is_empty(), "{}", failures.join("\n"));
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
    for (i, (domain, a, b, lookup, literal, matches)) in [
        (
            "datetime-tz",
            "2026-01-01T09:00:00+01:00",
            "2026-01-01T08:00:00Z",
            "2026-01-01T08:00:00Z",
            V::DateTimeTz("2026-01-01T08:00:00Z".parse().unwrap()),
            2,
        ),
        (
            "double",
            "0.0",
            "-0.0",
            "0.0",
            V::Double(CanonicalDouble::new(0.0).unwrap()),
            2,
        ),
        (
            "decimal",
            "1.0dec",
            "2.0dec",
            "1.00dec",
            V::Decimal(DecimalValue::new("1.00").unwrap()),
            1,
        ),
        (
            "string",
            r#""x""#,
            r#""X""#,
            r#""x""#,
            V::String(CanonicalString::new("x").unwrap()),
            1,
        ),
        ("integer", "1", "2", "1", V::Long(1), 1),
        ("boolean", "true", "false", "true", V::Boolean(true), 1),
        (
            "date",
            "2026-01-01",
            "2026-01-02",
            "2026-01-01",
            V::Date("2026-01-01".parse().unwrap()),
            1,
        ),
        (
            "datetime",
            "2026-01-01T08:00:00",
            "2026-01-01T08:00:01",
            "2026-01-01T08:00:00",
            V::DateTime("2026-01-01T08:00:00".parse().unwrap()),
            1,
        ),
        (
            "duration",
            "P1M",
            "P30D",
            "P1M",
            V::Duration("P1M".parse().unwrap()),
            1,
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
        let raw = format!("match $a isa {owner}, has {field_name} $k; $k == {lookup}; select $a;");
        assert_eq!(staged_live::row_count(db, &raw).await, matches, "{domain}");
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
        assert_eq!(
            matches!(
                k.step().record().unwrap().result,
                type_bridge_contract::query_steps::StepResult::Optional(_)
            ),
            matches == 1
        );
        let p = get("person", "A");
        let s = plan(&[cross(&p, &k), receipt(&p, None, None), k.delete()]).count();
        let program = s.record().and_then(|r| StepProgram::new(registry, r));
        if matches == 1 {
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
        println!("key {domain}: comparison={matches} durable receipts={count}");
        assert_eq!(count, usize::from(matches == 1));
        db.execute_raw("match $r isa receipt; delete $r;", TxType::Write)
            .await?;
    }
    Ok(())
}
