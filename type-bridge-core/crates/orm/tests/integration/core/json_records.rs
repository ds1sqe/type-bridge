//! The supplier's Coke on a live server: TypeDB's own `fetch { $i.* }`
//! document loads as a create value, and the thing the library reads back
//! prints as the same document, byte for byte.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::value::RawValue;
use type_bridge_orm::{InstalledRuntimeProjection, ProjectedCreate, ProjectedCrudExecutor, TxType};

use crate::common::rust_binding::setup_db;
use type_bridge_contract::id::{TypeId, TypeKind};

use crate::json_shop::{COKE_FETCH, COKE_INSERT, SCHEMA_TYPEQL, installed, installed_for, item};

const DEADLINE: Duration = Duration::from_secs(30);

#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn cokes_fetch_document_loads_and_its_read_back_prints_the_same_live() {
    let _guard = crate::common::integration_test_guard().await;
    let fetched = stored_and_read_back(
        SCHEMA_TYPEQL,
        COKE_INSERT,
        r#"match $i isa item, has name "Coke";"#,
        &installed(),
        &item(),
    )
    .await;
    assert_eq!(fetched, COKE_FETCH, "3.16.0-rc0 still prints Coke this way");
}

/// A box holds four zoned times; two are the same instant at different
/// offsets. TypeDB stores and prints all four, and so does the library's
/// read of the box.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn a_read_keeps_two_zoned_times_of_the_same_instant_live() {
    let _guard = crate::common::integration_test_guard().await;
    let source = "format: typebridge.schema/v2
attributes:
  label: { value: string }
  zt: { value: datetime-tz }
entities:
  box:
    owns:
      label: { key: true }
      zt: { card: { min: 0, max: 4 } }
";
    let fetched = stored_and_read_back(
        "define attribute label, value string; attribute zt, value datetime-tz;
         entity box, owns label @key, owns zt @card(0..4);",
        "insert $b isa box, has label \"B1\", has zt 2026-12-09T10:15:30+09:00,
         has zt 2026-12-09T01:15:30Z, has zt 2026-12-09T10:15:30-05:00,
         has zt 2026-12-09T10:15:30.5+00:00;",
        r#"match $i isa box, has label "B1";"#,
        &installed_for(source),
        &TypeId::new(TypeKind::Entity, "box").unwrap(),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&fetched).unwrap()["zt"]
            .as_array()
            .map(Vec::len),
        Some(4),
        "TypeDB prints all four: {fetched}"
    );
}

/// Insert one thing in TypeQL, fetch it over HTTP, check the document
/// loads, read the thing back by IID and check it prints the same
/// document. Answers the fetched document.
async fn stored_and_read_back(
    schema: &str,
    insert: &str,
    matched: &str,
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
) -> String {
    let stale = setup_db().await;
    tokio::time::timeout(DEADLINE, stale.delete_database())
        .await
        .unwrap()
        .unwrap();
    let database = setup_db().await;
    tokio::time::timeout(DEADLINE, database.execute_raw(schema, TxType::Schema))
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(DEADLINE, database.execute_raw(insert, TxType::Write))
        .await
        .unwrap()
        .unwrap();

    let fetched = fetch_one(
        database.database_name(),
        &format!("{matched} fetch {{ $i.* }};"),
    );
    let loaded = ProjectedCreate::try_from_json(installed, type_id.clone(), &fetched);

    let iid_document = fetch_one(
        database.database_name(),
        &format!(r#"{matched} fetch {{ "iid": iid($i) }};"#),
    );
    let iid = serde_json::from_str::<serde_json::Value>(&iid_document).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = tokio::time::timeout(
        DEADLINE,
        ProjectedCrudExecutor::new(installed).get_entity_by_iid(&database, type_id, &iid),
    )
    .await
    .unwrap()
    .unwrap()
    .expect("the thing is stored");
    let printed = read.to_json(installed).unwrap();

    tokio::time::timeout(DEADLINE, database.delete_database())
        .await
        .unwrap()
        .unwrap();
    assert!(loaded.is_ok(), "{loaded:?}");
    assert_eq!(printed, fetched);
    fetched
}

/// The one answer of a read `fetch`, as TypeDB's HTTP endpoint prints it.
fn fetch_one(database: &str, query: &str) -> String {
    let signin = http(
        "/v1/signin",
        None,
        &serde_json::json!({
            "username": env("TYPEDB_USERNAME", "admin"),
            "password": env("TYPEDB_PASSWORD", "password"),
        })
        .to_string(),
    );
    let token = serde_json::from_str::<serde_json::Value>(&signin).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let answer = http(
        "/v1/query",
        Some(&token),
        &serde_json::json!({
            "databaseName": database,
            "transactionType": "read",
            "query": query,
        })
        .to_string(),
    );
    #[derive(serde::Deserialize)]
    struct Answer<'a> {
        #[serde(borrow)]
        answers: Vec<&'a RawValue>,
    }
    let Answer { answers } = serde_json::from_str(&answer).unwrap();
    let [document] = answers.as_slice() else {
        panic!("one answer expected: {answer}");
    };
    document.get().to_owned()
}

/// One HTTP/1.0 POST, so the server answers with the whole body and closes.
fn http(path: &str, token: Option<&str>, body: &str) -> String {
    let address = env("TYPEDB_ADDRESS", "localhost:1730");
    let host = address
        .rsplit_once(':')
        .map_or(address.as_str(), |(host, _)| host);
    let port: u16 = env("TYPEDB_HTTP_PORT", "8000").parse().unwrap();
    let mut stream = TcpStream::connect((host, port)).unwrap();
    stream.set_read_timeout(Some(DEADLINE)).unwrap();
    stream.set_write_timeout(Some(DEADLINE)).unwrap();
    let authorization = token.map_or(String::new(), |token| {
        format!("Authorization: Bearer {token}\r\n")
    });
    write!(
        stream,
        "POST {path} HTTP/1.0\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n{authorization}\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(head.contains(" 200 "), "{head}\n{body}");
    body.to_owned()
}

fn env(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}
