//! Twelve binding chain/star query against the runner-owned database.
mod step_queries;

use models::*;
// The reads below that have no step spelling yet use the legacy session.
use models::__legacy::*;
use serde_json::json;
use step_queries::step_join;
use type_bridge::__legacy::{PageOptions, RowsOptions, aggregate};
use type_bridge::step::{RowStage, count, plan};
use type_bridge::value::Text;
use type_bridge::{ConnectionOptions, Database};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn friendship_player_identifier(item: &Friendship) -> &Identifier {
    match item.participant() {
        FriendshipParticipantPlayer::Employee(player) => player.identifier().expect("nested player retains its key"),
        FriendshipParticipantPlayer::Person(player) => player.identifier().expect("nested player retains its key"),
    }
}
fn relay_player_identifier(item: &Relay) -> &Identifier {
    match item.edge() {
        RelayEdgePlayer::Friendship(player) => player.identifier().expect("nested player retains its key"),
    }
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
    // An abstract model has no `exact()`: Rust refuses it at compile time.
    let mut s = db.query();
    let size: u64 = std::env::var("TYPE_BRIDGE_COMPLEX_SIZE")?.parse()?;
    let model_count: u64 = std::env::var("TYPE_BRIDGE_COMPLEX_MODEL_COUNT")?.parse()?;
    let party_ids: Vec<String> = std::env::var("TYPE_BRIDGE_COMPLEX_MODEL_IDS")?.split(',').map(str::to_owned).collect();
    let limit = model_count + 1;
    if std::env::var("TYPE_BRIDGE_COMPLEX_WIDTH").is_err() {
        // An abstract entity and an abstract relation read their subtypes, as
        // roots, as role players and as group keys.
        macro_rules! abstract_case {
            ($model:ident, $prefix:literal, $edge:ident, $role:ident, $nested_id:ident) => {{
                let mut expected = if $prefix == "P" { party_ids.clone() } else { (1..=model_count).map(|i| format!("{}{i:04}", $prefix)).collect::<Vec<_>>() };
                expected.sort();
                let sorted = $model::all().sort($model::IDENTIFIER);
                let rows = db.read(sorted.clone().limit(limit)).await?;
                assert_eq!(rows.iter().map(|x| x.identifier().value()).collect::<Vec<_>>(), expected.iter().map(String::as_str).collect::<Vec<_>>());
                assert_eq!(db.read(sorted.clone().first()).await?.unwrap().identifier().value(), &expected[0]);
                let one = db.read($model::get(expected[0].as_str()).one()).await?;
                assert_eq!(one.identifier().value(), &expected[0]);
                assert_eq!(db.read($model::all().where_iid(one.iid()).one()).await?, one);
                assert_eq!(db.read($model::all().count()).await?, model_count);
                assert!(db.read($model::all().exists()).await?);
                let mut tx = db.read_transaction().await?;
                let page = tx.stage(sorted.limit(limit))?;
                let total = tx.stage($model::all().count())?;
                tx.commit().await?;
                assert_eq!(page.result()?.len() as u64, model_count);
                assert_eq!(total.result()?, model_count);
                let groups = db.read($model::all().group_by($model::IDENTIFIER).reduce((count(),))).await?;
                assert_eq!(groups.len() as u64, model_count);
                let root = $model::all();
                let edge = $edge::where_($edge::$role.eq(&root));
                assert_eq!(db.read(edge.clone().count()).await?, model_count);
                let nested = db.read(edge.limit(limit)).await?;
                assert_eq!(nested.len() as u64, model_count);
                for item in nested { assert!(expected.contains($nested_id(&item).value())); }
                // No step spelling groups by a model, or collects the players
                // of a row's relation, yet.
                let root = s.subtypes::<$model>();
                let edge = s.exact::<$edge>();
                let link = edge.role($edge::$role).links(root);
                assert_eq!(s.select(edge).matching(root).where_all([link.clone()]).group_by(root).reduce((aggregate::count(edge),)).await?.len() as u64, model_count);
                let collections = s.select((edge, root.collect())).where_all([link]).page_by(edge, PageOptions::new(model_count + 1).include_total(true)).await?;
                assert_eq!(collections.total(), Some(model_count));
                let mut ids = collections.items().iter().flat_map(|(_, items)| items.iter().map(|x| x.identifier().value().to_owned())).collect::<Vec<_>>();
                ids.sort(); assert_eq!(ids, expected);
            }};
        }
        abstract_case!(Party, "P", Friendship, PARTICIPANT, friendship_player_identifier);
        abstract_case!(Association, "F", Relay, EDGE, relay_player_identifier);
    }
    let p = s.subtypes::<Person>();
    let c = s.exact::<Company>();
    let d = s.exact::<Department>();
    let j = s.exact::<Project>();
    let t = s.exact::<Task>();
    let o = s.exact::<Office>();
    let e = s.exact::<Employment>();
    let m = s.exact::<Membership>();
    let a = s.exact::<Assignment>();
    let x = s.exact::<ProjectTask>();
    let l = s.exact::<Located>();
    let z = s.exact::<CompanyOffice>();
    let width: u32 = std::env::var("TYPE_BRIDGE_COMPLEX_WIDTH")
        .unwrap_or_else(|_| "12".into())
        .parse()?;
    // Rust sorts a binding's rows, not a selection's: the sorted tuple rows,
    // their first and their offset stay on the legacy session.
    let mut query = s.select((p, e)).where_all([
        e.role(Employment::WORKER).links(p),
        p.field(Person::TAG).eq(Tag::new("a")?),
        p.field(Person::TAG).eq(Tag::new("z")?),
        p.field(Person::SCORE).ge(20_i64),
        e.field(Employment::NOTE).is_present(),
    ]);
    query = query.where_all([e.field(Employment::NOTE).starts_with(Text::new("cross-")?).not()]);
    query = query.where_all([p.identifier().starts_with("P").or(p.identifier().starts_with("W"))]);
    if width >= 4 {
        query = query.matching(c).matching(m).where_all([
            e.role(Employment::EMPLOYER).links(c),
            m.role(Membership::MEMBER).links(p),
            c.field(Company::IDENTIFIER)
                .starts_with(Text::new("C")?),
        ]);
    }
    if width >= 6 {
        query = query.matching(d).matching(l).where_all([
            m.role(Membership::DEPARTMENT).links(d),
            l.role(Located::DEPARTMENT).links(d),
            d.field(Department::BLOCKED).eq(true).not(),
        ]);
    }
    if width >= 8 {
        query = query.matching(o).matching(z).where_all([
            l.role(Located::OFFICE).links(o),
            z.role(CompanyOffice::COMPANY).links(c),
            z.role(CompanyOffice::OFFICE).links(o),
            o.field(Office::SITE).contains(Text::new("north")?),
        ]);
    }
    if width >= 10 {
        query = query.matching(a).matching(j).where_all([
            a.role(Assignment::WORKER).links(p),
            a.role(Assignment::PROJECT).links(j),
            j.field(Project::PRIORITY).ge(1_i64),
            p.field(Person::SCORE)
                .ge_field(j.field(Project::PRIORITY)),
        ]);
    }
    if width >= 12 {
        query = query.matching(x).matching(t).where_all([
            x.role(ProjectTask::PROJECT).links(j),
            x.role(ProjectTask::TASK).links(t),
            t.field(Task::DONE).eq(false).or(t
                .field(Task::IDENTIFIER)
                .starts_with(Text::new("T0008")?)),
        ]);
    }
    let sort = p.field(Person::IDENTIFIER).asc();
    let rows = query
        .sort(sort)
        .sort(e.field(Employment::NOTE).asc())
        .rows(RowsOptions::new(limit))
        .await?;
    let first = query.sort(sort).first().await?;
    let encode = |pair: &(PersonFamily, Employment)| {
        json!([pair.0.identifier().value(), pair.1.note().unwrap().value()])
    };
    let offset_rows = query
        .sort(p.field(Person::IDENTIFIER).asc())
        .rows(RowsOptions::new(1).offset(1))
        .await?;
    assert_eq!(
        offset_rows.iter().map(encode).collect::<Vec<_>>(),
        rows.iter().skip(1).take(1).map(encode).collect::<Vec<_>>()
    );
    let (person, joined) = step_join(width);
    // A joined plan writes in Rust, so the join's reads run in a write
    // transaction that writes nothing.
    let mut tx = db.write_transaction().await?;
    let page = tx.stage(plan((joined.clone(), person.clone().sort(Person::IDENTIFIER).offset(1).limit(1))))?;
    let total = tx.stage(plan((joined.clone(), person.clone())).count())?;
    tx.commit().await?;
    let page = page.result()?;
    assert_eq!(
        page.iter().map(|item| item.identifier().value()).collect::<Vec<_>>(),
        rows.iter().skip(1).take(1).map(|row| row.0.identifier().value()).collect::<Vec<_>>()
    );
    assert_eq!(total.result()?, rows.len() as u64);
    let grouped = db
        .write(plan((joined, person.group_by(Person::IDENTIFIER).reduce((count(),)))))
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
    let first_tagged = db.read(tagged.where_(Party::IDENTIFIER.eq("P0002")).first()).await?;
    assert_eq!(first_tagged.is_some(), size >= 2);
    println!(
        "{}",
        json!({
            "page_id": page.first().map(|row| row.identifier().value()),
            "groups": actual_groups,
            "rows": rows.iter().map(encode).collect::<Vec<_>>(), "first": first.as_ref().map(encode),
            // No step spelling counts the distinct models of one column of a
            // tuple read yet.
            "count": query.count_by(p).await?, "exists": query.exists_by(p).await?,
            "abstract_count": abstract_count, "tagged_count": tagged_count,
        })
    );
    db.close()?;
    Ok(())
}
