//! The Rust guide examples compile together. The guide's purchase
//! lowers to the native step purchase. The writes suite records the same
//! plans and explanation as the purchase built with core steps.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use type_bridge_contract::query_steps::Step;
use type_bridge_orm::step_program::StepProgram;
use type_bridge_schema_codegen::RustEmitter;

mod support;
use support::{Stage, cargo_with_env, repository_root, write_package};

#[path = "../../rust/tests/support/purchase_plan.rs"]
mod purchase_plan;

fn package_from(source: &str) -> type_bridge_schema_codegen::GeneratedPackage {
    let authority = support::authority_with(source, purchase_plan::SCOPE, purchase_plan::PROFILE);
    RustEmitter::new()
        .emit(
            &support::rust_projection_on(source, "purchase.yaml", purchase_plan::PROFILE),
            &authority,
        )
        .expect("purchase package emits")
}

/// Expand the named Rust sections that MkDocs includes from example programs.
fn guide_include(reference: &str) -> String {
    let (path, section) = reference.rsplit_once(':').expect("named snippet");
    let source = fs::read_to_string(repository_root().join(path)).expect("snippet source");
    let (_, rest) = source
        .split_once(&format!("// --8<-- [start:{section}]\n"))
        .expect(reference);
    rest.split_once(&format!("// --8<-- [end:{section}]"))
        .expect(reference)
        .0
        .to_owned()
}

/// Supply the surrounding variables of an application fragment. Examples
/// that declare their imports must bring their own models and traits into scope.
fn wrap_guide_example(path: &str, code: String) -> String {
    let mut context = String::new();
    if !code
        .lines()
        .any(|line| line.trim_start().starts_with("use "))
    {
        context.push_str("use models::*; use type_bridge::raw::TransactionKind;\n");
    }
    if path.ends_with("entities.md") {
        // This page's Person requires both person-id and name.
        context.push_str("use models::IdentifiedPerson as Person;\n");
    }
    if path.ends_with("debugging.md") {
        context.push_str("let plan = purchase(\"O1\");\n");
    }
    let body = if let Some(reference) = code
        .trim()
        .strip_prefix("--8<-- \"")
        .and_then(|s| s.strip_suffix('"'))
    {
        if path.ends_with("concurrency.md")
            && reference == "examples/purchase/rust/main.rs:purchase"
        {
            context.push_str("use type_bridge::step::{Plan, Write};\n");
        }
        guide_include(reference)
    } else {
        code
    };
    if path.ends_with("worked-examples.md")
        || path.ends_with("typed-queries.md")
        || path.ends_with("concurrency.md")
    {
        for hidden in [
            "__legacy",
            "Plan::build",
            ".entities::<",
            ".relations::<",
            "FetchRole",
            "PlanAnswer",
        ] {
            assert!(
                !body.contains(hidden),
                "{path} uses hidden Rust API: {hidden}"
            );
        }
    }
    format!(
        r#"#![allow(unused)]
use super::purchase;

async fn example(
    db: &type_bridge::Database<models::AppSchema>,
    database: &type_bridge::Database<models::AppSchema>,
    mut tx: type_bridge::step::Transaction<models::AppSchema, type_bridge::step::Write>,
    use_proxy: bool,
    iid: &type_bridge::Iid,
) -> Result<(), Box<dyn std::error::Error>> {{
    {context}
    {body}
    ;
    Ok(())
}}
"#
    )
}

