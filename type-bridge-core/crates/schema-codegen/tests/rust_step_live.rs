//! Generated step plans against a live TypeDB (TYPEDB_ADDRESS /
//! TYPEDB_HTTP_PORT): multi-valued inserts, decimal averages, families as
//! role players, the shop's vector embedding (TypeDB 3.16). Run it
//! explicitly with `-- --ignored`.

use std::fs;
use std::path::Path;

use type_bridge_schema_codegen::RustEmitter;

mod support;
use support::{Stage, cargo_with_env, write_package};

const SOURCE: &str = "format: typebridge.schema/v2
attributes:
  person-id: { value: string }
  nickname: { value: string }
  tag: { value: string }
  balance: { value: decimal }
  title: { value: string }
  subtitle: { value: string }
  score: { value: integer }
  starts: { value: datetime-tz }
entities:
  person:
    owns:
      person-id: { key: true }
      nickname: { card: { min: 0, max: 5 } }
      tag: { card: { min: 1, max: 3 } }
      balance: { card: { min: 0, max: 1 } }
  employee:
    sub: person
  company:
    owns:
      person-id: { key: true }
  appointment:
    owns:
      starts: { key: true }
  document:
    abstract: true
    owns:
      title: { key: true }
      nickname: {}
      score: {}
  report:
    sub: document
    owns:
      subtitle: { card: 1 }
      tag: { card: { min: 1, max: 3 } }
  memo:
    sub: document
  letter:
    sub: memo
relations:
  ownership:
    relates:
      owner: { card: 1 }
      owned: { card: 1 }
plays:
  company:
    ownership:
      owner: {}
  person:
    ownership:
      owner: {}
  document:
    ownership:
      owned: {}
functions:
  qualifying-score:
    parameters:
      - { name: document, type: document }
      - { name: minimum, type: integer }
    returns: { scalar: integer }
    body:
      typeql: |-
        match
          $document has score $attribute;
          let $score = $attribute;
          $score >= $minimum;
        return first $score;
  top-score:
    parameters: []
    returns: { scalar: integer }
    body:
      typeql: |-
        match $d isa document, has score $s;
        return max($s);
  first-score:
    parameters: []
    returns: { scalar: integer }
    body:
      typeql: |-
        match
          $d isa document, has score $attribute;
          let $score = $attribute;
        return first $score;
  score-count:
    parameters:
      - { name: document, type: document }
    returns: { scalar: integer }
    body:
      typeql: |-
        match $document has score $score;
        return count;
";
const DEFINE: &str = "define attribute person-id, value string; attribute nickname, value string; \
    attribute tag, value string; attribute balance, value decimal; attribute title, value string; \
    attribute subtitle, value string; attribute starts, value datetime-tz; attribute score, value integer; \
    entity person, owns person-id @key, owns nickname @card(0..5), owns tag @card(1..3), \
    owns balance @card(0..1), plays ownership:owner; \
    entity employee sub person; entity company, owns person-id @key, plays ownership:owner; \
    entity appointment, owns starts @key; entity document @abstract, owns title @key, owns nickname, owns score, plays ownership:owned; \
    entity report sub document, owns subtitle @card(1..1), owns tag @card(1..3); \
    entity memo sub document; entity letter sub memo; \
    relation ownership, relates owner @card(1..1), relates owned @card(1..1); \
    fun qualifying-score($document: document, $minimum: integer) -> integer: \
    match $document has score $attribute; let $score = $attribute; $score >= $minimum; return first $score; \
    fun top-score() -> integer: match $d isa document, has score $s; return max($s); \
    fun first-score() -> integer: match $d isa document, has score $attribute; let $score = $attribute; return first $score; \
    fun score-count($document: document) -> integer: match $document has score $score; return count;";
const PROFILE: &str = "typedb-3.13.6/v1";

/// What every consumer shares: the connection and the proxy route.
const PRELUDE: &str = r##"use models::*;
use type_bridge::raw::TransactionKind;

fn options() -> type_bridge::ConnectionOptions {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1729".into());
    let port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let name = std::env::var("TB_STEP_LIVE_DATABASE")
        .unwrap_or_else(|_| format!("type_bridge_step_live_{}", std::process::id()));
    let name = std::env::args().nth(1).map_or(name.clone(), |case| format!("{name}_{case}"));
    type_bridge::ConnectionOptions::new(address, name).http_port(port.parse().unwrap())
}

async fn proxy(db: &type_bridge::Database<AppSchema>) -> type_bridge::Result<type_bridge::Connection<AppSchema>> {
    limited_proxy(db, None, None).await
}

async fn limited_proxy(
    db: &type_bridge::Database<AppSchema>,
    server: Option<type_bridge::QueryLimits>,
    client: Option<type_bridge::QueryLimits>,
) -> type_bridge::Result<type_bridge::Connection<AppSchema>> {
    let declared = type_bridge_contract::schema::decode_declared_schema(include_bytes!("declared.json")).unwrap();
    let policy = staged_live::LivePolicy { vouch: true, query_limits: server, ..Default::default() };
    let proxy = staged_live::proxy_with(db.database_name(), policy, false, declared, "rust-step-live").await;
    let mut policy = type_bridge::ProxyConnectionPolicy::with_exchange(
        router_exchange::RouterExchange(proxy.router),
    );
    if let Some(limits) = client {
        policy = policy.query_limits(limits)?;
    }
    let remote = type_bridge::ProxyDatabase::connect(policy).await?.with_schema(SCHEMA)?;
    Ok(type_bridge::Connection::Proxy(remote))
}
"##;

const CONSUMER: &str = r##"
fn values<T>(values: &[T], value: impl Fn(&T) -> &String) -> Vec<String> {
    let mut values: Vec<_> = values.iter().map(|v| value(v).clone()).collect();
    values.sort();
    values
}

