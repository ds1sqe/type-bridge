//! Twelve binding chain/star query against the runner-owned database.
mod step_queries;

use models::*;
use serde_json::json;
use std::sync::{Arc, Mutex};
use step_queries::step_join;
use type_bridge::step::{
    Binding, IntoPlan, Read, RowStage, Selected, collect, count, plan, select,
};
use type_bridge::{ConnectionOptions, Database, QueryExecutionResourceLimits};
use type_bridge_orm::{debug, execution_program::ExplainedStep};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn friendship_player_identifier(item: &Friendship) -> &Identifier {
    match item.participant() {
        FriendshipParticipantPlayer::Employee(player) => {
            player.identifier().expect("nested player retains its key")
        }
        FriendshipParticipantPlayer::Person(player) => {
            player.identifier().expect("nested player retains its key")
        }
    }
}
fn relay_player_identifier(item: &Relay) -> &Identifier {
    match item.edge() {
        RelayEdgePlayer::Friendship(player) => {
            player.identifier().expect("nested player retains its key")
        }
    }
}

type Tuples = Selected<(PersonFamily, Employment), Read, AppSchema>;

/// Compare the executed program and provider calls with the offline explanation.
async fn check_trace(db: &Database<AppSchema>, tuples: Tuples, has_rows: bool) -> Result<()> {
    let explained = tuples.explain()?;
    let events = Arc::new(Mutex::new((Vec::new(), Vec::new())));
    let captured = Arc::clone(&events);
    debug::set_listener(Some(Arc::new(move |event| {
        let (programs, statements) = &mut *captured.lock().unwrap();
        match event.name.as_str() {
            "type_bridge.plan.program" => {
                programs.push(event.fields["program"].as_str().unwrap().to_owned())
            }
            "type_bridge.io.provider.statement" => {
                statements.push(event.fields["statement"].as_str().unwrap().to_owned())
            }
            _ => {}
        }
    })));
    let rows = db.read(tuples).await?;
    debug::set_listener(None);
    assert_eq!(!rows.is_empty(), has_rows);
    let (programs, statements) = &*events.lock().unwrap();
    assert_eq!(
        programs,
        &[String::from_utf8(explained.canonical_bytes()?)?]
    );

    let [ExplainedStep::Bound { plan, .. }, hydrations @ ..] = explained.steps.as_slice() else {
        panic!("expected a bound selection");
    };
    assert_eq!(plan.statements.len(), 1);
    let mut expected = plan.statements.clone();
    let mut columns = Vec::new();
    for step in hydrations {
        let ExplainedStep::DeferredProgram { template, .. } = step else {
            panic!("expected deferred hydration");
        };
        assert_eq!(template["kind"], "iid_hydration");
        assert_eq!(template["source_plan"], 0);
        columns.push(template["source_column"].as_u64().unwrap());
        // Each nonempty chunk dispatches the template once.
        let text = template["typeql"].as_str().unwrap();
        let chunks = statements.iter().filter(|s| *s == text).count();
        assert_eq!(chunks > 0, has_rows);
        expected.extend(std::iter::repeat_n(text.to_owned(), chunks));
    }
    columns.sort_unstable();
    assert_eq!(columns, [0, 1]);
    assert_eq!(statements, &expected);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let db = Database::connect(
        ConnectionOptions::new(
            std::env::var("TYPEDB_ADDRESS")?,
            std::env::var("TYPE_BRIDGE_COMPLEX_DATABASE")?,
        )
        .credentials("admin", "password")
        .http_port(std::env::var("TYPEDB_HTTP_PORT")?.parse()?),
    )
    .await?
    .with_schema(SCHEMA)?;
    if let Ok(raw) = std::env::var("TYPE_BRIDGE_COMPLEX_RAW_QUERY") {
        println!(
            "{}",
            db.execute_query(&raw, type_bridge::raw::TransactionKind::Read)
                .await?
        );
        db.close()?;
        return Ok(());
    }
    let size: u64 = std::env::var("TYPE_BRIDGE_COMPLEX_SIZE")?.parse()?;
    let model_count: u64 = std::env::var("TYPE_BRIDGE_COMPLEX_MODEL_COUNT")?.parse()?;
    let party_ids: Vec<String> = std::env::var("TYPE_BRIDGE_COMPLEX_MODEL_IDS")?
        .split(',')
        .map(str::to_owned)
        .collect();
    let limit = model_count + 1;
    if std::env::var("TYPE_BRIDGE_COMPLEX_WIDTH").is_err() {
        // An abstract entity and an abstract relation read their subtypes, as
        // roots, as role players and as group keys.
        macro_rules! abstract_case {
            ($model:ident, $prefix:literal, $edge:ident, $role:ident, $nested_id:ident) => {{
                let mut expected = if $prefix == "P" {
                    party_ids.clone()
                } else {
                    (1..=model_count)
                        .map(|i| format!("{}{i:04}", $prefix))
                        .collect::<Vec<_>>()
                };
                expected.sort();
                let sorted = $model::all().sort($model::IDENTIFIER);
                let rows = db.read(sorted.clone().limit(limit)).await?;
                assert_eq!(
                    rows.iter()
                        .map(|x| x.identifier().value())
                        .collect::<Vec<_>>(),
                    expected.iter().map(String::as_str).collect::<Vec<_>>()
                );
                assert_eq!(
                    db.read(sorted.clone().first())
                        .await?
                        .unwrap()
                        .identifier()
                        .value(),
                    &expected[0]
                );
                let one = db.read($model::get(expected[0].as_str()).one()).await?;
                assert_eq!(one.identifier().value(), &expected[0]);
                assert_eq!(
                    db.read($model::all().where_iid(one.iid()).one()).await?,
                    one
                );
                assert_eq!(db.read($model::all().count()).await?, model_count);
                assert!(db.read($model::all().exists()).await?);
                let mut tx = db.read_transaction().await?;
                let page = tx.stage(sorted.limit(limit))?;
                let total = tx.stage($model::all().count())?;
                tx.commit().await?;
                assert_eq!(page.result()?.len() as u64, model_count);
                assert_eq!(total.result()?, model_count);
                let groups = db
                    .read(
                        $model::all()
                            .group_by($model::IDENTIFIER)
                            .reduce((count(),)),
                    )
                    .await?;
                assert_eq!(groups.len() as u64, model_count);
                let root = $model::all();
                let edge = $edge::where_($edge::$role.eq(&root));
                assert_eq!(db.read(edge.clone().count()).await?, model_count);
                let nested = db.read(edge.clone().limit(limit)).await?;
                assert_eq!(nested.len() as u64, model_count);
                for item in nested {
                    assert!(expected.contains($nested_id(&item).value()));
                }
                let groups = db.read(edge.group_by(&root).reduce((count(),))).await?;
                assert_eq!(groups.len() as u64, model_count);
                assert!(groups.iter().all(|(_, (n,))| *n == 1));

                // Collecting players leaves one row per relation. Count those
                // relations in the same snapshot, without the page window.
                let relations = $edge::all();
                let players = $model::all().where_($edge::$role.of(&relations));
                let collected = select((&relations, collect(&players)));
                let mut tx = db.read_transaction().await?;
                let page = tx.stage(collected.limit(limit))?;
                let total = tx.stage(relations.count())?;
                tx.commit().await?;
                assert_eq!(total.result()?, model_count);
                let page = page.result()?;
                assert_eq!(page.len() as u64, model_count);
                let mut ids = page
                    .iter()
                    .flat_map(|(_, items)| items.iter().map(|x| x.identifier().value().to_owned()))
                    .collect::<Vec<_>>();
                ids.sort();
                assert_eq!(ids, expected);
            }};
        }
        abstract_case!(
            Party,
            "P",
            Friendship,
            PARTICIPANT,
            friendship_player_identifier
        );
        abstract_case!(Association, "F", Relay, EDGE, relay_player_identifier);
    }
    let width: u32 = std::env::var("TYPE_BRIDGE_COMPLEX_WIDTH")
        .unwrap_or_else(|_| "12".into())
        .parse()?;
    let (person, employment, joined) = step_join(width);
    let roots = plan((joined.clone(), person.clone()));
    // Sort the joined rows by both bindings before selecting the tuple.
    let tuples = |person: &Binding<PersonFamily>| {
        let sorted = joined
            .clone()
            .sort((person.identifier(), employment.note()));
        plan((sorted, select((person, &employment))))
    };
    let rows = db.read(tuples(&person).limit(limit)).await?;
    let first = db.read(tuples(&person).first()).await?;
    if width == 2 && size == 16 {
        let limited = db.with_limits(QueryExecutionResourceLimits {
            statements: Some(1),
            ..Default::default()
        });
        let error = limited
            .read(tuples(&person).limit(2))
            .await
            .expect_err("the two model columns need hydration");
        assert_eq!(error.code().as_str(), "statement_count_limit");
    }
    let encode = |pair: &(PersonFamily, Employment)| {
        json!([pair.0.identifier().value(), pair.1.note().unwrap().value()])
    };
    let offset_rows = db.read(tuples(&person).offset(1).limit(1)).await?;
    assert_eq!(
        offset_rows.iter().map(encode).collect::<Vec<_>>(),
        rows.iter().skip(1).take(1).map(encode).collect::<Vec<_>>()
    );
    // Each matching person answers one tuple, so the root count is also
    // the distinct person count for this fixture.
    let mut tx = db.read_transaction().await?;
    let page = tx.stage(roots.clone().sort(person.identifier()).offset(1).limit(1))?;
    let total = tx.stage(roots.clone().count())?;
    let exists = tx.stage(roots.exists())?;
    tx.commit().await?;
    let total = total.result()?;
    let page = page.result()?;
    assert_eq!(
        page.iter()
            .map(|item| item.identifier().value())
            .collect::<Vec<_>>(),
        rows.iter()
            .skip(1)
            .take(1)
            .map(|row| row.0.identifier().value())
            .collect::<Vec<_>>()
    );
    assert_eq!(total, rows.len() as u64);
    let grouped = db
        .read(plan((
            joined.clone(),
            person
                .clone()
                .group_by(Person::IDENTIFIER)
                .reduce((count(),)),
        )))
        .await?;
    let mut actual_groups = grouped
        .iter()
        .map(|(key, (count,))| (key.as_str(), *count))
        .collect::<Vec<_>>();
    let mut expected_groups = rows
        .iter()
        .map(|row| (row.0.identifier().value().as_str(), 1_u64))
        .collect::<Vec<_>>();
    actual_groups.sort();
    expected_groups.sort();
    assert_eq!(actual_groups, expected_groups);
    let abstract_count = db.read(Party::all()).await?.len();
    assert_eq!(abstract_count as u64, db.read(Party::all().count()).await?);
    let tagged = Party::where_(Party::TAG.eq("a").and(Party::TAG.eq("z")));
    let tagged_count = db.read(tagged.clone().count()).await?;
    assert_eq!(db.read(tagged.clone()).await?.len() as u64, tagged_count);
    assert_eq!(db.read(tagged.clone().exists()).await?, tagged_count > 0);
    let first_tagged = db
        .read(tagged.where_(Party::IDENTIFIER.eq("P0002")).first())
        .await?;
    assert_eq!(first_tagged.is_some(), size >= 2);
    if matches!(width, 2 | 10) {
        check_trace(&db, tuples(&person).limit(limit), !rows.is_empty()).await?;
        let absent = person
            .clone()
            .where_(Person::IDENTIFIER.eq("absent-from-fixture"));
        check_trace(&db, tuples(&absent).limit(limit), false).await?;
    }
    println!(
        "{}",
        json!({
            "page_id": page.first().map(|row| row.identifier().value()),
            "groups": actual_groups,
            "rows": rows.iter().map(encode).collect::<Vec<_>>(), "first": first.as_ref().map(encode),
            "count": total, "exists": exists.result()?,
            "abstract_count": abstract_count, "tagged_count": tagged_count,
        })
    );
    db.close()?;
    Ok(())
}