fn guide_examples(src: &Path) -> String {
    fs::create_dir_all(src).unwrap();
    let mut examples = String::from(
        "extern crate models as app_models;\nextern crate models as type_bridge_generated_schema;\n",
    );
    for path in [
        "docs/guide/rust.md",
        "docs/guide/attributes.md",
        "docs/guide/concurrency.md",
        "docs/guide/debugging.md",
        "docs/guide/entities.md",
        "docs/guide/generator.md",
        "docs/guide/migrations.md",
        "docs/guide/typed-queries.md",
        "docs/guide/upgrade-3.0.md",
        "docs/guide/worked-examples.md",
        "type-bridge-core/crates/rust/README.md",
    ] {
        let guide = fs::read_to_string(repository_root().join(path)).expect(path);
        let name = Path::new(path)
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .replace(['-', '.'], "_");
        let mut lines = guide.lines().enumerate();
        let mut purchase = false;
        while let Some((line, text)) = lines.next() {
            if text.trim() == "<!-- rust-plan-example:begin -->" {
                purchase = true;
            }
            let Some(language) = text.trim().strip_prefix("```") else {
                continue;
            };
            let code = lines
                .by_ref()
                .map(|(_, text)| text)
                .take_while(|text| text.trim() != "```")
                .collect::<Vec<_>>()
                .join("\n");
            if language == "rust,ignore" || language.split(',').next() != Some("rust") {
                continue;
            }
            assert_eq!(language, "rust", "unhandled fence at {path}:{}", line + 1);
            let module = format!("{}_{}", name.to_ascii_lowercase(), line + 1);
            let file = format!("{module}.rs");
            if purchase {
                fs::write(src.join(&file), code).unwrap();
                writeln!(examples, "include!({file:?});").unwrap();
                purchase = false;
                continue;
            }
            fs::write(src.join(file), wrap_guide_example(path, code)).unwrap();
            writeln!(examples, "mod {module};").unwrap();
        }
    }
    examples
}

fn write_consumer(root: &Path, source: &str) {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    let rust = crates.join("rust").to_string_lossy().replace('\\', "\\\\");
    let contract = crates
        .join("contract")
        .to_string_lossy()
        .replace('\\', "\\\\");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"rust-plan-guide\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nconstraints = []\n\n[dependencies]\nmodels = {{ package = \"type-bridge-generated-schema\", path = \"../generated\" }}\ntype-bridge = {{ path = \"{rust}\" }}\ntype-bridge-contract = {{ path = \"{contract}\" }}\nserde_json = \"1\"\n\n[patch.crates-io]\ntype-bridge = {{ path = \"{rust}\" }}\n\n[workspace]\n"
        ),
    )
    .unwrap();
    fs::write(root.join("src/main.rs"), source).unwrap();
}

/// Compile the guides in one consumer and compare the documented purchase
/// and bulk plans with their native equivalents.
#[test]
fn rust_guide_blocks_compile_and_purchase_matches_native() {
    let stage = Stage::new();
    let schema = include_str!("acceptance/schema-rust-guide.yaml");
    write_package(&package_from(schema), &stage.path().join("generated"));
    let consumer = stage.path().join("consumer");
    let checks = r#"
mod native_purchase;

fn main() {
    use type_bridge::__steps::{Value, insert_many, program};
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::value::CanonicalValue;

    let typed = purchase("O1").explain().unwrap();
    let native = native_purchase::native_purchase::<AppSchema>("O1");
    assert_eq!(typed.canonical_bytes().unwrap(), native.canonical_bytes().unwrap());
    assert_eq!(typed.text(), native.text());

    // Different field shapes give two provider statements in dispatch order.
    let bulk = Doctor::insert_many([Doctor::insert().on_call(true), Doctor::insert()]);
    let doctor = TypeId::new(TypeKind::Entity, "doctor").unwrap();
    let flag = OwnsFactId::new(doctor.clone(), AttributeId::new("on-call").unwrap()).unwrap();
    let rows: Vec<type_bridge::__steps::Row> =
        vec![vec![(flag, Value::literal(CanonicalValue::Boolean(true)))].into(), vec![].into()];
    let native = program::<AppSchema>(&insert_many(doctor, rows)).unwrap().explain().unwrap();
    assert_eq!(native.steps.len(), 2);
    assert_eq!(bulk.explain().unwrap().text(), native.text());
}
"#;
    write_consumer(
        &consumer,
        &format!(
            "#![allow(dead_code)]\n{}\n{checks}",
            guide_examples(&consumer.join("src"))
        ),
    );
    fs::write(
        consumer.join("src/native_purchase.rs"),
        include_str!("../../rust/tests/support/native_purchase.rs"),
    )
    .unwrap();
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
        output.status.success(),
        "guide consumer failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let clippy_output = cargo_with_env(
        &[
            "clippy",
            "--quiet",
            "--manifest-path",
            manifest.to_str().unwrap(),
            "--",
            "-D",
            "warnings",
        ],
        &[],
    );
    assert!(
        clippy_output.status.success(),
        "guide consumer clippy failed\n{}",
        String::from_utf8_lossy(&clippy_output.stderr)
    );
}

