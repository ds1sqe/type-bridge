//! Opt-in vector story on TypeDB 3.16: an embedding crosses the runtime
//! unchanged.
//!
//! The shop's Coke gets an embedding through a `given` input. It reads back
//! bit for bit as a row value and as a fetch document, a search whose query
//! vector is a `given` input finds it, and replacing and then deleting the
//! embedding is what the next search sees. A vector reads as its float32
//! elements widened to f64, the numbers TypeDB's own fetch prints. A vector attribute declared without an index is
//! refused when the schema commits, as TypeDB refuses it.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use type_bridge_typedb_runtime::{
    ConnectOptions, GivenRowsSpec, GivenValue, QueryResult, RuntimeError, TxType, TypeDBRuntime,
};

const SCHEMA: &str = r#"define
    attribute name, value string;
    attribute embedding, value vector(4, "float32") @index(hnsw:cosine);
    entity product, owns name @key, owns embedding @card(0..1);"#;

/// The nearest products to a query vector, with their similarity.
const SEARCH: &str = r#"given $query: vector(4, "float32");
    match let $e, $sim in cosine_similarity_search(embedding, $query, 0.5);
    $p has embedding $e, has name $name;
    select $name, $sim;"#;

/// Coke's embedding. No element is exactly a short decimal, so the round trip
/// through a `given` input and back is checked bit for bit.
const COKE: [f32; 4] = [0.9, 0.1, 1.0 / 3.0, 1e-7];

fn given_vector(variable: &str, elements: &[f32]) -> GivenRowsSpec {
    GivenRowsSpec {
        variables: vec![variable.to_owned()],
        rows: vec![vec![GivenValue::Vector(elements.to_vec())]],
    }
}

fn query_vector() -> GivenRowsSpec {
    given_vector("query", &[1.0, 0.0, 0.0, 0.0])
}

/// The elements of a vector value read back, narrowed to float32 again.
fn elements(value: &Value) -> Vec<f32> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("expected a vector, got {value}"))
        .iter()
        .map(|element| {
            let wide = element.as_f64().unwrap();
            let narrow = wide as f32;
            assert_eq!(f64::from(narrow), wide, "{wide} is not a widened float32");
            narrow
        })
        .collect()
}

fn rows(result: QueryResult) -> Vec<Value> {
    match result {
        QueryResult::Rows(rows) => rows,
        other => panic!("expected rows, got {other:?}"),
    }
}

fn documents(result: QueryResult) -> Vec<Value> {
    match result {
        QueryResult::Documents(documents) => documents,
        other => panic!("expected documents, got {other:?}"),
    }
}

/// A runtime on the live server and a fresh database under the caller's prefix.
async fn live_database() -> Option<(TypeDBRuntime, String)> {
    let address = std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS").ok()?;
    let runtime = TypeDBRuntime::connect(
        &address,
        &std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into()),
        &std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into()),
        {
            let mut options = ConnectOptions::default();
            options.http_port = std::env::var("TYPEDB_HTTP_PORT")
                .unwrap_or_else(|_| "8000".into())
                .parse()
                .expect("valid TypeDB HTTP port");
            options.tls = false;
            options.server_version = std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_VERSION")
                .ok()
                .map(|version| version.parse().unwrap());
            options
        },
    )
    .await
    .unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let prefix = std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_PREFIX")
        .unwrap_or_else(|_| "tb_vector_".into());
    let database = format!("{prefix}{}_{nonce}", std::process::id());
    runtime.create_database(&database).await.unwrap();
    Some((runtime, database))
}