async fn run(db: &type_bridge::Database<AppSchema>) -> type_bridge::Result<()> {
    let ada: Person = db
        .write(Person::insert("p1", ["t1", "t2"]).nickname(["Ada", "Countess"]).one())
        .await?;
    assert_eq!(values(ada.nickname(), |v| v.value()), ["Ada", "Countess"]);
    assert_eq!(values(ada.tag(), |v| v.value()), ["t1", "t2"]);
    let read = db.read(Person::get("p1").one()).await?;
    assert_eq!(values(read.nickname(), |v| v.value()), ["Ada", "Countess"]);
    assert_eq!(values(read.tag(), |v| v.value()), ["t1", "t2"]);

    // An optional list may be empty; a required one may not.
    let quiet: Person = db
        .write(Person::insert("p2", ["t3"]).nickname(Vec::<String>::new()).one())
        .await?;
    assert!(quiet.nickname().is_empty());
    let refused = db
        .write(Person::insert("p3", Vec::<String>::new()))
        .await
        .expect_err("an empty required list is refused");
    assert_eq!(refused.code().as_str(), "missing_required_field");
    assert_eq!(
        format!("{:?}", refused.path()),
        r#"[Identifier("entity:person"), Identifier("person:tag")]"#
    );
    assert!(db.read(Person::get("p3")).await?.is_empty(), "nothing was sent");

    // A decimal's mean and median are decimals.
    db.write(Person::get("p1").set(Person::BALANCE, Decimal::try_new("10.5").unwrap()))
        .await?;
    db.write(Person::get("p2").set(Person::BALANCE, Decimal::try_new("20.25").unwrap()))
        .await?;
    let (average, middle): (Option<Decimal>, Option<Decimal>) = db
        .read(Person::all().reduce((mean(Person::BALANCE), median(Person::BALANCE))))
        .await?;
    let expected = Decimal::try_new("15.375").unwrap();
    assert_eq!((average, middle), (Some(expected.clone()), Some(expected)));

    // Calling every named setter completes the type even when a list is empty.
    let report = Report::insert().tag(Vec::<String>::new()).title("r1").subtitle("draft");
    let refused = report.explain().expect_err("a required list needs a value");
    assert_eq!(refused.code().as_str(), "missing_required_field");
    assert_eq!(
        format!("{:?}", refused.path()),
        r#"[Identifier("entity:report"), Identifier("report:tag")]"#
    );
    let stored: Report = db.write(report.tag(["reviewed"]).one()).await?;
    assert_eq!(values(stored.tag(), |v| v.value()), ["reviewed"]);

    // The grandchild writes the root's fields using their declaring ownerships.
    assert_eq!(Letter::TITLE.owns_id_json(), Document::TITLE.owns_id_json());
    assert_eq!(Letter::NICKNAME.owns_id_json(), Document::NICKNAME.owns_id_json());
    db.write(Memo::insert("m1")).await?;
    let letter = Letter::insert("l1").nickname("draft");
    assert!(letter.explain()?.text().contains("has nickname"));
    db.write(letter).await?;
    // A refused nickname names the letter, even though document declares it.
    let oversized = "x".repeat(type_bridge_contract::limits::MAX_CANONICAL_STRING_BYTES + 1);
    let refused = Letter::get("l1").set(Letter::NICKNAME, oversized)
        .explain().expect_err("the nickname exceeds the string limit");
    assert_eq!(refused.code().as_str(), "canonical_string_limit_exceeded");
    assert_eq!(
        format!("{:?}", refused.path()),
        r#"[Identifier("entity:letter"), Identifier("letter:nickname")]"#
    );
    let rename = Letter::get("l1").set(Letter::NICKNAME, "signed");
    assert!(rename.explain()?.text().contains("has nickname"));
    db.write(rename).await?;
    let letter = db.read(Letter::get("l1").one()).await?;
    assert_eq!(letter.nickname().unwrap().value(), "signed");
    assert!(matches!(db.read(Document::get("l1").one()).await?, DocumentFamily::Letter(_)));
    assert!(matches!(db.read(Memo::get("l1").one()).await?, MemoFamily::Letter(_)));
    assert_eq!(db.read(Memo::exact().where_(Memo::TITLE.eq("m1"))).await?.len(), 1);
    assert_eq!(db.read(Memo::exact().count()).await?, 1);
    let mut documents: Vec<_> = db.read(Document::all()).await?.iter().map(|d| d.exact_type()).collect();
    documents.sort_unstable();
    assert_eq!(documents, ["letter", "memo", "report"]);
    let memos = db.read(Memo::all().sort(Memo::TITLE)).await?;
    assert!(matches!(&memos[..], [MemoFamily::Letter(_), MemoFamily::Memo(_)]));
    assert_eq!(db.read(Letter::all()).await?, [letter]);
    let updated: Vec<MemoFamily> = db.write(Memo::all().set(Memo::NICKNAME, "indexed")).await?;
    let mut types: Vec<_> = updated.iter().map(MemoFamily::exact_type).collect();
    types.sort_unstable();
    assert_eq!(types, ["letter", "memo"]);
    assert_eq!(db.write(Document::all().set(Document::NICKNAME, "filed").count()).await?, 3);
    assert_eq!(db.read(Document::where_(Document::NICKNAME.eq("filed")).count()).await?, 3);

    let starts = DateTimeTz::try_new("2026-11-30T09:00:00Z").unwrap();
    let appointment = db.write(Appointment::insert(starts.clone()).one()).await?;
    db.write(Appointment::insert(DateTimeTz::try_new("2026-11-30T10:00:00Z").unwrap())).await?;
    assert_eq!(db.read(Appointment::where_(Appointment::STARTS.eq(starts))).await?, [appointment]);

    // Either player can own a document. A condition on the owner role also
    // accepts a family binding.
    db.write(Company::insert("c1")).await?;
    let owner = Person::get("p1");
    let owned: Vec<Ownership> = db.write(Ownership::insert(&Document::all(), &owner)).await?;
    assert_eq!(owned.len(), 3);
    db.write(Ownership::insert(&Memo::get("m1"), &Company::get("c1"))).await?;
    assert_eq!(db.read(Ownership::where_(Ownership::OWNER.eq(&Person::all())).count()).await?, 3);
    assert_eq!(db.read(Ownership::where_(Ownership::OWNER.eq(&Company::all())).count()).await?, 1);

    // A relation row carries its players as references, each its IID and
    // key; a player selected beside the relation answers its whole model.
    let company = Company::get("c1");
    let held = Ownership::where_(Ownership::OWNER.eq(&company));
    let (ownership, owner) = db.read(select((&held, &company)).one()).await?;
    let OwnershipOwnerPlayer::Company(reference) = ownership.owner() else { panic!("c1 owns it") };
    assert_eq!(reference.iid(), Some(owner.iid()));
    assert_eq!(reference.person_id().map(|key| key.value().as_str()), Some("c1"));
    let OwnershipOwnedPlayer::Memo(memo) = ownership.owned() else { panic!("memo m1 is owned") };
    assert_eq!(memo.title().map(|key| key.value().as_str()), Some("m1"));

    assert_eq!(db.write(Ownership::all().delete().count()).await?, 4);
    assert_eq!(db.write(Memo::all().delete().count()).await?, 2);
    assert_eq!(db.read(Document::all().count()).await?, 1);
    Ok(())
}