/// The `writes` conformance suite runs the hand-built purchase's schema, and
/// its expected purchase bytes are the hand-built purchase under the suite's
/// managed scope, so all four SDK programs are held to the golden plan.
#[test]
fn writes_suite_purchase_bytes_are_the_hand_built_purchase() {
    let suite = repository_root().join("tests/contracts/sdk_conformance/writes/purchase");
    let source = fs::read_to_string(suite.join("schema/fragments/purchase.yaml"))
        .expect("suite schema reads");
    assert_eq!(source, purchase_plan::SOURCE);
    let perf_source = fs::read_to_string(
        repository_root().join("perf/drivers/workspace/schema/fragments/purchase.yaml"),
    )
    .expect("performance driver schema reads");
    assert_eq!(perf_source, purchase_plan::keyed_source());
    let workspace = fs::read_to_string(suite.join("typebridge.yaml")).expect("workspace reads");
    let scope = workspace
        .lines()
        .find_map(|line| line.trim().strip_prefix("managed-scope: "))
        .expect("workspace names its managed scope");
    assert!(workspace.contains(&format!("semantic-profile: {}", purchase_plan::PROFILE)));
    let expected: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(suite.join("expected.json")).expect("expected results read"),
    )
    .expect("expected results parse");
    assert_eq!(expected["semantic_profile"], purchase_plan::PROFILE);
    let registry = writes_registry(&source, "purchase.yaml", scope);
    let program = StepProgram::new(registry, buys_an_item().record().unwrap()).unwrap();
    assert_eq!(
        expected["plans"]["purchase"],
        serde_json::json!(plan_hex(&program))
    );

    let profile = purchase_plan::PROFILE.replace('/', "-");
    let fixture = repository_root().join(format!(
        "tests/contracts/plan/explain/purchase-sdk.{profile}.json"
    ));
    let bytes = program.explain().unwrap().canonical_bytes().unwrap();
    if std::env::var_os("UPDATE_EXPECT").is_some() {
        fs::write(&fixture, &bytes).unwrap();
    }
    assert_eq!(bytes, fs::read(fixture).unwrap());
}

fn buys_an_item() -> Step {
    use type_bridge_contract::{
        id::{AttributeId, RoleId, TypeId, TypeKind},
        migration_assertion::ValueComparator,
        query_plan::ArithOp,
        query_steps::{Thing, Value, insert, plan},
        schema::OwnsFactId,
        value::{CanonicalString, CanonicalValue},
    };

    let attribute = |name| AttributeId::new(name).unwrap();
    let owns = |model: &TypeId, field| OwnsFactId::new(model.clone(), attribute(field)).unwrap();
    let text =
        |word: &str| Value::literal(CanonicalValue::String(CanonicalString::new(word).unwrap()));
    let number = |n| Value::literal(CanonicalValue::Long(n));
    let matching = |model, field, value| {
        let thing = Thing::subtypes(TypeId::new(TypeKind::Entity, model).unwrap());
        thing.and(
            thing
                .field(attribute(field))
                .compare(ValueComparator::Equal, &text(value)),
        )
    };
    let item = matching("item", "item-id", "I1");
    let item = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &number(0)),
    );
    let buyer = matching("account", "account-id", "A1");
    let buyer = buyer.and(buyer.field(attribute("balance")).compare(
        ValueComparator::GreaterOrEqual,
        &item.field(attribute("price")),
    ));

    // Match the funded buyer before taking stock so both checks gate all three writes.
    let matched = buyer.step();
    let take = item.set(vec![(
        owns(item.type_id(), "stock"),
        Value::arith(ArithOp::Sub, item.field(attribute("stock")), number(1)),
    )]);
    let charge = buyer.set(vec![(
        owns(buyer.type_id(), "balance"),
        Value::arith(
            ArithOp::Sub,
            buyer.field(attribute("balance")),
            item.field(attribute("price")),
        ),
    )]);
    let purchase = TypeId::new(TypeKind::Relation, "purchase").unwrap();
    let (record, _) = insert(
        purchase.clone(),
        vec![(owns(&purchase, "order-id"), text("O1"))],
        vec![
            (RoleId::new("purchase", "buyer").unwrap(), buyer),
            (RoleId::new("purchase", "item").unwrap(), item),
        ],
    );
    plan(&[matched, take, charge, record]).count()
}

