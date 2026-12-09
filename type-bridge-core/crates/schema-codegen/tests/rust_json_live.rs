//! The shop's Coke from a supplier feed's JSON to a stored item and back,
//! through a generated Rust package, against a live TypeDB
//! (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT). Run it with `-- --ignored`.

use std::fs;
use std::path::Path;

use type_bridge_schema_codegen::RustEmitter;

mod support;
use support::{Stage, cargo_with_env, write_package};

/// The shop the TypeScript and Python stories use too.
const SOURCE: &str = include_str!("../../node/tests/fixtures/json-shop/schema.yaml");
const DEFINE: &str = include_str!("../../node/tests/fixtures/json-shop/provider.tql");
const PROFILE: &str = "typedb-3.13.6/v1";

const CONSUMER: &str = r##"use models::*;
use type_bridge::raw::TransactionKind;

/// The supplier's feed for Coke: what TypeDB's `fetch { $i.* }` prints
/// for the stored item, keys sorted and tags in TypeDB's order.
const FEED: &str = r#"{"in-stock":true,"made-on":"2026-12-09","name":"Coke","price":"1.25dec","shelf-life":"P1Y2M3DT4H5M6.789000000S","size":"small","sold-at":"2026-12-09T10:15:30.123456789+09:00","stock":19,"stocked-at":"2026-12-09T10:15:30.123456789","tag":["cold","fizzy"],"weight":0.5}"#;

fn options() -> type_bridge::ConnectionOptions {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1729".into());
    let port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let name = std::env::var("TB_JSON_LIVE_DATABASE")
        .unwrap_or_else(|_| format!("type_bridge_json_live_{}", std::process::id()));
    type_bridge::ConnectionOptions::new(address, name).http_port(port.parse().unwrap())
}

async fn story(db: &type_bridge::Database<AppSchema>) -> Result<(), Box<dyn std::error::Error>> {
    // The feed becomes a model, is put, and is read back.
    let coke: type_bridge::Create<Item> = serde_json::from_str(FEED)?;
    db.write(Item::put_from(coke).one()).await?;
    let stored = db.read(Item::get("Coke").one()).await?;
    assert_eq!(*stored.stock().value(), 19);

    // Printed, it is the feed again, and it loads again.
    let printed = serde_json::to_string(&stored)?;
    assert_eq!(printed, FEED);
    serde_json::from_str::<type_bridge::Create<Item>>(&printed)?;

    // Coke is taken off the shelf; the read model is put back without naming
    // a field, and the new Coke prints as the feed: the put wrote every field.
    db.write(Item::get("Coke").delete()).await?;
    let restored = db.write(Item::put_from(&stored).one()).await?;
    assert_ne!(restored.iid(), stored.iid());
    let reread = db.read(Item::get("Coke").one()).await?;
    assert_eq!(serde_json::to_string(&reread)?, FEED);

    // A feed that writes the name in lowercase breaks the schema's regex:
    // it is refused while loading, with the core's code.
    let refused = type_bridge::Create::<Item>::from_json(&FEED.replace("Coke", "coke"))
        .expect_err("the name regex wants a capital");
    assert_eq!(refused.code().as_str(), "regex_constraint_violation");
    let through_serde = serde_json::from_str::<type_bridge::Create<Item>>(&FEED.replace("Coke", "coke"))
        .expect_err("serde reports the same refusal");
    assert!(through_serde.to_string().starts_with("regex_constraint_violation"), "{through_serde}");
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let unbound = type_bridge::Database::connect(options()).await?;
    unbound.create_database().await?;
    unbound.execute_query(DEFINE, TransactionKind::Schema).await?;
    let db = unbound.with_schema(SCHEMA)?;
    let outcome = story(&db).await;
    type_bridge::Database::connect(options()).await?.delete_database().await?;
    outcome?;
    println!("the Coke story held");
    Ok(())
}
"##;

fn write_consumer(root: &Path) {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    let rust = crates.join("rust");
    fs::write(
        root.join("Cargo.toml"),
        format!(
            r#"[package]
name = "rust-json-live"
version = "0.0.0"
edition = "2024"

[patch.crates-io]
type-bridge = {{ path = {rust:?} }}

[workspace]

[dependencies]
models = {{ package = "type-bridge-generated-schema", path = "../generated" }}
type-bridge = {{ path = {rust:?} }}
tokio = {{ version = "1", features = ["macros", "rt-multi-thread"] }}
serde_json = "1"
"#
        ),
    )
    .unwrap();
    fs::write(
        root.join("src/main.rs"),
        format!("const DEFINE: &str = {DEFINE:?};\n{CONSUMER}"),
    )
    .unwrap();
}

/// A supplier feed's JSON for the shop's Coke loads as a model, is put,
/// read back, printed as the same JSON, and loads again. When Coke is
/// removed, putting the read model back restores every field it held. A
/// feed that breaks the name regex is refused while loading, with the
/// core's code.
#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn the_cokes_feed_json_is_stored_and_printed_back() {
    let stage = Stage::new();
    let authority = support::authority_with(SOURCE, "rust-json-live", PROFILE);
    let package = RustEmitter::new()
        .emit(
            &support::rust_projection_on(SOURCE, "json-live.yaml", PROFILE),
            &authority,
        )
        .expect("the shop package emits");
    write_package(&package, &stage.path().join("generated"));
    let consumer = stage.path().join("consumer");
    write_consumer(&consumer);
    let manifest = consumer.join("Cargo.toml");
    let output = cargo_with_env(
        &[
            "run",
            "--quiet",
            "--manifest-path",
            manifest.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("the Coke story held"),
        "live JSON consumer failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