async fn put_subtype(db: type_bridge::Connection<AppSchema>) -> type_bridge::Result<()> {
    let letter = db.write(Letter::insert("l1").nickname("signed").one()).await?;
    let expected = MemoFamily::Letter(letter.clone());
    assert_eq!(db.read(Memo::get("l1").one()).await?, expected);
    assert_eq!(db.read(Memo::get_exact("l1").first()).await?, None);
    let plain: Vec<MemoFamily> = db.write(Memo::put("l1")).await?;
    assert_eq!(plain, [expected.clone()]);
    let list: Vec<MemoFamily> = db.write(Memo::put_many([Memo::put("l1")])).await?;
    assert_eq!(list, plain);
    let all = Memo::all();
    assert_eq!(db.read(all.clone().where_(all.is::<Memo>()).one()).await?, expected);
    assert!(db.read(all.clone().where_(all.is_exact::<Memo>())).await?.is_empty());
    assert_eq!(db.read(all.clone().where_(all.is_exact::<Letter>()).one()).await?, expected);
    let conflict = db.write(Memo::put_exact("l1")).await.unwrap_err();
    assert_eq!(conflict.code().as_str(), "provider_operation_failed");
    assert_eq!(db.read(Memo::all()).await?, plain);

    let memo: Memo = db.write(Memo::put_exact("m1").one()).await?;
    assert_eq!(db.read(Memo::get_exact("m1").one()).await?, memo);
    assert_eq!(db.write(Memo::put_exact_many([Memo::put_exact("m1")])).await?, [memo]);
    Ok(())
}

async fn iid_lookup(db: type_bridge::Connection<AppSchema>) -> type_bridge::Result<()> {
    let letter = db.write(Letter::insert("source").one()).await?;
    let memo = db.write(Memo::insert("target").one()).await?;
    let company = db.write(Company::insert("owner").one()).await?;
    let iid = letter.iid();
    let source = Letter::all().where_iid(iid);
    assert_eq!(db.read(source.clone().one()).await?, letter);
    assert_eq!(db.read(Document::all().where_iid(iid).one()).await?, DocumentFamily::Letter(letter.clone()));
    assert_eq!(db.read(Memo::all().where_iid(iid).one()).await?, MemoFamily::Letter(letter.clone()));
    assert!(db.read(Memo::exact().where_iid(iid)).await?.is_empty());
    assert!(db.read(Document::all().where_iid(company.iid())).await?.is_empty());
    assert!(db.read(Memo::get("target").where_iid(iid)).await?.is_empty());
    // The letter and the memo by IID, the letter twice: TypeQL's `{ $d iid
    // LETTER; } or { $d iid MEMO; } or { $d iid LETTER; }`, two documents.
    let both = Document::all().where_iids([iid, memo.iid(), iid]);
    assert_eq!(db.read(both.count()).await?, 2);
    // An empty set has no TypeQL spelling: it matches nothing and is not sent.
    let none = Document::all().where_iids(Vec::<&type_bridge::Iid>::new());
    assert!(none.clone().explain()?.steps.is_empty());
    assert!(db.read(none).await?.is_empty());

    // The set reads another binding's field. Its IID pins the source for both writes.
    let owner = Company::get("owner");
    let linked = db.write(plan((
        Memo::get("target").set(Memo::NICKNAME, source.title()),
        Ownership::insert(&source, &owner),
    ))).await?;
    assert_eq!(linked.len(), 1);
    assert_eq!(db.read(Ownership::all()).await?, linked);
    let target = Memo::exact().where_iid(memo.iid());
    let updated = db.read(target.clone().one()).await?;
    assert_eq!(updated.nickname().unwrap().value(), "source");

    assert_eq!(db.write(target.delete().count()).await?, 1);
    assert!(db.read(Document::all().where_iid(memo.iid())).await?.is_empty());
    assert_eq!(db.read(Document::all()).await?, [DocumentFamily::Letter(letter)]);

    // The same mutation returns the new field and the related models.
    let root = Letter::get("source");
    let members = Ownership::where_(Ownership::OWNED.eq(&root));
    let (stored, links): (Letter, Vec<Ownership>) = db.write(plan((
        root.clone().set(Letter::NICKNAME, "collected"),
        select((&root, collect(&members))),
    )).one()).await?;
    assert_eq!(stored.nickname().unwrap().value(), "collected");
    assert_eq!(links, linked);
    assert_eq!(db.read(Letter::get("source").one()).await?, stored);
    Ok(())
}