fn purchase_steps(buyer: &str, staged: bool) -> [Step; 4] {
    use type_bridge_contract::{
        id::{AttributeId, RoleId, TypeId, TypeKind},
        migration_assertion::ValueComparator,
        query_plan::ArithOp,
        query_steps::{Thing, Value, insert},
        schema::OwnsFactId,
        value::{CanonicalString, CanonicalValue},
    };

    let attribute = |name| AttributeId::new(name).unwrap();
    let text =
        |word: &str| Value::literal(CanonicalValue::String(CanonicalString::new(word).unwrap()));
    let number = |n| Value::literal(CanonicalValue::Long(n));
    let get = |model, key, word| {
        Thing::get(
            TypeId::new(TypeKind::Entity, model).unwrap(),
            attribute(key),
            text(word),
        )
    };
    let relation = |name| TypeId::new(TypeKind::Relation, name).unwrap();
    let owns = |model: &TypeId, field| OwnsFactId::new(model.clone(), attribute(field)).unwrap();
    let role = |relation, name| RoleId::new(relation, name).unwrap();

    let store = get("store", "store-name", "b-bay");
    let coke = get("drink", "sku", "coke");
    let account = get("account", "account-id", buyer);
    let shelf = Thing::subtypes(relation("listing"));
    let stock = shelf.field(attribute("stock"));
    let balance = account.field(attribute("balance"));
    let price = coke.field(attribute("price"));
    let shelf = shelf
        .and(shelf.links(role("listing", "seller"), &store))
        .and(shelf.links(role("listing", "product"), &coke))
        .and(stock.compare(ValueComparator::Greater, &number(0)));
    let funded = account.and(balance.compare(ValueComparator::GreaterOrEqual, &price));
    let order = relation("order-line");
    let take = shelf.set(vec![(
        owns(shelf.type_id(), "stock"),
        Value::arith(ArithOp::Sub, shelf.field(attribute("stock")), number(1)),
    )]);
    let pay = funded.set(vec![(
        owns(funded.type_id(), "balance"),
        // A new handle of the price, as each SDK spells every field read: the
        // condition's `price` would be the condition's variable.
        Value::arith(
            ArithOp::Sub,
            funded.field(attribute("balance")),
            coke.field(attribute("price")),
        ),
    )]);
    let matched = funded.step();
    let (purchase, _) = insert(
        order.clone(),
        vec![
            (owns(&order, "order-id"), text(&format!("{buyer}s-coke"))),
            (
                owns(&order, "placed-at"),
                Value::literal(CanonicalValue::DateTime(
                    "2026-12-02T09:00:00".parse().unwrap(),
                )),
            ),
            (owns(&order, "quantity"), number(1)),
        ],
        vec![
            (
                role("order-line", "buyer"),
                if staged { account } else { funded },
            ),
            (role("order-line", "product"), coke),
            (role("order-line", "seller"), store),
        ],
    );
    [matched, pay, take, purchase]
}

fn buys_a_coke(buyer: &str) -> Step {
    // The buyer who can pay is matched first, so every condition comes
    // before the first write.
    let [funded, pay, take, order] = purchase_steps(buyer, false);
    type_bridge_contract::query_steps::plan(&[funded, take, pay, order])
}

fn checks_out_a_coke(buyer: &str) -> [Step; 3] {
    let [_, pay, take, order] = purchase_steps(buyer, true);
    [pay.one(), take.one(), order]
}

fn cancels_an_order(buyer: &str) -> Step {
    use type_bridge_contract::{
        id::{AttributeId, TypeId, TypeKind},
        query_steps::{Thing, Value},
        value::{CanonicalString, CanonicalValue},
    };
    Thing::get(
        TypeId::new(TypeKind::Relation, "order-line").unwrap(),
        AttributeId::new("order-id").unwrap(),
        Value::literal(CanonicalValue::String(
            CanonicalString::new(format!("{buyer}s-coke")).unwrap(),
        )),
    )
    .delete()
}

