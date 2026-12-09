//! The supplier's Coke on a live server: TypeDB's own `fetch { $i.* }`
//! document loads as a create value, and the thing the library reads back
//! prints as the same document, byte for byte.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::value::RawValue;
use type_bridge_orm::{ProjectedCreate, ProjectedCrudExecutor, TxType};

use crate::common::rust_binding::setup_db;
use crate::json_shop::{COKE_FETCH, COKE_INSERT, SCHEMA_TYPEQL, installed, item};

const DEADLINE: Duration = Duration::from_secs(30);

#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn cokes_fetch_document_loads_and_its_read_back_prints_the_same_live() {
    let _guard = crate::common::integration_test_guard().await;
    let stale = setup_db().await;
    tokio::time::timeout(DEADLINE, stale.delete_database())
        .await
        .unwrap()
        .unwrap();
    let database = setup_db().await;
    tokio::time::timeout(
        DEADLINE,
        database.execute_raw(SCHEMA_TYPEQL, TxType::Schema),
    )
    .await
    .unwrap()
    .unwrap();
    tokio::time::timeout(DEADLINE, database.execute_raw(COKE_INSERT, TxType::Write))
        .await
        .unwrap()
        .unwrap();

    let fetched = fetch_one(
        database.database_name(),
        r#"match $i isa item, has name "Coke"; fetch { $i.* };"#,
    );
    assert_eq!(fetched, COKE_FETCH, "3.16.0-rc0 still prints Coke this way");

    let installed = installed();
    let loaded = ProjectedCreate::try_from_json(&installed, item(), &fetched);
    assert!(loaded.is_ok(), "{loaded:?}");

    let iid_document = fetch_one(
        database.database_name(),
        r#"match $i isa item, has name "Coke"; fetch { "iid": iid($i) };"#,
    );
    let iid = serde_json::from_str::<serde_json::Value>(&iid_document).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = tokio::time::timeout(
        DEADLINE,
        ProjectedCrudExecutor::new(&installed).get_entity_by_iid(&database, &item(), &iid),
    )
    .await
    .unwrap()
    .unwrap()
    .expect("Coke is stored");
    assert_eq!(read.to_json(&installed).unwrap(), fetched);

    tokio::time::timeout(DEADLINE, database.delete_database())
        .await
        .unwrap()
        .unwrap();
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