async fn bulk(db: type_bridge::Connection<AppSchema>) -> type_bridge::Result<()> {
    let batch = Company::insert_many((0..10_000).map(|n| Company::insert(format!("B{n}"))));
    assert_eq!(batch.explain()?.steps.len(), 3);
    let companies = db.write(batch).await?;
    assert_eq!(companies.len(), 10_000);
    for (n, company) in companies.iter().enumerate() {
        assert_eq!(company.person_id().value(), &format!("B{n}"));
    }
    assert_eq!(db.read(Company::all().count()).await?, 10_000);

    // Each row's put runs on its own, as TypeDB runs given rows: two equal
    // rows of a new key both insert, and the key refuses the second (CNT9).
    let twice = db.write(Letter::put_many([Letter::put("a"), Letter::put("a")])).await;
    assert!(twice.is_err());
    let rows = db.write(Letter::put_many([Letter::put("a").nickname("draft"), Letter::put("b")])).await?;
    assert_eq!(rows.len(), 2);
    let a = rows.iter().find(|row| row.title().value() == "a").unwrap();
    let b = rows.iter().find(|row| row.title().value() == "b").unwrap();
    assert_ne!(a.iid(), b.iid());
    assert_eq!(a.nickname().unwrap().value(), "draft");
    assert!(b.nickname().is_none());
    let repeated = db.write(Letter::put("a")).await?;
    assert!(matches!(&repeated[..], [letter] if letter.iid() == a.iid()));

    let empty = Letter::insert_many([]);
    assert!(empty.explain()?.steps.is_empty());
    assert!(db.write(empty).await?.is_empty());
    let stored = db.read(Document::all().sort(Document::TITLE)).await?;
    assert_eq!(stored, [DocumentFamily::Letter(a.clone()), DocumentFamily::Letter(b.clone())]);

    // Counted, rows of two field shapes are two statements, each ending in
    // `reduce $n = count;`; their counts add up to the rows written.
    let counted = Letter::insert_many([Letter::insert("c").nickname("memo"), Letter::insert("d")]).count();
    assert_eq!(counted.explain()?.steps.len(), 2);
    assert_eq!(db.write(counted).await?, 2);
    assert_eq!(db.write(Letter::insert_many([]).count()).await?, 0);
    assert_eq!(db.read(Letter::all().count()).await?, 4);

    // Acme owns letter a, nobody owns b, and Globex owns b: rows that name
    // their players by key are one statement, and TypeDB writes an
    // ownership for each owner its match finds, two. Acme owning a twice is
    // one given row behind the match, written once.
    db.write(Company::insert_many([Company::insert("acme"), Company::insert("globex")])).await?;
    let before = db.read(Ownership::all().count()).await?;
    let owned = || Ownership::insert_many([
        Ownership::insert(&Letter::get("a"), &Company::get("acme")),
        Ownership::insert(&Letter::get("b"), &Company::get("nobody")),
        Ownership::insert(&Letter::get("b"), &Company::get("globex")),
    ]);
    assert_eq!(owned().explain()?.steps.len(), 1);
    assert_eq!(db.write(owned().count()).await?, 2);
    let ownerships = db.write(owned()).await?;
    assert_eq!(ownerships.len(), 2);
    let twice = Ownership::insert_many([
        Ownership::insert(&Letter::get("a"), &Company::get("acme")),
        Ownership::insert(&Letter::get("a"), &Company::get("acme")),
    ]);
    assert_eq!(db.write(twice.count()).await?, 1);
    assert_eq!(db.read(Ownership::all().count()).await?, before + 5);

    // Player models, JSON and explicit matches record the same row. A
    // serialized relation holds the visible keys, never the read IIDs.
    let company = db.write(Company::insert("press").one()).await?;
    let letter = db.write(Letter::insert("notice").one()).await?;
    let manual = Ownership::insert(&Letter::get("notice"), &Company::get("press")).plan_bytes()?;
    let supplied = Ownership::insert(&letter, &company);
    assert_eq!(supplied.plan_bytes()?, manual);
    // The old read still has a valid key, but the previous holder is gone.
    db.write(Letter::get("notice").delete()).await?;
    assert!(db.write(Ownership::insert(&letter, &company)).await?.is_empty());
    let current = db.write(Letter::insert("notice").one()).await?;
    assert_ne!(current.iid(), letter.iid());
    let held = db.write(supplied.one()).await?;
    let OwnershipOwnedPlayer::Letter(found) = held.owned() else { panic!("the current letter") };
    assert_eq!(found.iid(), Some(current.iid()));
    assert_eq!(Ownership::insert(found, &company).plan_bytes()?, manual);
    assert_eq!(Ownership::insert_from(&held).plan_bytes()?, manual);
    let text = serde_json::to_string(&held).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&text).unwrap(),
        serde_json::json!({
            "owned":{"$type":"letter","title":"notice"},
            "owner":{"$type":"company","person-id":"press"},
        }),
    );
    let input: type_bridge::Create<Ownership> = serde_json::from_str(&text).unwrap();
    assert_eq!(Ownership::insert_from(input.clone()).plan_bytes()?, manual);
    let matched = db.write(Ownership::put_from(input.clone()).one()).await?;
    assert_eq!(matched.iid(), held.iid());
    let missing = type_bridge::Create::<Ownership>::from_json(&text.replace("notice", "absent"))?;
    assert!(db.write(Ownership::put_from(missing.clone())).await?.is_empty());
    let written = db.write(Ownership::insert_many([
        Ownership::insert_from(input),
        Ownership::insert_from(missing),
    ])).await?;
    assert_eq!(written.len(), 1);
    assert!(db.read(Letter::get("absent")).await?.is_empty());
    Ok(())
}

async fn schema_functions(db: type_bridge::Connection<AppSchema>) -> type_bridge::Result<()> {
    db.write(Letter::insert_many([
        Letter::insert("a").score(10), Letter::insert("b").score(30), Letter::insert("c"),
    ])).await?;

    let doc = Document::all();
    let call = qualifying_score(&doc, 1);
    let filtered = doc.clone().where_(call.clone().gt(10));
    let rows = db.read(select((&filtered, call))).await?;
    assert!(matches!(&rows[..], [(DocumentFamily::Letter(letter), Some(30))] if letter.title().value() == "b"));

    let letter = Letter::all();
    let nested = qualifying_score(&letter, qualifying_score(&letter, 30));
    let filtered = letter.clone().where_(nested.clone().ge(letter.score()));
    assert_eq!(db.read(select((filtered.title(), nested))).await?, [("b".to_owned(), Some(30))]);
    let unscored = Document::get("c");
    assert_eq!(db.read(select((score_count(&unscored),))).await?, [(Some(0),)]);
    Ok(())
}