/// Install the suite's schema and managed scope as the generated SDK does.
fn writes_registry(
    source: &str,
    file: &str,
    scope: &str,
) -> std::sync::Arc<type_bridge_orm::_registry::DescriptorRegistry> {
    use type_bridge_orm::InstalledRuntimeProjection;

    let profile = purchase_plan::PROFILE;
    let authority = support::authority_with(source, scope, profile);
    InstalledRuntimeProjection::try_new(support::rust_projection_on(source, file, profile))
        .unwrap()
        .with_schema_authority(&authority)
        .shared_match_registry()
        .unwrap()
}

fn shop_registry() -> std::sync::Arc<type_bridge_orm::_registry::DescriptorRegistry> {
    let suite = repository_root().join("tests/contracts/sdk_conformance/writes/scenarios");
    let source = fs::read_to_string(suite.join("schema/fragments/shelf.yaml")).unwrap();
    writes_registry(&source, "shelf.yaml", "sdk-writes-scenarios")
}

fn plan_hex(program: &StepProgram) -> Vec<String> {
    program
        .plans()
        .iter()
        .map(|plan| {
            plan.canonical_bytes()
                .unwrap()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        })
        .collect()
}

fn check_shop_plan<const N: usize>(scenario: &str, statements: impl Fn(&str) -> [Step; N]) {
    let suite = repository_root().join("tests/contracts/sdk_conformance/writes/scenarios");
    let registry = shop_registry();
    let stories: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(suite.join("scenarios.json")).unwrap()).unwrap();
    let story = &stories["scenarios"][scenario];
    let setup = story["setup_from"].as_str().unwrap_or(scenario);
    let mut actors = serde_json::Map::new();
    for actor in stories["scenarios"][setup]["cast"].as_array().unwrap() {
        let actor = actor.as_str().unwrap();
        let mut plans = Vec::new();
        for statement in statements(actor) {
            let program = StepProgram::new(registry.clone(), statement.record().unwrap()).unwrap();
            plans.extend(plan_hex(&program));
        }
        actors.insert(actor.to_owned(), serde_json::json!(plans));
    }
    let expected: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(suite.join("expected.json")).unwrap()).unwrap();
    assert_eq!(
        serde_json::Value::Object(actors),
        expected[scenario],
        "{scenario}"
    );
}

fn takes_the_oldest_open_order() -> Step {
    use type_bridge_contract::{
        id::{AttributeId, TypeId, TypeKind},
        query_plan::OrderDirection,
        query_steps::Thing,
    };
    let order = Thing::subtypes(TypeId::new(TypeKind::Relation, "order-line").unwrap());
    let placed_at = order.field(AttributeId::new("placed-at").unwrap());
    order
        .step()
        .sort(vec![(placed_at, OrderDirection::Ascending)])
        .limit(1)
        .delete(&order)
}

fn what_the_stores_sell() -> Step {
    use type_bridge_contract::{
        id::{AttributeId, RoleId, TypeId, TypeKind},
        migration_assertion::ValueComparator,
        query_plan::OrderDirection::Ascending,
        query_steps::{Column, Thing, Value, select},
        value::CanonicalValue,
    };
    let entity = |label: &str| Thing::subtypes(TypeId::new(TypeKind::Entity, label).unwrap());
    let relation = |label: &str| Thing::subtypes(TypeId::new(TypeKind::Relation, label).unwrap());
    let role = |relation: &str, label: &str| RoleId::new(relation, label).unwrap();

    let store = entity("store");
    let shelf = relation("listing");
    let shelf = shelf.and(shelf.links(role("listing", "seller"), &store));
    let item = entity("item");
    let item = item.and(item.field(AttributeId::new("price").unwrap()).compare(
        ValueComparator::Less,
        &Value::literal(CanonicalValue::Long(25)),
    ));
    let item = item.and(shelf.links(role("listing", "product"), &item));
    let line = relation("order-line");
    let line = line
        .and(line.links(role("order-line", "product"), &item))
        .and(line.links(role("order-line", "seller"), &store));
    let buyer = entity("account");
    let buyer = buyer.and(line.links(role("order-line", "buyer"), &buyer));
    let sort = vec![
        (
            store.field(AttributeId::new("store-name").unwrap()),
            Ascending,
        ),
        (item.field(AttributeId::new("price").unwrap()), Ascending),
    ];
    select(vec![
        Column::Model(store),
        Column::Optional(item),
        Column::Collect(buyer),
    ])
    .sort(sort)
}

