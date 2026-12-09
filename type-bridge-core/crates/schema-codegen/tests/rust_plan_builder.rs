//! The Rust guide examples compile together. The guide's purchase
//! lowers to the native step purchase; the recorded plans of the generated
//! legacy layer build the hand-built purchase's bytes.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use type_bridge_contract::query_steps::Step;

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
            context.push_str("use models::__legacy::Plan; use type_bridge::__legacy::plan::Recording; use type_bridge::{Result, __legacy::staged::PlanAnswer}; type Built = Plan<PlanAnswer>;\n");
        }
        guide_include(reference)
    } else {
        code
    };
    if path.ends_with("worked-examples.md") || path.ends_with("typed-queries.md") {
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
    let rows = vec![vec![(flag, Value::literal(CanonicalValue::Boolean(true)))], vec![]];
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
    let authority = support::authority_with(&source, scope, purchase_plan::PROFILE);
    let bytes = purchase_plan::authored_purchase(
        authority.declared_schema(),
        authority.managed_state().managed_semantic_schema().clone(),
        "O1",
        "I1",
        "A1",
    )
    .canonical_bytes()
    .unwrap();
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(expected["plans"]["purchase"], hex);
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

fn check_shop_plan<const N: usize>(scenario: &str, statements: impl Fn(&str) -> [Step; N]) {
    use type_bridge_orm::{InstalledRuntimeProjection, step_program::StepProgram};

    let suite = repository_root().join("tests/contracts/sdk_conformance/writes/scenarios");
    let source = fs::read_to_string(suite.join("schema/fragments/shelf.yaml")).unwrap();
    let profile = purchase_plan::PROFILE;
    let authority = support::authority_with(&source, "sdk-writes-scenarios", profile);
    let registry = InstalledRuntimeProjection::try_new(support::rust_projection_on(
        &source,
        "shelf.yaml",
        profile,
    ))
    .unwrap()
    .with_schema_authority(&authority)
    .shared_match_registry()
    .unwrap();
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
            plans.extend(program.plans().iter().map(|plan| {
                plan.canonical_bytes()
                    .unwrap()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            }));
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
}

#[test]
fn authoring_helpers_compile_and_record_typed_purchase() {
    let stage = Stage::new();
    let source = include_str!("acceptance/schema-plan-idioms.yaml");
    let projection = support::rust_projection(source, "plan-idioms.yaml");
    let generated = RustEmitter::new()
        .emit(&projection, &support::authority(source))
        .unwrap();
    let create = std::str::from_utf8(generated.get("src/create.rs").unwrap()).unwrap();
    assert!(create.contains("Positional parameters in order: order_id, buyer, item."));
    assert!(create.contains("Positional parameters in order: item_id, price."));
    let helpers = std::str::from_utf8(generated.get("src/plan.rs").unwrap()).unwrap();
    for method in ["__insert_many", "__put_many"] {
        let (row_mapping, metadata) = helpers
            .split(&format!("pub fn {method}("))
            .skip(1)
            .filter_map(|body| body.split_once("}).collect();"))
            .map(|(rows, tail)| {
                (
                    rows,
                    tail.lines()
                        .find(|line| line.contains("p.bulk::<Self>"))
                        .unwrap(),
                )
            })
            .find(|(_, metadata)| metadata.contains("Item::"))
            .unwrap();
        assert!(!row_mapping.contains("owns_id_json"));
        assert_eq!(metadata.matches("owns_id_json()").count(), 3);
    }
    write_package(&generated, &stage.path().join("generated"));
    let consumer = stage.path().join("consumer");
    write_consumer(
        &consumer,
        r#"
use models::*; use models::__legacy::*;
fn main() {
    let plan: Plan<Vec<Purchase>> = Plan::build(|p| {
        let item = Item::matching(p, "I1");
        let item = item.clone().where_(item.stock().gt(0_i64));
        let buyer = Account::matching(p, "A1");
        let buyer = buyer.clone().where_(buyer.balance().ge(item.price()));
        item.set().stock(item.stock() - 1_i64);
        buyer.set().balance(buyer.balance() - item.price());
        Purchase::__insert(p, Purchase::new("O1", &buyer, &item))
    }).unwrap();
    let copied: Plan<Vec<Item>> = Plan::build(|p| {
        let source = Item::matching(p, "I1");
        Item::__insert(p, Item::new("I2", source.price()).stock(source.stock() - 1_i64))
    }).unwrap();
    assert!(!copied.canonical_bytes().unwrap().is_empty());
    let strings: Plan<i64> = Plan::build(|p| {
        let item = Item::matching(p, "I1");
        let item = item.clone().where_(item.item_id().contains("I")).where_(item.item_id().starts_with("I"));
        let text = item.item_id();
        item.where_(text.ends_with("1")).where_(text.like("I.*"));
        p.count()
    }).unwrap();
    assert!(!strings.canonical_bytes().unwrap().is_empty());
    let price_left: Plan<i64> = Plan::build(|p| {
        let item = Item::matching(p, "I1");
        let buyer = Account::matching(p, "A1");
        let _buyer: AccountHandle = buyer.clone().where_(item.price().le(buyer.balance()));
        p.count()
    }).unwrap();
    assert!(!price_left.canonical_bytes().unwrap().is_empty());
    let count: Plan<i64> = Plan::build(|p| {
        Item::matching_by(p).item_id("I1").stock(2_i64).handle();
        p.count()
    }).unwrap();
    assert!(!count.canonical_bytes().unwrap().is_empty());
    let duplicate = Plan::<i64>::build(|p| {
        Item::matching_by(p).stock(1_i64).stock(2_i64).handle();
        p.count()
    }).unwrap_err();
    assert_eq!(duplicate.code(), "plan_duplicate_match_field");
    let updated: Plan<Vec<Item>> = Plan::build(|p| {
        let item = Item::matching(p, "I1");
        let updated: Plan<Vec<Item>> = item.set().stock(1_i64).into();
        updated
    }).unwrap();
    assert!(updated.writes());
    let item = Item::exact().where_(Item::ITEM_ID.eq("I1"));
    let mixed = select((&item, item.stock()));
    let scalars = select((item.stock(), item.item_id()));
    fn answers<T>(_: &impl IntoPlan<Out = T>) {}
    answers::<Vec<(Item, Option<i64>)>>(&mixed);
    answers::<Vec<(Option<i64>, String)>>(&scalars);
    mixed.explain().unwrap();
    scalars.explain().unwrap();
    let bulk: Plan<Vec<Item>> = Plan::build(|p| Item::__insert_many(p, [
        Item::new("I1", 3),
        Item::new("I2", 4).stock(2),
    ])).unwrap();
    assert!(bulk.writes());
    assert_eq!(bulk.canonical_bytes().unwrap_err().code(), "plan_batch_split");
    assert_eq!(bulk.explain().unwrap_err().code(), "plan_batch_split");
    let empty: Plan<Vec<Item>> = Plan::build(|p| Item::__put_many(p, [])).unwrap();
    assert!(empty.writes());
    assert_eq!(empty.canonical_bytes().unwrap_err().code(), "plan_batch_split");
    assert!(plan.writes());
    assert!(!plan.canonical_bytes().unwrap().is_empty());
}
"#,
    );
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
        "authoring consumer failed\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let output = cargo_with_env(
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
        output.status.success(),
        "authoring consumer clippy failed\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for (source, expected) in [
        (
            r#"use models::*; use models::__legacy::*; fn main() { let mut leaked = None; let _: Plan<i64> = Plan::build(|p| { leaked = Some(Item::matching(p,"key")); p.count() }).unwrap(); leaked.unwrap().delete(); }"#,
            "escapes",
        ),
        (
            r#"use models::*; use models::__legacy::*; fn mixed(role: AccountRef) { let _: Plan<i64> = Plan::build(|p| { let item = Item::matching(p,"key"); let _ = Purchase::new(item.item_id(),role,&item); p.count() }).unwrap(); } fn main() {}"#,
            "manager mode",
        ),
        (
            "use models::*; use models::__legacy::*; use type_bridge::__legacy::plan::recording::RecordingInput; fn recording_to_manager(input: ItemNew<RecordingInput>, db: &type_bridge::Database<AppSchema>) { drop(db.entities::<Item>().insert(input)); } fn main() {}",
            "concrete role players in manager mode",
        ),
        (
            "use models::*; use models::__legacy::*; use type_bridge::__legacy::plan::recording::{ManagerInput,Recording}; fn manager_to_recording(p: &mut Recording<AppSchema>, input: PurchaseNew<ManagerInput>) { Purchase::__insert(p,input); } fn main() {}",
            "bound expressions and handles in recording mode",
        ),
        (
            "use models::*; use models::__legacy::*; use type_bridge::__legacy::plan::recording::{RecordingInput,Recording}; fn nonliteral_to_bulk(p: &mut Recording<AppSchema>, input: ItemNew<RecordingInput>) { Item::__insert_many(p,[input]); } fn main() {}",
            "LiteralInput",
        ),
        (
            r#"use models::*; use models::__legacy::*; fn main() { let _: Plan<Vec<Purchase>> = Plan::build(|p| { let item = Item::matching(p, "I1"); let buyer = Account::matching(p, "A1"); Purchase::__insert(p, Purchase::new(&buyer, &item)) }).unwrap(); }"#,
            "3 arguments",
        ),
        (
            r#"use models::*; use models::__legacy::*; fn main() { let _: Plan<Vec<Purchase>> = Plan::build(|p| { let item = Item::matching(p, "I1"); Purchase::__insert(p, Purchase::new("O1", &item, &item)) }).unwrap(); }"#,
            "PurchaseBuyerPlayer",
        ),
        (
            r#"use models::*; use models::__legacy::*; fn main() { let _: Plan<i64> = Plan::build(|p| { let item = Item::matching(p, "I1"); let buyer = Account::matching(p, "A1"); let _ = buyer.clone().where_(item.item_id().eq(buyer.balance())); p.count() }).unwrap(); }"#,
            "Comparable<String>",
        ),
        (
            r#"use models::*; use models::__legacy::*; fn main() { let _: Plan<i64> = Plan::build(|p| { let item = Item::matching(p, "I1"); let buyer = Account::matching(p, "A1"); let _ = buyer.clone().where_(item.item_id().le(buyer.balance())); p.count() }).unwrap(); }"#,
            "String: OrderedValued",
        ),
    ] {
        fs::write(consumer.join("src/main.rs"), source).unwrap();
        let output = cargo_with_env(
            &[
                "check",
                "--quiet",
                "--manifest-path",
                manifest.to_str().unwrap(),
            ],
            &[],
        );
        assert!(
            !output.status.success(),
            "invalid authoring consumer compiled"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "unexpected compiler refusal: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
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
    let positive = r#"use models::*; use models::__legacy::*;
fn main() {
    let _ = Shared::X;
    let _ = Shared::X_2;
    let iid = type_bridge::Iid::new("0x1234").unwrap();
    let matched = HelperNames::all().where_iid(&iid);
    let _: type_bridge::step::Expr<Option<String>, AppSchema> = matched.where_iid_();
    let _: Plan<Vec<Shared>> = Plan::build(|p| {
        let account = Account::matching(p);
        Shared::__insert(p, Shared::new().x("text").x_2(&account))
    }).unwrap();
    HelperNames::new().into_("a").from_("b").clone_("c").into_encoded_create_("d").build().unwrap();
    let _: Plan<Vec<Transfer>> = Plan::build(|p| {
        let sender = Account::matching(p);
        let receiver = Account::matching(p);
        Transfer::__insert(p, Transfer::new().sender(&sender).receiver(&receiver))
    }).unwrap();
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
        positive.replace(
            "Transfer::new().sender(&sender).receiver(&receiver)",
            "Transfer::new(&sender, &receiver)",
        ),
    )
    .unwrap();
    let output = check();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("0 arguments"));
}