async fn value_columns(db: type_bridge::Connection<AppSchema>) -> type_bridge::Result<()> {
    db.write(Letter::insert_many([Letter::insert("a").nickname("draft"), Letter::insert("b")])).await?;
    let documents = Document::all();
    let mixed = select((&documents, documents.title()));
    let page: Vec<(DocumentFamily, String)> = db.read(mixed.clone().limit(1)).await?;
    assert!(matches!(&page[..], [(DocumentFamily::Letter(letter), key)] if letter.title().value() == key && matches!(key.as_str(), "a" | "b")));
    assert!(db.read(mixed.offset(2).first()).await?.is_none());

    let named = Document::get("a");
    let fields = select((named.title(), named.nickname()));
    let only: (String, Option<String>) = db.read(fields.clone().one()).await?;
    assert_eq!(only, ("a".into(), Some("draft".into())));
    assert_eq!(db.read(fields.clone().first()).await?.as_ref(), Some(&only));
    assert_eq!(db.write(fields).await?, [only]);
    let mut tx = db.read_transaction().await?;
    let names = tx.stage(select((named.nickname(),)))?;
    tx.commit().await?;
    assert_eq!(names.result()?, [(Some("draft".to_owned()),)]);

    db.write(Company::insert_many(["a", "b", "c"].map(Company::insert))).await?;
    let company = Company::all();
    let doc = Document::where_(Document::TITLE.eq(company.person_id()));
    let cols = select((&company, optional(&doc), doc.nickname(), company.person_id()));
    let rows: Vec<(Company, Option<DocumentFamily>, Option<String>, Option<String>)> =
        db.read(cols).await?;
    let mut cells: Vec<_> = rows.iter().map(|(owner, doc, nickname, key)| (
        owner.person_id().value().as_str(), doc.as_ref().map(|d| d.title().value().as_str()),
        nickname.as_deref(), key.as_deref(),
    )).collect();
    cells.sort_unstable();
    assert_eq!(cells, [
        ("a", Some("a"), Some("draft"), Some("a")),
        ("b", Some("b"), None, Some("b")),
        ("c", None, None, Some("c")),
    ]);

    // A handle cloned into the members' condition is the row's value: they
    // compare with the column's cell, so `distinct` shows all they read.
    // A fresh read reads the company again, which no column shows.
    let key = company.person_id();
    let titled = Document::where_(Document::TITLE.eq(key.clone()));
    let keyed = select((key, collect(&titled)));
    let fresh = select((
        company.person_id(),
        collect(&Document::where_(Document::TITLE.eq(company.person_id()))),
    ));
    for step in [keyed.clone(), fresh.clone(), keyed.clone().distinct()] {
        let mut lists: Vec<(String, usize)> = db
            .read(step.clone())
            .await?
            .into_iter()
            .map(|(key, documents)| (key, documents.len()))
            .collect();
        lists.sort_unstable();
        assert_eq!(lists, [("a".into(), 1), ("b".into(), 1), ("c".into(), 0)]);
        assert_eq!(db.read(step.count()).await?, 3);
    }
    let refused = db.read(fresh.distinct()).await.unwrap_err();
    assert_eq!(refused.code().as_str(), "query_plan_step_collect_scope", "{refused}");

    // A value first read inside a `!` or an `or`, once or twice, and
    // cloned into the members' condition is one variable, bound at the top
    // level: letter b has no nickname, so it is no row, and the count and
    // exists agree.
    let doc = Document::all();
    let nick = doc.nickname();
    for kept in [
        doc.clone().where_(!nick.clone().eq("x")),
        doc.clone().where_(nick.clone().eq("draft").or(doc.title().eq("b"))),
        doc.clone().where_(!(nick.clone().eq("x").or(nick.clone().eq("y")))),
    ] {
        let named = Document::where_(Document::NICKNAME.eq(nick.clone()));
        let step = select((kept.title(), collect(&named)));
        let rows: Vec<(String, usize)> = db
            .read(step.clone())
            .await?
            .into_iter()
            .map(|(title, documents)| (title, documents.len()))
            .collect();
        assert_eq!(rows, [("a".into(), 1)]);
        assert_eq!(db.read(step.clone().count()).await?, 1);
        assert!(db.read(step.exists()).await?);
    }

    // A selection counts the rows it answers, after any window and after
    // `distinct`. Company a owns both letters, so its optional ownership
    // makes two rows; b and c keep one each. Letter b has no nickname: its
    // row stays, also after `distinct`. (A multi-valued field has no
    // column in Rust.)
    db.write(Ownership::insert(&Document::all(), &Company::get("a"))).await?;
    let holder = Company::all();
    let held = Ownership::where_(Ownership::OWNER.eq(&holder));
    let owning = select((holder.person_id(), optional(&held)));
    for (selection, rows) in [
        (owning.clone(), 4),
        (owning.clone().limit(1), 1),
        (owning.clone().offset(1), 3),
        (owning.clone().sort(holder.person_id()).limit(2), 2),
        (owning.distinct(), 4),
    ] {
        assert_eq!(db.read(selection.clone()).await?.len(), rows);
        assert_eq!(db.read(selection.clone().count()).await?, rows as u64);
        assert!(db.read(selection.exists()).await?);
    }
    let named = select((&documents, documents.nickname()));
    let unique: Vec<(DocumentFamily, Option<String>)> = db.read(named.clone().distinct()).await?;
    assert_eq!(unique.len(), 2);
    assert_eq!(db.read(named.distinct().count()).await?, 2);
    Ok(())
}

async fn query_limits(db: type_bridge::Database<AppSchema>) -> type_bridge::Result<()> {
    use type_bridge::{Connection, DirectConnectionPolicy, QueryLimits};
    let limits = |terms| {
        let mut limits = QueryLimits::default();
        limits.structural.boolean_terms = terms;
        limits
    };
    // 130 conditions pass the default 256 Boolean terms, 10 pass eight.
    async fn codes(db: &Connection<AppSchema>) -> [Option<String>; 2] {
        let mut codes = [None, None];
        for (count, code) in [10, 130].into_iter().zip(&mut codes) {
            let people = (0..count).fold(Person::all(), |person, n| person.where_(Person::PERSON_ID.ne(n.to_string())));
            *code = db.read(people.count()).await.err().map(|error| error.code().to_string());
        }
        codes
    }
    let refused = || Some("query_plan_write_term_limit".to_owned());
    let name = db.database_name().to_owned();
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1729".into());
    let port: u16 = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into()).parse().unwrap();
    for (given, expected) in [
        (None, [None, refused()]),
        (Some(limits(512)), [None, None]),
        (Some(limits(8)), [refused(), refused()]),
    ] {
        let mut policy = DirectConnectionPolicy::new(address.clone(), name.clone(), "admin", "password").http_port(port);
        if let Some(limits) = given {
            policy = policy.query_limits(limits).unwrap();
        }
        let direct: Connection<AppSchema> = SCHEMA.connect(policy).await?;
        assert_eq!(codes(&direct).await, expected, "direct {given:?}");
        let proxy = limited_proxy(&db, Some(limits(512)), given).await?;
        assert_eq!(codes(&proxy).await, expected, "proxy {given:?}");
    }
    // The server keeps its own ceiling whatever the client asks.
    let proxy = limited_proxy(&db, None, Some(limits(512))).await?;
    assert_eq!(codes(&proxy).await, [None, refused()]);
    Ok(())
}