fn drops_unstocked_items() -> Step {
    use type_bridge_contract::{
        id::{RoleId, TypeId, TypeKind},
        query_steps::Thing,
    };
    let item = Thing::subtypes(TypeId::new(TypeKind::Entity, "item").unwrap());
    let listing = Thing::subtypes(TypeId::new(TypeKind::Relation, "listing").unwrap());
    let listed = listing.links(RoleId::new("listing", "product").unwrap(), &item);
    item.and(listed.not()).delete()
}

/// A store removes its two cheapest sold-out listings, by product price.
fn clears_its_sold_out_shelf(store: &str) -> Step {
    use type_bridge_contract::{
        id::{AttributeId, RoleId, TypeId, TypeKind},
        migration_assertion::ValueComparator,
        query_plan::OrderDirection,
        query_steps::{Thing, Value},
        value::{CanonicalString, CanonicalValue},
    };
    let item = Thing::subtypes(TypeId::new(TypeKind::Entity, "item").unwrap());
    let seller = Thing::get(
        TypeId::new(TypeKind::Entity, "store").unwrap(),
        AttributeId::new("store-name").unwrap(),
        Value::literal(CanonicalValue::String(CanonicalString::new(store).unwrap())),
    );
    let shelf = Thing::subtypes(TypeId::new(TypeKind::Relation, "listing").unwrap());
    let shelf = shelf
        .and(shelf.links(RoleId::new("listing", "seller").unwrap(), &seller))
        .and(shelf.field(AttributeId::new("stock").unwrap()).compare(
            ValueComparator::Equal,
            &Value::literal(CanonicalValue::Long(0)),
        ))
        .and(shelf.links(RoleId::new("listing", "product").unwrap(), &item));
    shelf
        .step()
        .sort(vec![(
            item.field(AttributeId::new("price").unwrap()),
            OrderDirection::Ascending,
        )])
        .limit(2)
        .delete(&shelf)
}

/// Night Owl's listing, at stock 0, of each drink dearer than a cheap one:
/// the rows are pairs (dearer, cheap), so a drink dearer than two cheap
/// drinks reaches the insert twice. With `once`, the dearer drinks are
/// selected and made distinct first, so each is listed once.
fn lists_dearer_drinks(store: &str, once: bool) -> Step {
    use type_bridge_contract::{
        id::{AttributeId, RoleId, TypeId, TypeKind},
        migration_assertion::ValueComparator,
        query_steps::{Column, Thing, Value, insert, plan, select},
        schema::OwnsFactId,
        value::{CanonicalString, CanonicalValue},
    };
    let price = || AttributeId::new("price").unwrap();
    let drink = || Thing::subtypes(TypeId::new(TypeKind::Entity, "drink").unwrap());
    let cheap = drink();
    let cheap = cheap.and(cheap.field(price()).compare(
        ValueComparator::Less,
        &Value::literal(CanonicalValue::Long(10)),
    ));
    let dearer = drink();
    let dearer = dearer.and(
        dearer
            .field(price())
            .compare(ValueComparator::Greater, &cheap.field(price())),
    );
    let seller = Thing::get(
        TypeId::new(TypeKind::Entity, "store").unwrap(),
        AttributeId::new("store-name").unwrap(),
        Value::literal(CanonicalValue::String(CanonicalString::new(store).unwrap())),
    );
    let listing = TypeId::new(TypeKind::Relation, "listing").unwrap();
    let (listed, _) = insert(
        listing.clone(),
        vec![(
            OwnsFactId::new(listing, AttributeId::new("stock").unwrap()).unwrap(),
            Value::literal(CanonicalValue::Long(0)),
        )],
        vec![
            (RoleId::new("listing", "product").unwrap(), dearer.clone()),
            (RoleId::new("listing", "seller").unwrap(), seller),
        ],
    );
    if once {
        plan(&[
            dearer.step(),
            select(vec![Column::Model(dearer)]).distinct(),
            listed,
        ])
    } else {
        listed
    }
}

