//! A generated step insert writes every value of a multi-valued field,
//! against a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT); run it
//! explicitly with `-- --ignored`.

use std::fs;
use std::path::{Path, PathBuf};

use type_bridge_schema_codegen::RustEmitter;

mod support;
use support::{Stage, cargo_with_env, write_package};

const SOURCE: &str = "format: typebridge.schema/v2
attributes:
  person-id: { value: string }
  nickname: { value: string }
  tag: { value: string }
entities:
  person:
    owns:
      person-id: { key: true }
      nickname: { card: { min: 0, max: 5 } }
      tag: { card: { min: 1, max: 3 } }
";
const PROFILE: &str = "typedb-3.13.6/v1";

const CONSUMER: &str = r##"use models::*;
use type_bridge::raw::TransactionKind;

fn options() -> type_bridge::ConnectionOptions {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1729".into());
    let port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let name = std::env::var("TB_STEP_INSERT_DATABASE")
        .unwrap_or_else(|_| format!("type_bridge_step_insert_{}", std::process::id()));
    type_bridge::ConnectionOptions::new(address, name).http_port(port.parse().unwrap())
}

fn values<T>(values: &[T], value: impl Fn(&T) -> &String) -> Vec<String> {
    let mut values: Vec<_> = values.iter().map(|v| value(v).clone()).collect();
    values.sort();
    values
}

async fn run(db: &type_bridge::Database<AppSchema>) -> type_bridge::Result<()> {
    let ada: Person = db
        .write(Person::insert("p1", ["t1", "t2"]).nickname(["Ada", "Countess"]))
        .await?;
    assert_eq!(values(ada.nickname(), |v| v.value()), ["Ada", "Countess"]);
    assert_eq!(values(ada.tag(), |v| v.value()), ["t1", "t2"]);
    let read = db.read(Person::get("p1")).await?.expect("p1 is stored");
    assert_eq!(values(read.nickname(), |v| v.value()), ["Ada", "Countess"]);
    assert_eq!(values(read.tag(), |v| v.value()), ["t1", "t2"]);

    // An optional list may be empty; a required one may not.
    let quiet: Person = db
        .write(Person::insert("p2", ["t3"]).nickname(Vec::<String>::new()))
        .await?;
    assert!(quiet.nickname().is_empty());
    let refused = db
        .write(Person::insert("p3", Vec::<String>::new()))
        .await
        .expect_err("an empty required list is refused");
    assert_eq!(refused.code().as_str(), "missing_required_member");
    assert_eq!(format!("{:?}", refused.path()), r#"[Field("tag")]"#);
    assert!(db.read(Person::get("p3")).await?.is_none(), "nothing was sent");
    Ok(())
}

#[tokio::main]
async fn main() -> type_bridge::Result<()> {
    let unbound = type_bridge::Database::connect(options()).await?;
    unbound.create_database().await?;
    unbound
        .execute_query(
            "define attribute person-id, value string; attribute nickname, value string; \
             attribute tag, value string; entity person, owns person-id @key, \
             owns nickname @card(0..5), owns tag @card(1..3);",
            TransactionKind::Schema,
        )
        .await?;
    let db = unbound.with_schema(SCHEMA)?;
    let outcome = run(&db).await;
    type_bridge::Database::connect(options()).await?.delete_database().await?;
    outcome?;
    println!("step inserts wrote every value");
    Ok(())
}
"##;

fn write_consumer(root: &Path) {
    let rust = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("rust")
        .to_string_lossy()
        .replace('\\', "\\\\");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"rust-step-insert-live\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\nmodels = {{ package = \"type-bridge-generated-schema\", path = \"../generated\" }}\ntokio = {{ version = \"1\", features = [\"macros\", \"rt-multi-thread\"] }}\ntype-bridge = {{ path = \"{rust}\" }}\n\n[patch.crates-io]\ntype-bridge = {{ path = \"{rust}\" }}\n\n[workspace]\n"
        ),
    )
    .unwrap();
    fs::write(root.join("src/main.rs"), CONSUMER).unwrap();
}

/// Several values of a multi-valued field, and of a required one, are
/// written by one insert and read back; an empty required list is refused
/// before any I/O.
#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn generated_step_insert_writes_each_value_of_a_multi_valued_field() {
    let stage = Stage::new();
    let authority = support::authority_with(SOURCE, "rust-step-insert", PROFILE);
    let package = RustEmitter::new()
        .emit(
            &support::rust_projection_on(SOURCE, "step-insert.yaml", PROFILE),
            &authority,
        )
        .expect("the step insert package emits");
    write_package(&package, &stage.path().join("generated"));
    let consumer = stage.path().join("consumer");
    write_consumer(&consumer);
    let output = cargo_with_env(
        &[
            "run",
            "--quiet",
            "--manifest-path",
            consumer.join("Cargo.toml").to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("step inserts wrote every value"),
        "live step insert consumer failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