#[tokio::main]
async fn main() -> type_bridge::Result<()> {
    let unbound = type_bridge::Database::connect(options()).await?;
    unbound.create_database().await?;
    unbound.execute_query(DEFINE, TransactionKind::Schema).await?;
    let db = unbound.with_schema(SCHEMA)?;
    let case = std::env::args().nth(1);
    let outcome = tokio::spawn(async move {
        match case.as_deref() {
            Some("query-limits") => query_limits(db).await?,
            Some("functions-direct") => schema_functions(type_bridge::Connection::Direct(db)).await?,
            Some("functions-proxy") => schema_functions(proxy(&db).await?).await?,
            Some("iid-direct") => iid_lookup(type_bridge::Connection::Direct(db)).await?,
            Some("iid-proxy") => iid_lookup(proxy(&db).await?).await?,
            Some("bulk-direct") => bulk(type_bridge::Connection::Direct(db)).await?,
            Some("bulk-proxy") => bulk(proxy(&db).await?).await?,
            Some("values-direct") => value_columns(type_bridge::Connection::Direct(db)).await?,
            Some("values-proxy") => value_columns(proxy(&db).await?).await?,
            Some("put-direct") => put_subtype(type_bridge::Connection::Direct(db)).await?,
            Some("put-proxy") => put_subtype(proxy(&db).await?).await?,
            Some("abstract-write") => {
                db.write(Memo::insert("m1")).await?;
                let rows: Vec<DocumentFamily> = db.write(Document::all().set(Document::NICKNAME, "revised")).await?;
                assert!(matches!(&rows[..], [DocumentFamily::Memo(_)]));
            }
            Some("missing-field") => {
                let letter = db.write(Letter::insert("b").one()).await?;
                let doc = Document::get("b");
                let row = db.read(select((&doc, doc.nickname())).first()).await?;
                assert_eq!(row, Some((DocumentFamily::Letter(letter), None)));
                assert_eq!(db.read(select((doc.title(), doc.nickname())).first()).await?, Some(("b".into(), None)));
            }
            Some("missing-function-value") => {
                let letter = db.write(Letter::insert("unscored").one()).await?;
                let doc = Document::all();
                let rows = db.read(select((&doc, qualifying_score(&doc, 1)))).await?;
                assert_eq!(rows, [(DocumentFamily::Letter(letter), None)]);
            }
            Some("function-only") => {
                // A select of only a function's value is `match let
                // $top_score = top-score(); limit 100001; select
                // $top_score;`. With no score stored TypeDB answers the
                // `max` one as a row with the cell absent and the `first`
                // one as no row; with a score both answer it.
                let top = select((top_score(),));
                let first = select((first_score(),));
                let typeql = top.explain()?.text().split_whitespace().collect::<Vec<_>>().join(" ");
                assert!(
                    typeql.contains("match let $top_score = top-score(); limit 100001; select $top_score;"),
                    "{typeql}"
                );
                assert_eq!(db.read(top.clone()).await?, [(None,)]);
                assert_eq!(db.read(first.clone()).await?, []);
                assert_eq!(db.read(first.clone().first()).await?, None);
                db.write(Letter::insert("scored").score(10)).await?;
                assert_eq!(db.read(top).await?, [(Some(10),)]);
                assert_eq!(db.read(first).await?, [(Some(10),)]);
            }
            Some("function-field") => {
                db.write(Letter::insert("a").score(10)).await?;
                let letter = Letter::all();
                let call = qualifying_score(&letter, letter.score());
                assert_eq!(db.read(select((call,))).await?, [(Some(10),)]);
            }
            Some("sort-binds-its-key") => {
                // A sort binds its key as TypeQL's `has`: p2, without a
                // balance, is not a row after it.
                db.write(Person::insert("p1", ["t1"]).balance(Decimal::try_new("1").unwrap())).await?;
                db.write(Person::insert("p2", ["t2"])).await?;
                assert_eq!(db.read(Person::all()).await?.len(), 2);
                assert_eq!(db.read(Person::all().sort(Person::BALANCE)).await?.len(), 1);
            }
            Some("multiple-sort") => {
                // A multi-valued sort key binds one row per value, as
                // TypeQL's `has`: p1's two tags are two rows.
                db.write(Person::insert("p1", ["t1", "t2"])).await?;
                assert_eq!(db.read(Person::all().sort(Person::TAG)).await?.len(), 2);
            }
            None => run(&db).await?,
            other => panic!("unknown case {other:?}"),
        }
        Ok::<_, type_bridge::Error>(())
    }).await;
    type_bridge::Database::connect(options()).await?.delete_database().await?;
    outcome.unwrap()?;
    println!("step plans answered");
    Ok(())
}
"##;

const SHOP_SOURCE: &str = r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
  embedding: { value: { type: 'vector(4, "float32")', index: hnsw:cosine } }
  colour: { value: { type: 'vector(3, "float32")', index: hnsw:cosine } }
entities:
  item:
    owns:
      name: { key: true }
      embedding: { card: { min: 0, max: 1 } }
      colour: { card: { min: 0, max: 3 } }
"#;
const SHOP_DEFINE: &str = "define attribute name, value string; \
    attribute embedding, value vector(4, \"float32\") @index(hnsw:cosine); \
    attribute colour, value vector(3, \"float32\") @index(hnsw:cosine); \
    entity item, owns name @key, owns embedding @card(0..1), owns colour @card(0..3);";

const SHOP_CONSUMER: &str = r##"
fn bits_of(vector: &[f32]) -> Vec<u32> {
    vector.iter().map(|x| x.to_bits()).collect()
}

fn bits(item: &Item) -> Option<Vec<u32>> {
    item.embedding().map(|embedding| bits_of(embedding.value()))
}

/// The models a native step reads, staged on either route.
async fn matched(
    db: &type_bridge::Connection<AppSchema>,
    step: &type_bridge::__steps::Step,
) -> type_bridge::Result<usize> {
    use type_bridge::__steps::{self, StepOutcome, TransactionOptions};
    let program = __steps::program::<AppSchema>(step)?;
    let mut tx = match db {
        type_bridge::Connection::Direct(db) => db.transaction(TransactionOptions::default()),
        type_bridge::Connection::Proxy(remote) => remote.transaction(TransactionOptions::default()).await?,
    };
    let staged = __steps::stage(&program, &mut tx)?;
    tx.commit().await?;
    match staged.outcome().expect("the step answers") {
        StepOutcome::Models(models) => Ok(models.row_count()),
        other => panic!("a model read answers models, not {other:?}"),
    }
}