/// A store puts a Coke listing at stock 0.
fn puts_a_coke_listing(store: &str) -> Step {
    use type_bridge_contract::{
        id::{AttributeId, RoleId, TypeId, TypeKind},
        query_steps::{Thing, Value, put},
        schema::OwnsFactId,
        value::{CanonicalString, CanonicalValue},
    };
    let text =
        |word: &str| Value::literal(CanonicalValue::String(CanonicalString::new(word).unwrap()));
    let coke = Thing::get(
        TypeId::new(TypeKind::Entity, "drink").unwrap(),
        AttributeId::new("sku").unwrap(),
        text("coke"),
    );
    let seller = Thing::get(
        TypeId::new(TypeKind::Entity, "store").unwrap(),
        AttributeId::new("store-name").unwrap(),
        text(store),
    );
    let listing = TypeId::new(TypeKind::Relation, "listing").unwrap();
    put(
        listing.clone(),
        vec![(
            OwnsFactId::new(listing, AttributeId::new("stock").unwrap()).unwrap(),
            Value::literal(CanonicalValue::Long(0)),
        )],
        vec![
            (RoleId::new("listing", "product").unwrap(), coke),
            (RoleId::new("listing", "seller").unwrap(), seller),
        ],
    )
    .0
}

/// The account opened first, by its opening date, gets 5 more.
fn gives_the_first_customer_a_bonus() -> Step {
    use type_bridge_contract::{
        id::{AttributeId, TypeId, TypeKind},
        query_plan::{ArithOp, OrderDirection},
        query_steps::{Thing, Value},
        schema::OwnsFactId,
        value::CanonicalValue,
    };
    let type_id = TypeId::new(TypeKind::Entity, "account").unwrap();
    let balance = AttributeId::new("balance").unwrap();
    let account = Thing::subtypes(type_id.clone());
    account
        .step()
        .sort(vec![(
            account.field(AttributeId::new("opened-at").unwrap()),
            OrderDirection::Ascending,
        )])
        .limit(1)
        .set(
            &account,
            vec![(
                OwnsFactId::new(type_id, balance.clone()).unwrap(),
                Value::arith(
                    ArithOp::Add,
                    account.field(balance),
                    Value::literal(CanonicalValue::Long(5)),
                ),
            )],
        )
}

/// Noor's Paperback: the Book's own author and the SKU and price it
/// inherits from Item, in the model's field order.
fn adds_a_paperback() -> Step {
    use type_bridge_contract::{
        id::{AttributeId, TypeId, TypeKind},
        query_steps::{Value, insert},
        schema::OwnsFactId,
        value::{CanonicalString, CanonicalValue},
    };
    let entity = |label: &str| TypeId::new(TypeKind::Entity, label).unwrap();
    let field = |owner: &str, attribute: &str, value: CanonicalValue| {
        let owns = OwnsFactId::new(entity(owner), AttributeId::new(attribute).unwrap()).unwrap();
        (owns, Value::literal(value))
    };
    let text = |word: &str| CanonicalValue::String(CanonicalString::new(word).unwrap());
    let fields = vec![
        field("book", "author", text("Noor Vale")),
        field("item", "price", CanonicalValue::Long(9)),
        field("item", "sku", text("paperback")),
    ];
    insert(entity("book"), fields, Vec::new()).0
}

#[test]
fn shop_plans_match_each_actors_recording() {
    for story in [
        "alice_cannot_afford_a_coke",
        "danial_and_jack_buy_at_the_same_moment",
        "the_last_coke",
    ] {
        check_shop_plan(story, |buyer| [buys_a_coke(buyer)]);
    }
    check_shop_plan("a_checkout_that_fails_after_paying", checks_out_a_coke);
    check_shop_plan("packers_take_the_open_orders", |_| {
        [takes_the_oldest_open_order()]
    });
    check_shop_plan("jack_cancels_his_order", |buyer| [cancels_an_order(buyer)]);
    check_shop_plan("what_the_stores_sell", |_| [what_the_stores_sell()]);
    check_shop_plan("the_items_nobody_stocks_are_dropped", |_| {
        [drops_unstocked_items()]
    });
    check_shop_plan("b_bay_clears_its_sold_out_shelf", |store| {
        [clears_its_sold_out_shelf(store)]
    });
    check_shop_plan(
        "night_owl_lists_coke_once_for_each_cheaper_drink",
        |store| [lists_dearer_drinks(store, false)],
    );
    check_shop_plan(
        "night_owl_lists_each_dearer_drink_once_after_distinct",
        |store| [lists_dearer_drinks(store, true)],
    );
    check_shop_plan("a_put_answers_both_coke_listings_night_owl_has", |store| {
        [puts_a_coke_listing(store)]
    });
    check_shop_plan(
        "the_first_customer_bonus_skips_an_account_without_an_opening_date",
        |_| [gives_the_first_customer_a_bonus()],
    );
    check_shop_plan("noor_adds_her_paperback_to_the_catalog", |_| {
        [adds_a_paperback()]
    });
}