/// TypeDB 3.16 requires an index on a vector attribute and checks it when the
/// schema commits: `[SVL63]`, a definite rejection, so nothing was committed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vector_attribute_without_an_index_is_refused_at_commit() {
    let Some((runtime, database)) = live_database().await else {
        return;
    };
    let outcome = async {
        let mut schema = runtime.open_transaction(&database, TxType::Schema).await?;
        schema
            .query(r#"define attribute embedding, value vector(4, "float32");"#)
            .await?;
        Ok::<_, RuntimeError>(schema.commit_classified().await)
    }
    .await;
    runtime.delete_database(&database).await.unwrap();
    runtime.force_close().unwrap();
    let failure = outcome.unwrap().expect_err("TypeDB refuses the schema");

    assert!(failure.failure().retry_safe(), "{failure:?}");
    assert_eq!(
        failure.into_runtime_error().to_string(),
        "Transaction error: Commit failed: [SVL63] TypeDB commit rejected"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn coke_embedding_is_written_read_searched_replaced_and_deleted() {
    let Some((runtime, database)) = live_database().await else {
        return;
    };

    let story = async {
        let mut schema = runtime.open_transaction(&database, TxType::Schema).await?;
        schema.query(SCHEMA).await?;
        schema.commit().await?;

        let mut write = runtime.open_transaction(&database, TxType::Write).await?;
        write
            .query(r#"insert $c isa product, has name "coke"; $w isa product, has name "water";"#)
            .await?;
        write
            .query_with_rows(
                r#"given $embedding: vector(4, "float32");
                match $c isa product, has name "coke";
                update $c has embedding == $embedding;"#,
                given_vector("embedding", &COKE),
            )
            .await?;
        write.commit().await?;

        let mut read = runtime.open_transaction(&database, TxType::Read).await?;
        let stored = rows(
            read.query(r#"match $c isa product, has name "coke", has embedding $e; select $e;"#)
                .await?,
        );
        let fetched = documents(
            read.query(
                r#"match $p isa product, has name $name;
                sort $name;
                fetch { "name": $name, "embedding": $p.embedding };"#,
            )
            .await?,
        );
        let found = rows(read.query_with_rows(SEARCH, query_vector()).await?);
        drop(read);

        let mut write = runtime.open_transaction(&database, TxType::Write).await?;
        write
            .query(
                r#"match $c isa product, has name "coke";
                update $c has embedding vector([0.0, 1.0, 0.0, 0.0], "float32");"#,
            )
            .await?;
        write.commit().await?;
        let mut read = runtime.open_transaction(&database, TxType::Read).await?;
        let replaced = rows(
            read.query(r#"match $c isa product, has name "coke", has embedding $e; select $e;"#)
                .await?,
        );
        let after_replace = rows(read.query_with_rows(SEARCH, query_vector()).await?);
        drop(read);

        let mut write = runtime.open_transaction(&database, TxType::Write).await?;
        write
            .query(
                r#"match $c isa product, has name "coke", has embedding $e;
                delete has $e of $c;"#,
            )
            .await?;
        write.commit().await?;
        let mut read = runtime.open_transaction(&database, TxType::Read).await?;
        let after_delete = rows(
            read.query(r#"match $p isa product, has embedding $e; select $e;"#)
                .await?,
        );
        Ok::<_, RuntimeError>((
            stored,
            fetched,
            found,
            replaced,
            after_replace,
            after_delete,
        ))
    }
    .await;
    runtime.delete_database(&database).await.unwrap();
    runtime.force_close().unwrap();
    let (stored, fetched, found, replaced, after_replace, after_delete) = story.unwrap();

    let coke_bits = COKE.map(f32::to_bits);
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(
        elements(&stored[0]["e"]["value"])
            .iter()
            .map(|element| element.to_bits())
            .collect::<Vec<_>>(),
        coke_bits,
        "{stored:?}"
    );
    assert_eq!(stored[0]["e"]["value_type"], "vector(4, \"float32\")");
    // A fetch document carries the same numbers as the row value.
    assert_eq!(
        fetched,
        [
            json!({ "name": "coke", "embedding": stored[0]["e"]["value"] }),
            json!({ "name": "water", "embedding": null }),
        ]
    );
    assert_eq!(found.len(), 1, "only Coke has a vector: {found:?}");
    assert_eq!(found[0]["name"]["value"], "coke");

    assert_eq!(replaced[0]["e"]["value"], json!([0.0, 1.0, 0.0, 0.0]));
    assert_eq!(
        after_replace,
        Vec::<Value>::new(),
        "the new vector is orthogonal"
    );
    assert_eq!(
        after_delete,
        Vec::<Value>::new(),
        "no product keeps a vector"
    );
}