async fn embedding(db: type_bridge::Connection<AppSchema>) -> type_bridge::Result<()> {
    // Negative zero, the smallest subnormal and the largest float32 keep
    // their bits through the write and every read.
    let coke = vec![-0.0_f32, f32::from_bits(1), f32::MAX, 0.9];
    // Coke's label colours, red and white, are two values of one vector
    // attribute.
    let (red, white) = (vec![1.0_f32, 0.0, 0.0], vec![1.0_f32, 1.0, 1.0]);
    db.write(Item::insert("Coke").embedding(coke.clone()).colour([red.clone(), white.clone()])).await?;
    db.write(Item::insert("Pepsi").embedding(coke.clone())).await?;
    db.write(Item::insert("Pen")).await?;
    let read = db.read(Item::get("Coke").one()).await?;
    assert_eq!(bits(&read), Some(bits_of(&coke)));
    let mut colours: Vec<_> = read.colour().iter().map(|colour| bits_of(colour.value())).collect();
    colours.sort();
    assert_eq!(colours, [bits_of(&red), bits_of(&white)]);
    assert_eq!(db.read(Item::where_(Item::COLOUR.eq(white.clone())).count()).await?, 1);
    // The embedding read as a value column, and as a group key: Coke and
    // Pepsi share one; Pen has none and is in no group.
    let column = db.read(select((Item::get("Coke").embedding(),))).await?;
    assert_eq!(column.iter().map(|(e,)| e.as_deref().map(bits_of)).collect::<Vec<_>>(), [Some(bits_of(&coke))]);
    let groups = db.read(Item::all().group_by(Item::EMBEDDING).reduce((count(),))).await?;
    assert_eq!(groups.iter().map(|(e, (n,))| (bits_of(e), *n)).collect::<Vec<_>>(), [(bits_of(&coke), 2)]);
    // TypeDB orders no vector (QUA20): the sort is refused before sending.
    let unordered = db.read(Item::all().sort(Item::EMBEDDING)).await.expect_err("no vector order");
    assert_eq!(unordered.code().as_str(), "query_plan_sort_unordered_value", "{unordered}");
    // A range comparison on a vector is sent, and TypeDB answers it with no
    // rows: not even Coke is `>=` its own embedding, which equality finds.
    // The typed field has no `ge`, so the step is written natively.
    let compared = |comparator| {
        use type_bridge::__steps::{Thing, Value};
        use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
        use type_bridge_contract::value::{CanonicalValue, CanonicalVector};
        let item = Thing::exact(TypeId::new(TypeKind::Entity, "item").unwrap());
        let embedding = item.field(AttributeId::new("embedding").unwrap());
        let literal = Value::literal(CanonicalValue::Vector(CanonicalVector::new(coke.clone()).unwrap()));
        item.and(embedding.compare(comparator, &literal)).step()
    };
    use type_bridge_contract::migration_assertion::ValueComparator;
    assert_eq!(matched(&db, &compared(ValueComparator::GreaterOrEqual)).await?, 0);
    assert_eq!(matched(&db, &compared(ValueComparator::Less)).await?, 0);
    assert_eq!(matched(&db, &compared(ValueComparator::Equal)).await?, 2);

    // TypeDB takes no vector in a `let`: the value is written as it is.
    let drink = vec![0.0_f32, 1.0, 0.0, 0.0];
    let replace = Item::get("Coke").set(Item::EMBEDDING, drink.clone());
    assert!(replace.explain()?.text().contains("update $item has embedding == $embedding;"));
    db.write(replace).await?;
    let read = db.read(Item::get("Coke").one()).await?;
    assert_eq!(read.embedding().map(|e| e.value().clone()), Some(drink.clone()));
    // A vector compares by equality: only Coke has this one.
    // Pepsi's differs; Pen has none, so it neither equals nor differs.
    let coke = Item::get("Coke");
    assert_eq!(db.read(coke.clone().where_(coke.embedding().eq(drink.clone()))).await?, [read.clone()]);
    assert!(db.read(coke.clone().where_(coke.embedding().ne(drink.clone()))).await?.is_empty());
    assert_eq!(db.read(Item::where_(Item::EMBEDDING.ne(drink.clone())).count()).await?, 1);
    let found = db.read(Item::where_(Item::EMBEDDING.eq(drink.clone()))).await?;
    assert_eq!(found, [read]);

    for (vector, code) in [
        (vec![1.0_f32, 0.0, 0.0], "wrong_scalar_domain"),
        (vec![], "invalid_canonical_scalar"),
        (vec![f32::NAN, 0.0, 0.0, 0.0], "invalid_canonical_scalar"),
        (vec![0.0; 65536], "invalid_canonical_scalar"),
    ] {
        let alone = Embedding::new(vector.clone()).expect_err("invalid embedding");
        assert_eq!((alone.field(), alone.code().as_str()), ("attribute:embedding", code));
        // A filter checks its literal as a value, not as the field's: a
        // length-3 vector is well formed and the plan refuses the
        // comparison; a malformed one names the compared field, on the
        // model and on a bound item alike.
        let coke = Item::get("Coke");
        for refused in [
            Item::where_(Item::EMBEDDING.eq(vector.clone())).explain().expect_err("filter"),
            Item::where_(Item::EMBEDDING.ne(vector.clone())).explain().expect_err("filter"),
            coke.clone().where_(coke.embedding().eq(vector.clone())).explain().expect_err("bound filter"),
            coke.clone().where_(coke.embedding().ne(vector.clone())).explain().expect_err("bound filter"),
        ] {
            if vector.len() == 3 {
                assert_eq!(refused.code().as_str(), "query_plan_value_type_mismatch", "{refused}");
                continue;
            }
            assert_eq!(refused.code().as_str(), code, "{refused}");
            assert_eq!(format!("{:?}", refused.path()), r#"[Identifier("entity:item"), Identifier("item:embedding")]"#);
        }
        for refused in [
            Item::insert("Sprite").embedding(vector.clone()).explain().expect_err("insert"),
            db.write(Item::get("Coke").set(Item::EMBEDDING, vector)).await.expect_err("set"),
        ] {
            assert_eq!(refused.code().as_str(), code, "{refused}");
            assert_eq!(format!("{:?}", refused.path()), r#"[Identifier("entity:item"), Identifier("item:embedding")]"#);
        }
    }
    assert_eq!(db.read(Item::get("Coke").one()).await?.embedding().map(|e| e.value().clone()), Some(drink));

    db.write(Item::get("Coke").set(Item::EMBEDDING, None)).await?;
    assert_eq!(bits(&db.read(Item::get("Coke").one()).await?), None);
    Ok(())
}

#[tokio::main]
async fn main() -> type_bridge::Result<()> {
    let unbound = type_bridge::Database::connect(options()).await?;
    unbound.create_database().await?;
    unbound.execute_query(DEFINE, TransactionKind::Schema).await?;
    let db = unbound.with_schema(SCHEMA)?;
    let case = std::env::args().nth(1);
    let outcome = tokio::spawn(async move {
        match case.as_deref() {
            Some("embedding-direct") => embedding(type_bridge::Connection::Direct(db)).await?,
            Some("embedding-proxy") => embedding(proxy(&db).await?).await?,
            other => panic!("unknown case {other:?}"),
        }
        Ok::<_, type_bridge::Error>(())
    }).await;
    type_bridge::Database::connect(options()).await?.delete_database().await?;
    outcome.unwrap()?;
    println!("step plans answered");
    Ok(())
}
"##;

fn write_consumer(root: &Path, define: &str, consumer: &str) {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let rust = crates.join("rust");
    fs::create_dir_all(root.join("src")).unwrap();
    let mut manifest = format!(
        r#"[package]
name = "rust-step-live"
version = "0.0.0"
edition = "2024"

[patch.crates-io]
type-bridge = {{ path = {rust:?} }}

[workspace]

[dependencies]
models = {{ package = "type-bridge-generated-schema", path = "../generated" }}
tokio = {{ version = "1", features = ["macros", "rt-multi-thread"] }}
axum = "0.8"
tower = {{ version = "0.5", features = ["util"] }}
http-body-util = "0.1"
serde_json = "1"
"#
    );
    for (name, dir) in [
        ("type-bridge", "rust"),
        ("type-bridge-contract", "contract"),
        ("type-bridge-core-lib", "core"),
        ("type-bridge-orm", "orm"),
        ("type-bridge-schema", "schema"),
        ("type-bridge-server", "server"),
    ] {
        manifest.push_str(&format!("{name} = {{ path = {:?} }}\n", crates.join(dir)));
    }
    fs::write(root.join("Cargo.toml"), manifest).unwrap();
    fs::write(
        root.join("src/main.rs"),
        format!(
            "#[path = {:?}] mod staged_live;\n#[path = {:?}] mod router_exchange;\nconst DEFINE: &str = {define:?};\n{PRELUDE}{consumer}",
            crates.join("server/tests/support/staged_live.rs"),
            rust.join("tests/support/router_exchange.rs"),
        ),
    ).unwrap();
}

/// Several values of a multi-valued field, and of a required one, are
/// written by one insert and read back; an empty required list is refused
/// before any I/O; a decimal's mean and median are decimals; a family
/// binding plays a role; a relation row carries its players by IID and key.
#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn generated_step_plans_answer_live() {
    run_consumer(&[]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn iid_lookup_matches_and_pins_on_both_routes() {
    run_consumer(&["iid-direct"]);
    run_consumer(&["iid-proxy"]);
}

/// A connection's query limits bound its plans, raised and lowered; without
/// them a plan has the default ceilings, and a server keeps its own.
#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn connection_query_limits_bound_plans_on_both_routes() {
    run_consumer(&["query-limits"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn bulk_rows_write_as_typedb_runs_them_on_both_routes() {
    run_consumer(&["bulk-direct"]);
    run_consumer(&["bulk-proxy"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn selected_values_answer_on_both_routes() {
    run_consumer(&["values-direct"]);
    run_consumer(&["values-proxy"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn missing_selected_field_keeps_its_row() {
    run_consumer(&["missing-field"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn scalar_schema_functions_answer_on_both_routes() {
    run_consumer(&["functions-direct"]);
    run_consumer(&["functions-proxy"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn missing_function_value_keeps_its_row() {
    run_consumer(&["missing-function-value"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn a_select_of_only_a_function_answers_as_typedb_does() {
    run_consumer(&["function-only"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn function_scalar_field() {
    run_consumer(&["function-field"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn abstract_write_models() {
    run_consumer(&["abstract-write"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn a_sort_drops_a_person_without_its_key() {
    run_consumer(&["sort-binds-its-key"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn a_multi_valued_sort_key_answers_one_row_per_value() {
    run_consumer(&["multiple-sort"]);
}

/// The shop's Coke carries an embedding (TypeDB 3.16) beside two label
/// colours (a multi-valued vector): written by an insert, read back with
/// the same float32 bits as a model field, a value column and a group key,
/// found by equality, replaced by `set` and cleared by `set(None)`, on both
/// routes. A length-3 embedding (at its field, or built alone) and a sort
/// by the embedding are refused before anything is sent; a range comparison on the embedding is sent
/// and answers no rows, as TypeDB answers it.
#[test]
#[ignore = "requires a live TypeDB 3.16 (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn cokes_embedding_is_written_replaced_and_cleared_on_both_routes() {
    run_shop(&["embedding-direct"]);
    run_shop(&["embedding-proxy"]);
}

#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn put_reuses_stored_subtype_unless_exact_on_both_routes() {
    run_consumer(&["put-direct"]);
    run_consumer(&["put-proxy"]);
}

fn run_consumer(args: &[&str]) {
    run_package(SOURCE, DEFINE, CONSUMER, args);
}

fn run_shop(args: &[&str]) {
    run_package(SHOP_SOURCE, SHOP_DEFINE, SHOP_CONSUMER, args);
}

fn run_package(source: &str, define: &str, body: &str, args: &[&str]) {
    let stage = Stage::new();
    let authority = support::authority_with(source, "rust-step-live", PROFILE);
    let package = RustEmitter::new()
        .emit(
            &support::rust_projection_on(source, "step-live.yaml", PROFILE),
            &authority,
        )
        .expect("the live step package emits");
    write_package(&package, &stage.path().join("generated"));
    let consumer = stage.path().join("consumer");
    write_consumer(&consumer, define, body);
    fs::write(
        consumer.join("src/declared.json"),
        type_bridge_contract::schema::encode_declared_schema(authority.declared_schema()).unwrap(),
    )
    .unwrap();
    let manifest = consumer.join("Cargo.toml");
    let mut command = vec![
        "run",
        "--quiet",
        "--manifest-path",
        manifest.to_str().unwrap(),
        "--",
    ];
    command.extend_from_slice(args);
    let output = cargo_with_env(&command, &[]);
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("step plans answered"),
        "live step consumer failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