/// Noor stocks two more books in one `insert_many`.
fn stocks_two_books() -> Step {
    use type_bridge_contract::{
        id::{AttributeId, TypeId, TypeKind},
        query_steps::{Row, Value, insert_many},
        schema::OwnsFactId,
        value::{CanonicalString, CanonicalValue},
    };
    let book = TypeId::new(TypeKind::Entity, "book").unwrap();
    let sku = OwnsFactId::new(
        TypeId::new(TypeKind::Entity, "item").unwrap(),
        AttributeId::new("sku").unwrap(),
    )
    .unwrap();
    let row = |word: &str| {
        let value = CanonicalValue::String(CanonicalString::new(word).unwrap());
        Row::from(vec![(sku.clone(), Value::literal(value))])
    };
    insert_many(book, vec![row("atlas"), row("almanac")])
}

/// Each shop statement explains its lints, whatever its models come back
/// through: the shelf B-bay clears and the order the packers take are cut
/// by a price and a time that can tie; a cancel and a bulk insert cut
/// nothing.
#[test]
fn every_shop_statement_explains_its_lints() {
    let registry = shop_registry();
    let lints = |statement: Step| -> Vec<String> {
        StepProgram::new(registry.clone(), statement.record().unwrap())
            .unwrap()
            .explain()
            .unwrap()
            .lints
            .into_iter()
            .map(|lint| lint.code)
            .collect()
    };
    let window = vec!["lint_window_order".to_owned()];
    assert_eq!(lints(clears_its_sold_out_shelf("B-bay")), window);
    assert_eq!(lints(takes_the_oldest_open_order()), window);
    assert_eq!(lints(cancels_an_order("jack")), Vec::<String>::new());
    assert_eq!(lints(stocks_two_books()), Vec::<String>::new());
}

#[test]
fn generated_builder_setters_preserve_reserved_methods_and_name_overlapping_roles() {
    let source = include_str!("acceptance/schema-rust-builder-names.yaml");
    let projection = support::rust_projection(source, "builder-names.yaml");
    let package = RustEmitter::new()
        .emit(&projection, &support::authority(source))
        .unwrap();
    let stage = Stage::new();
    write_package(&package, &stage.path().join("generated"));
    let consumer = stage.path().join("consumer");
    let manifest = consumer.join("Cargo.toml");
    let positive = r#"use models::*;
fn main() {
    let _ = Shared::X;
    let _ = Shared::X_2;
    let iid = type_bridge::Iid::new("0x1234").unwrap();
    let matched = HelperNames::all().where_iid(&iid);
    let _: type_bridge::step::Expr<Option<String>, AppSchema> = matched.where_iid_();
}
// A field or role named like a builder method gets a trailing `_`; an
// insert answers its model only once every required role is set.
#[allow(dead_code)]
async fn fire(db: &type_bridge::Database<AppSchema>) -> type_bridge::Result<()> {
    let account = Account::all();
    let _: Shared = db.write(Shared::insert().x("text").x_2(&account).one()).await?;
    let names = HelperNames::insert().into_("a").from_("b").clone_("c").into_encoded_create_("d");
    let _: HelperNames = db.write(names.one()).await?;
    let _: Transfer = db.write(Transfer::insert().sender(&account).receiver(&account).one()).await?;
    Ok(())
}"#;
    write_consumer(&consumer, positive);
    let check = || {
        cargo_with_env(
            &[
                "check",
                "--quiet",
                "--manifest-path",
                manifest.to_str().unwrap(),
            ],
            &[],
        )
    };
    let output = check();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(
        consumer.join("src/main.rs"),
        positive.replace(".receiver(&account)", ""),
    )
    .unwrap();
    let output = check();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("the method `one` exists for struct `Insert<Transfer"),
        "{stderr}"
    );
}
