//! The Phase-8 integration smoke: from an empty workspace, author schema,
//! generate and apply migrations, run typed queries, evolve the schema, and
//! replay the whole history into an empty database.
//!
//! Model/code generation for the binding targets is exercised by the
//! generator parity suites (Python `render_models_json`, Node
//! `renderModelsJson`, and the dts-parity lane); this smoke covers the
//! workspace-to-database journey through the real `type-bridge` binary.
//!
//! Requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT); run with
//! `-- --ignored`.

use std::fs;
use std::path::Path;
use std::process::Command;

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
use type_bridge_contract::query_plan::{Operation, PlanSpec, QueryPlan, Stage};
use type_bridge_contract::query_plan::{OrderDirection, OrderTerm, QueryOutput, QueryPattern};
use type_bridge_contract::schema::{
    DeclaredSchema, DocumentId, OwnsFact, OwnsFactId, SchemaFact, SourceSpan, SourcedSchemaFact,
    SubFact, SubFactId, TypeFact, ValueFact, ValueFactId, encode_declared_schema,
};
use type_bridge_contract::value::ValueTypeTag;
use type_bridge_orm::TxType;
use type_bridge_orm::plan_authority::QueryAuthority;
use type_bridge_orm::session::database::Database;
use type_bridge_orm::session::staged::TransactionOptions;
use type_bridge_orm::{ConnectOptions, SecureConnectOptions, TlsMode};

mod support;

const MANAGED_SCOPE: &str = "e2e-smoke";
/// Environment variable naming the workspace semantic profile the live suite
/// runs under; the CLI requires the TypeDB server that profile pairs with.
const PROFILE_ENV: &str = "TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE";

fn live_profile() -> String {
    let profile = std::env::var(PROFILE_ENV).unwrap_or_else(|_| "typedb-3.13.6/v1".to_owned());
    let id = type_bridge_contract::fingerprint::SemanticProfileId::new(&profile)
        .unwrap_or_else(|error| panic!("{PROFILE_ENV}={profile:?} is invalid: {error}"));
    assert!(
        type_bridge_schema_migration_typedb::require_supported_migration_profile(&id).is_ok(),
        "{PROFILE_ENV}={profile} cannot run connected migrations"
    );
    profile
}

fn connect_options(http_port: &str) -> ConnectOptions {
    let http_port = http_port.parse::<u16>().unwrap_or_else(|error| {
        panic!(
            "TYPEDB_HTTP_PORT must be an integer from 1 through 65535, got {http_port:?}: {error}"
        )
    });
    assert_ne!(
        http_port, 0,
        "TYPEDB_HTTP_PORT must be an integer from 1 through 65535, got \"0\""
    );
    {
        let mut options = ConnectOptions::default();
        options.http_port = http_port;
        options
    }
}

fn run_cli(workspace: &Path, arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_type-bridge"))
        .current_dir(workspace)
        .args(arguments)
        .output()
        .expect("the type-bridge binary runs")
}

fn assert_success(output: &std::process::Output, step: &str) {
    assert!(
        output.status.success(),
        "{step} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn write_manifest(workspace: &Path, address: &str, http_port: &str, databases: &[(&str, &str)]) {
    let mut environments = String::new();
    for (name, database) in databases {
        environments.push_str(&format!(
            "  {name}:\n    database: {database}\n    uri: {address}\n    \
             http-port: '{http_port}'\n    migrate: 'true'\n    credential:\n      \
             username: env:TYPEDB_USERNAME\n      password: env:TYPEDB_PASSWORD\n",
        ));
    }
    let profile = live_profile();
    fs::write(
        workspace.join("typebridge.yaml"),
        format!(
            "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  \
             ownership: exclusive\n  managed-scope: {MANAGED_SCOPE}\ncompatibility:\n  \
             semantic-profile: {profile}\nmigrations:\n  directory: migrations/v2\n  \
             app-label: smoke\nenvironments:\n{environments}",
        ),
    )
    .expect("manifest writes");
}

fn write_tls_manifest(workspace: &Path, address: &str, http_port: u16, database: &str) {
    let profile = live_profile();
    fs::write(
        workspace.join("typebridge.yaml"),
        format!(
            "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n  \
             ownership: exclusive\n  managed-scope: {MANAGED_SCOPE}\ncompatibility:\n  \
             semantic-profile: {profile}\nmigrations:\n  directory: migrations/v2\n  \
             app-label: smoke\nenvironments:\n  tls-live:\n    database: {database}\n    \
             uri: {address}\n    http-port: '{http_port}'\n    tls: 'true'\n    \
             tls-root-ca: certs/root-ca.pem\n    migrate: 'true'\n    credential:\n      \
             username: env:TYPEDB_USERNAME\n      password: env:TYPEDB_PASSWORD\n",
        ),
    )
    .expect("TLS manifest writes");
}

fn declared_bytes_with_nickname(include_nickname: bool) -> Vec<u8> {
    let person = TypeId::new(TypeKind::Entity, "person").unwrap();
    let name = AttributeId::new("name").unwrap();
    let mut facts = vec![
        SchemaFact::Type(TypeFact::new(person.clone()).unwrap()),
        SchemaFact::Type(TypeFact::new(TypeId::new(TypeKind::Attribute, "name").unwrap()).unwrap()),
        SchemaFact::Value(ValueFact::new(
            ValueFactId::new(name.clone()),
            ValueTypeTag::String,
        )),
        SchemaFact::Owns(OwnsFact::new(
            OwnsFactId::new(person.clone(), name.clone()).unwrap(),
        )),
    ];
    if include_nickname {
        let nickname = AttributeId::new("nickname").unwrap();
        let employee = TypeId::new(TypeKind::Entity, "employee").unwrap();
        facts.push(SchemaFact::Type(
            TypeFact::new(TypeId::new(TypeKind::Attribute, "nickname").unwrap()).unwrap(),
        ));
        facts.push(SchemaFact::Value(ValueFact::new(
            ValueFactId::new(nickname.clone()),
            ValueTypeTag::String,
        )));
        facts.push(SchemaFact::Owns(OwnsFact::new(
            OwnsFactId::new(person.clone(), nickname).unwrap(),
        )));
        facts.push(SchemaFact::Type(TypeFact::new(employee.clone()).unwrap()));
        facts.push(SchemaFact::Sub(SubFact::new(
            SubFactId::new(employee, person).unwrap(),
        )));
    }
    let sourced = facts.into_iter().enumerate().map(|(index, fact)| {
        let byte = u64::try_from(index).unwrap();
        let line = u32::try_from(index + 1).unwrap();
        SourcedSchemaFact::new(
            fact,
            SourceSpan::new(
                DocumentId::new("e2e-smoke").unwrap(),
                byte,
                byte + 1,
                line,
                1,
                line,
                2,
            )
            .unwrap(),
        )
    });
    let declared =
        DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), sourced).unwrap();
    encode_declared_schema(&declared).unwrap()
}

fn person_name_plan(authority: &QueryAuthority) -> QueryPlan {
    let binding = |id: u16, variable: &str| {
        AssertionBinding::new(
            BindingId::new(id).unwrap(),
            QueryVariable::new(variable).unwrap(),
        )
    };
    QueryPlan::new(
        PlanSpec {
            bindings: vec![binding(0, "person"), binding(1, "name")],
            inputs: vec![],
            functions: vec![],
            given_rows: None,
            operation: Operation::Rows,
            pipeline: vec![
                Stage::Match {
                    patterns: vec![
                        QueryPattern::Isa {
                            binding: BindingId::new(0).unwrap(),
                            include_subtypes: true,
                            type_id: TypeId::new(TypeKind::Entity, "person").unwrap(),
                        },
                        QueryPattern::Has {
                            attribute: BindingId::new(1).unwrap(),
                            attribute_id: AttributeId::new("name").unwrap(),
                            owner: BindingId::new(0).unwrap(),
                        },
                    ]
                    .into_iter()
                    .map(Into::into)
                    .collect(),
                },
                Stage::Sort {
                    terms: vec![OrderTerm::new(
                        BindingId::new(1).unwrap(),
                        OrderDirection::Ascending,
                    )],
                },
            ],
            output: QueryOutput::Rows {
                columns: vec![BindingId::new(0).unwrap(), BindingId::new(1).unwrap()],
            },
            managed_semantics: authority
                .context()
                .managed_state()
                .managed_semantic_schema()
                .clone(),
        },
        authority.declared(),
    )
    .unwrap()
}

async fn execute_plan(
    database: &Database,
    plan: &QueryPlan,
) -> Result<String, Box<dyn std::error::Error>> {
    let mut transaction = database.transaction(TransactionOptions::default());
    let answer = transaction.stage_plan(plan)?;
    transaction.commit().await?;
    Ok(format!("{:?}", answer.get()?))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn empty_workspace_to_replayed_history_live() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into());
    let http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    // SAFETY: test process, set before any CLI child spawns.
    unsafe {
        std::env::set_var("TYPEDB_USERNAME", &username);
        std::env::set_var("TYPEDB_PASSWORD", &password);
    }
    let primary = support::live_database_name("tb_e2e_smoke");
    let replay = format!("{primary}_replay");

    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    write_manifest(
        root,
        &address,
        &http_port,
        &[("live", &primary), ("replay", &replay)],
    );

    // Author the first schema and check it offline. The schema root is a
    // schema-set manifest listing fragment documents.
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n\
         entities:\n  person: { owns: [name] }\n",
    )
    .expect("schema writes");
    assert_success(&run_cli(root, &["schema", "check"]), "schema check");

    // Generate and apply the first migration.
    assert_success(
        &run_cli(root, &["migration", "make", "--name", "init"]),
        "migration make init",
    );
    assert!(
        root.join("migrations/v2/0001_init.tbmigration.json")
            .exists()
    );
    assert_success(
        &run_cli(root, &["migration", "apply", "--environment", "live"]),
        "migration apply init",
    );
    assert_success(
        &run_cli(root, &["migration", "verify", "--environment", "live"]),
        "migration verify init",
    );

    // Run a typed query against the migrated database.
    let database = Database::connect_with_options(
        &address,
        &primary,
        &username,
        &password,
        connect_options(&http_port),
    )
    .await
    .expect("primary connects");
    database
        .execute_raw(
            "insert $a isa person, has name \"ada\"; \
             $b isa person, has name \"bob\";",
            TxType::Write,
        )
        .await
        .expect("data inserts");
    let authority = QueryAuthority::from_declared_bytes(
        &declared_bytes_with_nickname(false),
        MANAGED_SCOPE,
        &live_profile(),
    )
    .expect("first authority");
    let plan = person_name_plan(&authority);
    let outcome = execute_plan(&database, &plan).await.expect("typed query");
    assert!(outcome.contains("\"ada\""), "{outcome}");
    assert!(outcome.contains("\"bob\""), "{outcome}");

    // Evolve the schema and migrate forward.
    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n  \
         nickname: { value: string }\nentities:\n  person: { owns: [name, nickname] }\n  \
         employee: { sub: { type: person } }\n",
    )
    .expect("schema evolves");
    assert_success(
        &run_cli(root, &["migration", "make", "--name", "nickname"]),
        "migration make nickname",
    );
    assert!(
        root.join("migrations/v2/0002_nickname.tbmigration.json")
            .exists(),
    );
    // A historical refusal may leave a plan before any group has run.
    // Exercise inspection and recovery through the actual CLI binary.
    {
        use std::collections::BTreeSet;
        use std::sync::Arc;
        use type_bridge_schema_migration::{
            ExecutionScope, LeaseHolderId, MigrationApplyTarget, MigrationExecutionJournal,
            MigrationLeaseStore, MigrationSafetyPolicy, PlanRecord, SchemaLoweringBinding,
            build_verified_migration_apply_plan,
        };
        use type_bridge_schema_migration_typedb::{
            TypeDbExecutionBinding, TypeDbMigrationRunner, TypeDbMigrationStore,
            VerifiedMigrationCatalog, derived_journal_database_name,
            execution_capability_vocabulary,
        };
        let context = type_bridge_schema::ManagedDeltaContext::new(
            type_bridge_contract::managed_scope::ManagedScopeId::new(MANAGED_SCOPE).unwrap(),
            type_bridge_contract::fingerprint::SemanticProfileId::new(live_profile()).unwrap(),
            execution_capability_vocabulary().unwrap(),
        );
        let managed = Arc::new(
            Database::connect_with_options(
                &address,
                &primary,
                &username,
                &password,
                connect_options(&http_port),
            )
            .await
            .unwrap(),
        );
        let journal = Arc::new(
            Database::connect_with_options(
                &address,
                &derived_journal_database_name(&primary),
                &username,
                &password,
                connect_options(&http_port),
            )
            .await
            .unwrap(),
        );
        let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
        let genesis =
            DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), []).unwrap();
        let runner = TypeDbMigrationRunner::new(
            Arc::clone(&managed),
            Arc::clone(&journal),
            genesis,
            context.clone(),
            lowering.clone(),
            MigrationSafetyPolicy::default_policy(),
        );
        let graph = runner.discover(&root.join("migrations/v2")).unwrap();
        let basis = graph
            .manifests()
            .filter(|(id, _)| id.name().as_str() == "0001_init")
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>();
        let plan = build_verified_migration_apply_plan(
            &graph,
            &basis,
            &MigrationApplyTarget::DefaultHead,
            &context,
            &lowering,
            &MigrationSafetyPolicy::default_policy(),
            &[],
        )
        .unwrap();
        let binding = TypeDbExecutionBinding::new(managed, journal, context.clone()).unwrap();
        let catalog = VerifiedMigrationCatalog::new(graph.manifests().map(|(_, m)| m)).unwrap();
        let store = TypeDbMigrationStore::new(&binding, catalog)
            .unwrap()
            .bind_plan(&plan)
            .unwrap();
        let holder = LeaseHolderId::new("cli-stuck-plan-fixture").unwrap();
        let lease = store
            .acquire(&ExecutionScope::new(context.scope_id().clone()), &holder)
            .await
            .unwrap();
        let record = PlanRecord::from_verified_plan(
            &lease,
            &plan,
            plan.applied_migrations(),
            plan.source_state().unwrap(),
        )
        .unwrap();
        store.begin_plan(&lease, record).await.unwrap();
        store.release(&lease).await.unwrap();
    }
    assert_failure_contains(
        &run_cli(root, &["migration", "verify", "--environment", "live"]),
        "verify stuck plan",
        "migration_typedb_open_plan",
    );
    assert_success(
        &run_cli(
            root,
            &["migration", "abandon-plan", "--environment", "live"],
        ),
        "abandon stuck plan",
    );
    assert_success(
        &run_cli(
            root,
            &["migration", "abandon-plan", "--environment", "live"],
        ),
        "repeat abandonment",
    );
    assert_success(
        &run_cli(root, &["migration", "apply", "--environment", "live"]),
        "migration apply nickname",
    );
    assert_success(
        &run_cli(root, &["migration", "verify", "--environment", "live"]),
        "migration verify nickname",
    );

    // The evolved schema serves the same typed query plus the new attribute.
    database
        .execute_raw(
            "match $a isa person, has name \"ada\"; \
             insert $a has nickname \"lovelace\";",
            TxType::Write,
        )
        .await
        .expect("evolved data inserts");
    let evolved_authority = QueryAuthority::from_declared_bytes(
        &declared_bytes_with_nickname(true),
        MANAGED_SCOPE,
        &live_profile(),
    )
    .expect("evolved authority");
    let evolved_plan = person_name_plan(&evolved_authority);
    let outcome = execute_plan(&database, &evolved_plan)
        .await
        .expect("evolved typed query");
    assert!(outcome.contains("\"ada\""), "{outcome}");

    // Replay the complete history from an empty database.
    assert_success(
        &run_cli(root, &["migration", "apply", "--environment", "replay"]),
        "migration replay",
    );
    assert_success(
        &run_cli(root, &["migration", "verify", "--environment", "replay"]),
        "migration replay verify",
    );
    let replayed = Database::connect_with_options(
        &address,
        &replay,
        &username,
        &password,
        connect_options(&http_port),
    )
    .await
    .expect("replay connects");
    replayed
        .execute_raw(
            "insert $a isa person, has name \"eve\", has nickname \"ev\";",
            TxType::Write,
        )
        .await
        .expect("replayed schema accepts data");
    let outcome = execute_plan(&replayed, &evolved_plan)
        .await
        .expect("replayed typed query");
    assert!(outcome.contains("\"eve\""), "{outcome}");

    for managed_database in [&primary, &replay] {
        let journal = Database::connect_with_options(
            &address,
            &format!(
                "{managed_database}{}",
                type_bridge_contract::reserved::TYPEBRIDGE_JOURNAL_DATABASE_SUFFIX
            ),
            &username,
            &password,
            connect_options(&http_port),
        )
        .await
        .expect("journal connects");
        journal.delete_database().await.expect("journal cleanup");
    }
    database.delete_database().await.expect("primary cleanup");
    replayed.delete_database().await.expect("replay cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB 3.16 server (the documented examples' profile)"]
async fn documented_examples_initial_constraints_apply_and_verify_live() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into());
    let http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    // SAFETY: ignored live test process, set before any CLI child spawns.
    unsafe {
        std::env::set_var("TYPEDB_USERNAME", &username);
        std::env::set_var("TYPEDB_PASSWORD", &password);
    }

    let database_name = support::live_database_name("tb_e2e_documented_examples");
    let journal_name =
        type_bridge_schema_migration_typedb::derived_journal_database_name(&database_name);
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir(root.join("schema")).expect("schema directory");
    for relative in [
        "typebridge.yaml",
        "schema/schema.yaml",
        "schema/application.yaml",
    ] {
        fs::copy(source.join(relative), root.join(relative))
            .unwrap_or_else(|error| panic!("copy documented {relative}: {error}"));
        assert_eq!(
            fs::read(source.join(relative)).expect("source example reads"),
            fs::read(root.join(relative)).expect("copied example reads"),
            "documented {relative} changed while staging live acceptance",
        );
    }

    // Preserve the copied public manifest byte-for-byte. The derived live
    // overlay changes only the endpoint and unique database required for an
    // isolated test; schema, migration, and binding authority remain exact.
    let documented_manifest =
        fs::read_to_string(root.join("typebridge.yaml")).expect("documented manifest reads");
    let documented_environment = "    database: typebridge-examples\n    uri: localhost:1729\n";
    assert_eq!(
        documented_manifest.matches(documented_environment).count(),
        1,
        "documented environment contract drifted",
    );
    let live_manifest = documented_manifest.replacen(
        documented_environment,
        &format!(
            "    database: {database_name}\n    uri: {address}\n    http-port: '{http_port}'\n"
        ),
        1,
    );
    fs::write(root.join("typebridge-live.yaml"), live_manifest)
        .expect("live manifest overlay writes");

    let run_example = |arguments: &[&str]| {
        let mut cli_arguments = vec!["--manifest", "typebridge-live.yaml"];
        cli_arguments.extend_from_slice(arguments);
        run_cli(root, &cli_arguments)
    };
    for (step, arguments) in [
        ("documented schema check", &["schema", "check"][..]),
        ("documented schema generate", &["schema", "generate"][..]),
        (
            "documented migration make",
            &["migration", "make", "--name", "initial"][..],
        ),
    ] {
        assert_success(&run_example(arguments), step);
    }
    let plan = run_example(&["migration", "plan"]);
    assert_success(&plan, "documented migration plan");
    assert!(
        String::from_utf8_lossy(&plan.stdout).contains("examples/0001_initial"),
        "documented migration plan omitted its initial migration: {}",
        String::from_utf8_lossy(&plan.stdout),
    );

    assert_success(
        &run_example(&["migration", "apply", "--environment", "development"]),
        "documented initial-constraint apply",
    );
    assert_success(
        &run_example(&["migration", "apply", "--environment", "development"]),
        "documented initial-constraint reapply",
    );
    assert_success(
        &run_example(&["migration", "verify", "--environment", "development"]),
        "documented initial-constraint verify",
    );

    for relative in [
        "typebridge.yaml",
        "schema/schema.yaml",
        "schema/application.yaml",
    ] {
        assert_eq!(
            fs::read(source.join(relative)).expect("source example reads"),
            fs::read(root.join(relative)).expect("copied example reads"),
            "live acceptance mutated documented {relative}",
        );
    }

    let managed = Database::connect_with_options(
        &address,
        &database_name,
        &username,
        &password,
        connect_options(&http_port),
    )
    .await
    .expect("documented managed database connects");
    assert!(
        managed
            .database_exists()
            .await
            .expect("managed database exists"),
        "documented apply did not create the managed database",
    );
    let journal = Database::connect_with_options(
        &address,
        &journal_name,
        &username,
        &password,
        connect_options(&http_port),
    )
    .await
    .expect("documented journal database connects");
    assert!(
        journal
            .database_exists()
            .await
            .expect("journal database exists"),
        "documented apply did not create its journal database",
    );
    journal.delete_database().await.expect("journal cleanup");
    managed.delete_database().await.expect("managed cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires TYPEDB_TLS_ADDRESS / TYPEDB_TLS_HTTP_PORT / TYPEDB_TLS_ROOT_CA"]
async fn tls_workspace_apply_and_verify_live() {
    let (Ok(address), Ok(http_port), Ok(source_root_ca)) = (
        std::env::var("TYPEDB_TLS_ADDRESS"),
        std::env::var("TYPEDB_TLS_HTTP_PORT"),
        std::env::var("TYPEDB_TLS_ROOT_CA"),
    ) else {
        eprintln!(
            "skipping TLS live smoke: TYPEDB_TLS_ADDRESS, TYPEDB_TLS_HTTP_PORT, \
             and TYPEDB_TLS_ROOT_CA must all be set"
        );
        return;
    };
    let http_port = http_port
        .parse::<u16>()
        .expect("TYPEDB_TLS_HTTP_PORT is a u16");
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    // SAFETY: ignored live test process, set before any CLI child spawns.
    unsafe {
        std::env::set_var("TYPEDB_USERNAME", &username);
        std::env::set_var("TYPEDB_PASSWORD", &password);
    }

    let database = support::live_database_name("tb_e2e_tls");
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    fs::create_dir_all(root.join("certs")).expect("certificate directory");
    fs::copy(&source_root_ca, root.join("certs/root-ca.pem"))
        .expect("TLS root CA copies into the workspace");
    write_tls_manifest(root, &address, http_port, &database);
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n\
         entities:\n  person: { owns: [name] }\n",
    )
    .expect("schema writes");

    assert_success(
        &run_cli(root, &["migration", "make", "--name", "tls_init"]),
        "TLS migration make",
    );
    assert_success(
        &run_cli(root, &["migration", "apply", "--environment", "tls-live"]),
        "TLS migration apply",
    );
    assert_success(
        &run_cli(root, &["migration", "verify", "--environment", "tls-live"]),
        "TLS migration verify",
    );

    let options = {
        let mut options = SecureConnectOptions::default();
        options.http_port = http_port;
        options.tls_mode = TlsMode::CustomRootCa(root.join("certs/root-ca.pem"));
        options.server_version = None;
        options
    };
    let journal = type_bridge_schema_migration_typedb::derived_journal_database_name(&database);
    type_bridge_orm::delete_database_secure(
        &address,
        &journal,
        &username,
        &password,
        options.clone(),
    )
    .await
    .expect("TLS journal cleanup");
    type_bridge_orm::delete_database_secure(&address, &database, &username, &password, options)
        .await
        .expect("TLS managed database cleanup");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn verify_never_creates_databases_live() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into());
    let http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    // SAFETY: test process, set before any CLI child spawns.
    unsafe {
        std::env::set_var("TYPEDB_USERNAME", &username);
        std::env::set_var("TYPEDB_PASSWORD", &password);
    }
    let missing = support::live_database_name("tb_e2e_verify_missing");

    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(root.join("migrations/v2")).expect("migration directory");
    write_manifest(root, &address, &http_port, &[("live", &missing)]);
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    fs::write(
        root.join("schema/fragments/model.yaml"),
        "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n\
         entities:\n  person: { owns: [name] }\n",
    )
    .expect("schema writes");

    // Two identical refusals prove verify created nothing on the first run.
    for round in 1..=2 {
        let output = run_cli(root, &["migration", "verify", "--environment", "live"]);
        assert!(
            !output.status.success(),
            "verify round {round} must refuse a missing database"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("does not exist"),
            "verify round {round} must name the missing database; stderr: {stderr}"
        );
    }
    let output = run_cli(
        root,
        &["migration", "abandon-plan", "--environment", "live"],
    );
    assert_failure_contains(&output, "abandon missing database", "does not exist");
    let exists = type_bridge_orm::session::real_driver::database_exists(
        &address,
        &missing,
        &username,
        &password,
        connect_options(&http_port),
    )
    .await
    .expect("existence check");
    assert!(!exists, "verify must never create the managed database");
}

fn assert_failure_contains(output: &std::process::Output, step: &str, needle: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains(needle),
        "{step} must fail with {needle}:\nstdout: {}\nstderr: {stderr}",
        String::from_utf8_lossy(&output.stdout),
    );
}

#[path = "../../../../tests/support/adopted_history.rs"]
mod adopted_history;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn completed_legacy_history_then_evolve_live() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap();
    let http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap();
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    // SAFETY: test process, set before any CLI child spawns.
    unsafe {
        std::env::set_var("TYPEDB_USERNAME", &username);
        std::env::set_var("TYPEDB_PASSWORD", &password);
    }
    let primary = support::live_database_name("tb270_06b_adopted_cli");
    let journal_name = type_bridge_schema_migration_typedb::derived_journal_database_name(&primary);
    let options = connect_options(&http_port);
    // A database moved from 2.3.x: the managed database and its old
    // `__tbv2_journal`, no 3.0 journal until the first apply imports it.
    type_bridge_orm::ensure_database_exists(
        &address,
        &primary,
        &username,
        &password,
        options.clone(),
    )
    .await
    .unwrap();
    let managed = std::sync::Arc::new(
        Database::connect_with_options(&address, &primary, &username, &password, options.clone())
            .await
            .unwrap(),
    );
    let journal = std::sync::Arc::new(
        Database::connect_with_options(&address, &journal_name, &username, &password, options)
            .await
            .unwrap(),
    );
    let context = type_bridge_schema::ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new(MANAGED_SCOPE).unwrap(),
        type_bridge_contract::fingerprint::SemanticProfileId::new(live_profile()).unwrap(),
        type_bridge_schema_migration_typedb::execution_capability_vocabulary().unwrap(),
    );
    let source = "define\nattribute name, value string;\nentity person, owns name;\n";
    let bridge = adopted_history::bridge(&context, source);
    adopted_history::seed(&managed, &journal, &context, &bridge, source).await;
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    fs::create_dir_all(root.join("schema/fragments")).unwrap();
    fs::create_dir_all(root.join("migrations/v2")).unwrap();
    write_manifest(root, &address, &http_port, &[("live", &primary)]);
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .unwrap();
    fs::write(root.join("schema/fragments/model.yaml"), "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\nentities:\n  person: { owns: [name] }\n").unwrap();
    fs::write(root.join("migrations/v2/adopted-genesis.typeql"), source).unwrap();
    fs::write(
        root.join("migrations/v2/0000_legacy_frontier.tbmigration.json"),
        type_bridge_schema_migration::encode_verified_manifest(&bridge).unwrap(),
    )
    .unwrap();
    let old_journal = managed.derived_legacy_journal_database();
    let old_journal_state = || async {
        let mut rows = Vec::new();
        for entity in [
            "typebridge-internal-v2-journal-owner",
            "typebridge-internal-v2-migration-control",
            "typebridge-internal-v2-migration-journal",
        ] {
            let query = format!("match $x isa {entity}; fetch {{ $x.* }};");
            match old_journal.execute_raw(&query, TxType::Read).await.unwrap() {
                type_bridge_orm::session::backend::QueryResult::Documents(documents) => {
                    rows.extend(
                        documents
                            .iter()
                            .map(|document| format!("{entity} {document}")),
                    );
                }
                other => panic!("old journal read answered {other:?}"),
            }
        }
        rows.sort();
        (old_journal.schema_text().await.unwrap(), rows)
    };
    let untouched_old_journal = old_journal_state().await;
    assert!(
        untouched_old_journal.1.len() >= 3,
        "the seeded old journal holds an owner, a control and a record"
    );
    // Before the first 3.0 apply, read-only verify reports the pending
    // import and creates nothing: no 3.0 journal, the old one unchanged.
    let pending = run_cli(root, &["migration", "verify", "--environment", "live"]);
    assert_failure_contains(
        &pending,
        "verify before the import",
        "migration_journal_import_pending",
    );
    assert!(!journal.database_exists().await.unwrap());
    assert_eq!(old_journal_state().await, untouched_old_journal);
    assert_success(
        &run_cli(root, &["migration", "apply", "--environment", "live"]),
        "import completed adoption",
    );
    assert_success(
        &run_cli(root, &["migration", "verify", "--environment", "live"]),
        "verify imported adoption",
    );
    fs::write(root.join("schema/fragments/model.yaml"), "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\n  nickname: { value: string }\nentities:\n  person: { owns: [name, nickname] }\n").unwrap();
    assert_success(
        &run_cli(root, &["migration", "make", "--name", "nickname"]),
        "post-adoption make",
    );
    assert!(
        root.join("migrations/v2/0001_nickname.tbmigration.json")
            .exists()
    );
    assert_success(
        &run_cli(root, &["migration", "apply", "--environment", "live"]),
        "post-adoption apply",
    );
    assert_success(
        &run_cli(root, &["migration", "verify", "--environment", "live"]),
        "post-adoption evolved verify",
    );
    managed
        .execute_raw(
            "insert $a isa person, has name \"ada\", has nickname \"lovelace\";",
            TxType::Write,
        )
        .await
        .unwrap();
    adopted_history::assert_released_writers_fenced(&managed).await;
    managed
        .derived_legacy_journal_database()
        .delete_database()
        .await
        .unwrap();
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn regex_escape_spellings_survive_make_apply_export_and_value_checks() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap();
    let http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap();
    let username = std::env::var("TYPEDB_USERNAME").unwrap();
    let password = std::env::var("TYPEDB_PASSWORD").unwrap();
    let database_name = support::live_database_name("regex-spellings");
    let journal_name =
        type_bridge_schema_migration_typedb::derived_journal_database_name(&database_name);
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    fs::create_dir(root.join("schema")).unwrap();
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
    )
    .unwrap();
    let cases = [
        ("code-unicode", r"^\u0041+$", "AAA", "BBB"),
        ("code-braced", r"^\u{41}+$", "AAA", "BBB"),
        ("code-hex", r"^\x41+$", "AAA", "BBB"),
        ("code-digit", r"^\d+$", "123", "abc"),
        ("code-slash", r"^a\\b$", r"a\b", "ab"),
        ("code-quote", r#"^a"b$"#, "a\"b", "ab"),
        ("code-newline", "^a\nb$", "a\nb", "ab"),
    ];
    let mut schema = String::from("format: typebridge.schema/v2\nattributes:\n");
    for (label, pattern, _, _) in &cases {
        let scalar = if pattern.contains('\n') {
            serde_json::to_string(pattern).unwrap()
        } else {
            format!("'{pattern}'")
        };
        schema.push_str(&format!(
            "  {label}: {{value: {{type: string, regex: {scalar}}}}}\n"
        ));
    }
    schema.push_str("entities:\n  item:\n    doc: 'D\\u0041D'\n    owns:\n");
    for (label, _, _, _) in &cases {
        schema.push_str(&format!("      {label}: {{}}\n"));
    }
    fs::write(root.join("schema/model.yaml"), schema).unwrap();
    write_manifest(root, &address, &http_port, &[("live", &database_name)]);
    assert_success(
        &run_cli(root, &["migration", "make", "--name", "escapes"]),
        "make escape spellings",
    );
    assert_success(
        &run_cli(root, &["migration", "apply", "--environment", "live"]),
        "apply escape spellings",
    );
    assert_success(
        &run_cli(root, &["migration", "verify", "--environment", "live"]),
        "verify escape spellings",
    );
    let managed = Database::connect_with_options(
        &address,
        &database_name,
        &username,
        &password,
        connect_options(&http_port),
    )
    .await
    .unwrap();
    let journal = Database::connect_with_options(
        &address,
        &journal_name,
        &username,
        &password,
        connect_options(&http_port),
    )
    .await
    .unwrap();
    let export = managed.schema_text().await.unwrap();
    let declared = type_bridge_schema_compat::typeql_to_declared(
        DocumentId::new("exported-escapes.tql").unwrap(),
        &export,
    )
    .unwrap();
    for (label, pattern, accepted, rejected) in &cases {
        assert!(declared.facts().any(|fact| matches!(fact, SchemaFact::Annotation(annotation)
            if matches!(annotation.value(), type_bridge_contract::schema::SchemaAnnotationValue::Regex(value) if value.as_str() == *pattern)
            && matches!(annotation.id().subject(), type_bridge_contract::schema::AnnotationSubjectId::Value(id) if id.attribute().label().as_str() == *label))), "{label}: {export}");
        let insert = |value: &str| {
            format!(
                "insert $x isa item, has {label} {};",
                serde_json::to_string(value).unwrap()
            )
        };
        let mut tx = managed.write_transaction().await.unwrap();
        tx.query(&insert(accepted))
            .await
            .unwrap_or_else(|error| panic!("{label} accepted value: {error}"));
        tx.commit().await.unwrap();
        let mut tx = managed.write_transaction().await.unwrap();
        let rejected = if tx.query(&insert(rejected)).await.is_err() {
            true
        } else {
            tx.commit().await.is_err()
        };
        assert!(rejected, "{label} admitted the rejected value");
    }
    assert!(declared.facts().any(|fact| matches!(fact, SchemaFact::Annotation(annotation)
        if matches!(annotation.value(), type_bridge_contract::schema::SchemaAnnotationValue::Doc(value) if value.as_str() == r"D\u0041D"))));
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

/// Two developers branch one history: branch a adds a company and a
/// nickname; branch b moves `name` to `full-name` by expand, backfill, a
/// data step clearing the old values (TypeDB refuses to drop an ownership
/// instances still hold) and contract. Database A runs a, the local database
/// runs b. After `migration merge` both apply their own arm and the join,
/// and verify.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn divergent_histories_merge_then_apply_and_verify_live() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into());
    let http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    // SAFETY: test process, set before any CLI child spawns.
    unsafe {
        std::env::set_var("TYPEDB_USERNAME", &username);
        std::env::set_var("TYPEDB_PASSWORD", &password);
    }
    let names = [
        support::live_database_name("tb_merge_a"),
        support::live_database_name("tb_merge_local"),
    ];
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    let migrations = root.join("migrations/v2");
    let held = root.join("held");
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(&migrations).expect("migration directory");
    fs::create_dir_all(&held).expect("held directory");
    write_manifest(
        root,
        &address,
        &http_port,
        &[("a", &names[0]), ("local", &names[1])],
    );
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    let schema = |attributes: &str, person: &str, company: bool| {
        let company = if company {
            "\n  company:\n    owns:\n      name: {}"
        } else {
            ""
        };
        fs::write(
            root.join("schema/fragments/model.yaml"),
            format!(
                "format: typebridge.schema/v2\nattributes:\n  person-id: {{ value: string }}\n\
                 {attributes}entities:\n  person:\n    owns:\n      person-id: {{ key: true }}\n\
                 {person}{company}\n"
            ),
        )
        .expect("schema writes");
    };
    let cli = |arguments: &[&str]| run_cli(root, arguments);
    let ok = |arguments: &[&str]| {
        let output = cli(arguments);
        assert_success(&output, &arguments.join(" "));
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let connect = |name: String| {
        let (address, username, password) = (&address, &username, &password);
        let options = connect_options(&http_port);
        async move {
            Database::connect_with_options(address, &name, username, password, options)
                .await
                .expect("database connects")
        }
    };
    let name = "  name: { value: string }\n";
    let nickname = "  nickname: { value: string }\n";
    let full_name = "  full-name: { value: string }\n";

    // The shared base: both databases hold one person.
    schema(name, "      name: {}", false);
    ok(&["migration", "make", "--name", "initial"]);
    for environment in ["a", "local"] {
        ok(&["migration", "apply", "--environment", environment]);
    }
    let databases = [
        connect(names[0].clone()).await,
        connect(names[1].clone()).await,
    ];
    for database in &databases {
        database
            .execute_raw(
                "insert $p isa person, has person-id \"p1\", has name \"ada\";",
                TxType::Write,
            )
            .await
            .expect("person inserts");
    }

    // Branch a, applied to database A.
    schema(
        &format!("{name}{nickname}"),
        "      name: {}\n      nickname: { card: { min: 0, max: 1 } }",
        true,
    );
    ok(&["migration", "make", "--name", "company"]);
    ok(&["migration", "apply", "--environment", "a"]);
    databases[0]
        .execute_raw("insert $c isa company, has name \"acme\";", TxType::Write)
        .await
        .expect("company inserts");
    let branch_a = ["0002_company.tbmigration.json", "0002_company.typeql"];
    for file in branch_a {
        fs::rename(migrations.join(file), held.join(file)).expect("set branch a aside");
    }

    // Branch b, applied to the local database: expand, backfill, contract.
    let expanded =
        "      name: {}\n      full-name: {}\n      nickname: { card: { min: 0, max: 3 } }";
    schema(&format!("{name}{full_name}{nickname}"), expanded, false);
    ok(&["migration", "make", "--name", "full-name"]);
    fs::write(
        migrations.join("copy-name.backfill.yaml"),
        "format: typebridge.migration-backfill-intent/v2\ncopy-attribute:\n  mode: isa\n  \
         owner-kind: entity\n  owner: person\n  source: name\n  destination: full-name\n  \
         partition-key: person-id\n  batch-rows: 128\n  reverse: remove-equal-copied-destination\n",
    )
    .expect("backfill intent writes");
    ok(&[
        "migration",
        "make",
        "--name",
        "copy-name",
        "--backfill-intent",
        "copy-name.backfill.yaml",
    ]);
    fs::write(
        migrations.join("clear-name.data.yaml"),
        "format: typebridge.migration-data-step-intent/v1\nid: clear-name\nforward:\n  \
         typeql: 'match $p isa person, has name $n; delete has $n of $p;'\n",
    )
    .expect("data intent writes");
    ok(&[
        "migration",
        "make",
        "--name",
        "clear-name",
        "--data-step",
        "clear-name.data.yaml",
    ]);
    schema(
        &format!("{full_name}{nickname}"),
        "      full-name: {}\n      nickname: { card: { min: 0, max: 3 } }",
        false,
    );
    ok(&["migration", "make", "--name", "drop-name"]);
    ok(&[
        "migration",
        "apply",
        "--environment",
        "local",
        "--approve",
        "smoke/0003_copy-name",
        "--approve",
        "smoke/0004_clear-name",
        "--approve",
        "smoke/0005_drop-name",
    ]);

    // Both branches meet in one checkout: two heads.
    for file in branch_a {
        fs::rename(held.join(file), migrations.join(file)).expect("restore branch a");
    }
    for arguments in [
        &["migration", "make", "--name", "next"][..],
        &["migration", "plan"],
        &["migration", "apply", "--environment", "a"],
        &["migration", "verify", "--environment", "local"],
    ] {
        assert_failure_contains(
            &cli(arguments),
            &arguments.join(" "),
            "hint: join the heads with `type-bridge migration merge --name <name>`",
        );
    }

    // A workspace that kept only branch a's YAML drops branch b's changes.
    schema(
        &format!("{name}{nickname}"),
        "      name: {}\n      nickname: { card: { min: 0, max: 1 } }",
        true,
    );
    let refused = cli(&["migration", "merge", "--name", "sync", "--output", "json"]);
    assert_failure_contains(
        &refused,
        "one-sided merge",
        "migration_merge_dropped_change",
    );
    let report: serde_json::Value =
        serde_json::from_slice(&refused.stdout).expect("the refusal report is JSON");
    assert_eq!(report["format"], "typebridge.migration-merge-report/v1");
    assert_eq!(report["status"], "refused");
    assert_eq!(report["heads"][1], "smoke/0005_drop-name");
    assert!(
        report["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .any(|entry| entry["outcome"]["kind"] == "dropped"),
        "{report}"
    );
    assert!(!migrations.join("0006_sync.tbmigration.json").exists());

    // The merged YAML keeps both sides; `name` stays for the company, and
    // the nickname cardinality both branches added is resolved. Whether
    // `name` can lose its value type (theirs) is undecided, so the merge
    // accepts keeping it by name.
    schema(
        &format!("{name}{full_name}{nickname}"),
        "      full-name: {}\n      nickname: { card: { min: 0, max: 2 } }",
        true,
    );
    let merged = ok(&[
        "migration",
        "merge",
        "--name",
        "sync",
        "--accept-drop",
        "value name",
    ]);
    eprintln!("migration merge --name sync:\n{merged}");
    for needle in [
        "merged smoke/0002_company (ours) and smoke/0005_drop-name (theirs); base smoke/0001_initial",
        "0006_sync-arm-1.tbmigration.json\n  parent: smoke/0002_company\n  safety: Opaque",
        "0006_sync-arm-2.tbmigration.json\n  parent: smoke/0005_drop-name",
        "0006_sync.tbmigration.json\n  join of: smoke/0006_sync-arm-1, smoke/0006_sync-arm-2",
        "opaque transplant: smoke/0006_sync-arm-1 step t2-clear-name runs a TypeQL or user program copied verbatim",
        "  conflict add_add: ",
        "  structural theirs (",
        "  accepted undecided theirs (",
    ] {
        assert!(merged.contains(needle), "{needle}\n{merged}");
    }
    for name in ["0006_sync-arm-1", "0006_sync-arm-2"] {
        let bytes = fs::read(migrations.join(format!("{name}.tbmigration.json"))).unwrap();
        let arm: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(arm["format"], "typebridge.migration/v1");
    }
    let plan = ok(&["migration", "plan"]);
    for parent in ["smoke/0006_sync-arm-1", "smoke/0006_sync-arm-2"] {
        assert!(
            plan.contains(&format!("  join parent {parent}  ")),
            "{plan}"
        );
    }
    ok(&["migration", "regenerate-previews", "--check"]);

    // Database A replays branch b through its arm; the arm carries the
    // backfill, the data step and the contract, so it needs its own approval.
    assert_failure_contains(
        &cli(&["migration", "apply", "--environment", "a"]),
        "unapproved arm",
        "migration_apply_approval_required",
    );
    ok(&[
        "migration",
        "apply",
        "--environment",
        "a",
        "--approve",
        "smoke/0006_sync-arm-1",
    ]);
    ok(&["migration", "apply", "--environment", "local"]);
    for environment in ["a", "local"] {
        let verified = ok(&["migration", "verify", "--environment", environment]);
        assert!(
            verified.contains("migration state is coherent\n  applied frontier: smoke/0006_sync"),
            "{environment}: {verified}"
        );
    }

    // On A the copied TypeQL step cleared the person's name only: the
    // company keeps its name and no one else has one.
    let read = |query: &'static str| {
        let database = &databases[0];
        async move {
            let rows = database
                .execute_raw(query, TxType::Read)
                .await
                .expect("names read");
            format!("{rows:?}")
        }
    };
    let company = read("match $c isa company, has name \"acme\"; fetch { \"c\": { $c.* } };").await;
    assert!(company.contains("acme"), "{company}");
    let names = read("match $x has name $n; fetch { \"n\": $n };").await;
    assert!(names.contains("acme") && !names.contains("ada"), "{names}");

    // Both databases hold the merged data: ada's name was copied on A too.
    for database in &databases {
        let rows = database
            .execute_raw(
                "match $p isa person, has person-id \"p1\", has full-name $f; fetch { \"f\": $f };",
                TxType::Read,
            )
            .await
            .expect("merged person reads");
        assert!(format!("{rows:?}").contains("ada"), "{rows:?}");
        let export = database.schema_text().await.expect("merged export");
        assert!(export.contains("entity company"), "{export}");
    }

    for database in databases {
        connect(
            type_bridge_schema_migration_typedb::derived_journal_database_name(
                database.database_name(),
            ),
        )
        .await
        .delete_database()
        .await
        .expect("journal cleanup");
        database.delete_database().await.expect("managed cleanup");
    }
}

/// Branch b (expand and backfill) runs only on the local database while
/// branch a runs on database A. The local database rolls b back inside the
/// two-head window, b is rebased onto a, and both databases apply and
/// verify; the local journal stays readable with b's files gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn unpublished_branch_rebase_then_apply_and_verify_live() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into());
    let http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    // SAFETY: test process, set before any CLI child spawns.
    unsafe {
        std::env::set_var("TYPEDB_USERNAME", &username);
        std::env::set_var("TYPEDB_PASSWORD", &password);
    }
    let names = [
        support::live_database_name("tb_rebase_a"),
        support::live_database_name("tb_rebase_local"),
    ];
    let workspace = tempfile::tempdir().expect("workspace directory");
    let root = workspace.path();
    let migrations = root.join("migrations/v2");
    let held = root.join("held");
    fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
    fs::create_dir_all(&migrations).expect("migration directory");
    fs::create_dir_all(&held).expect("held directory");
    write_manifest(
        root,
        &address,
        &http_port,
        &[("a", &names[0]), ("local", &names[1])],
    );
    fs::write(
        root.join("schema/schema.yaml"),
        "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
    )
    .expect("schema set writes");
    let schema = |company: bool, full_name: bool| {
        let (attribute, owns) = if full_name {
            ("  full-name: { value: string }\n", "\n      full-name: {}")
        } else {
            ("", "")
        };
        let company = if company {
            "\n  company:\n    owns:\n      name: {}"
        } else {
            ""
        };
        fs::write(
            root.join("schema/fragments/model.yaml"),
            format!(
                "format: typebridge.schema/v2\nattributes:\n  person-id: {{ value: string }}\n  \
                 name: {{ value: string }}\n{attribute}entities:\n  person:\n    owns:\n      \
                 person-id: {{ key: true }}\n      name: {{}}{owns}{company}\n"
            ),
        )
        .expect("schema writes");
    };
    let cli = |arguments: &[&str]| run_cli(root, arguments);
    let ok = |arguments: &[&str]| {
        let output = cli(arguments);
        assert_success(&output, &arguments.join(" "));
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let connect = |name: String| {
        let (address, username, password) = (&address, &username, &password);
        let options = connect_options(&http_port);
        async move {
            Database::connect_with_options(address, &name, username, password, options)
                .await
                .expect("database connects")
        }
    };
    let rebase = [
        "migration",
        "rebase",
        "--onto",
        "smoke/0002_company",
        "--environment",
        "local",
        "--environment",
        "a",
    ];

    // The shared base: both databases hold one person.
    schema(false, false);
    ok(&["migration", "make", "--name", "initial"]);
    for environment in ["a", "local"] {
        ok(&["migration", "apply", "--environment", environment]);
    }
    let databases = [
        connect(names[0].clone()).await,
        connect(names[1].clone()).await,
    ];
    for database in &databases {
        database
            .execute_raw(
                "insert $p isa person, has person-id \"p1\", has name \"ada\";",
                TxType::Write,
            )
            .await
            .expect("person inserts");
    }

    // Branch a, applied to database A, then set aside.
    schema(true, false);
    ok(&["migration", "make", "--name", "company"]);
    ok(&["migration", "apply", "--environment", "a"]);
    let branch_a = ["0002_company.tbmigration.json", "0002_company.typeql"];
    for file in branch_a {
        fs::rename(migrations.join(file), held.join(file)).expect("set branch a aside");
    }

    // Branch b, applied to the local database only: expand and backfill.
    schema(false, true);
    ok(&["migration", "make", "--name", "full-name"]);
    fs::write(
        migrations.join("copy-name.backfill.yaml"),
        "format: typebridge.migration-backfill-intent/v2\ncopy-attribute:\n  mode: isa\n  \
         owner-kind: entity\n  owner: person\n  source: name\n  destination: full-name\n  \
         partition-key: person-id\n  batch-rows: 128\n  reverse: remove-equal-copied-destination\n",
    )
    .expect("backfill intent writes");
    ok(&[
        "migration",
        "make",
        "--name",
        "copy-name",
        "--backfill-intent",
        "copy-name.backfill.yaml",
    ]);
    ok(&[
        "migration",
        "apply",
        "--environment",
        "local",
        "--approve",
        "smoke/0003_copy-name",
    ]);
    for file in branch_a {
        fs::rename(held.join(file), migrations.join(file)).expect("restore branch a");
    }

    // The local database holds b, so b cannot be rebased yet.
    assert_failure_contains(
        &cli(&rebase),
        "rebase of an applied branch",
        "migration_rebase_branch_applied",
    );
    assert!(migrations.join("0002_full-name.tbmigration.json").is_file());

    // Roll b back on the local database inside the two-head window.
    ok(&[
        "migration",
        "rollback",
        "--environment",
        "local",
        "--remove",
        "smoke/0003_copy-name",
        "--remove",
        "smoke/0002_full-name",
        "--approve",
        "smoke/0003_copy-name",
        "--approve",
        "smoke/0002_full-name",
        "--execute",
    ]);

    // A workspace that kept only branch a's YAML drops b's changes.
    schema(true, false);
    let mut json = rebase.to_vec();
    json.extend(["--output", "json"]);
    let refused = cli(&json);
    assert_failure_contains(
        &refused,
        "one-sided rebase",
        "migration_merge_dropped_change",
    );
    let report: serde_json::Value =
        serde_json::from_slice(&refused.stdout).expect("the refusal report is JSON");
    assert_eq!(report["format"], "typebridge.migration-rebase-report/v1");
    assert_eq!(report["status"], "refused");
    assert_eq!(report["branch"], "smoke/0003_copy-name");

    schema(true, true);
    let rebased = ok(&rebase);
    eprintln!("migration rebase --onto smoke/0002_company:\n{rebased}");
    for needle in [
        "rebased smoke/0003_copy-name onto smoke/0002_company; base smoke/0001_initial",
        "checked environments: a, local",
        "0004_full-name.tbmigration.json\n  replaces: smoke/0002_full-name\n  parent: smoke/0002_company",
        "0005_copy-name.tbmigration.json\n  replaces: smoke/0003_copy-name\n  parent: smoke/0004_full-name",
        "removed smoke/0002_full-name, smoke/0003_copy-name",
    ] {
        assert!(rebased.contains(needle), "{needle}\n{rebased}");
    }
    for gone in ["0002_full-name", "0003_copy-name"] {
        assert!(!migrations.join(format!("{gone}.tbmigration.json")).exists());
    }
    ok(&["migration", "plan"]);

    // The local journal holds b's applied and rolled-back records, whose
    // files are gone: it is read, and only the rebased work is pending.
    let pending = cli(&["migration", "verify", "--environment", "local"]);
    let stderr = String::from_utf8_lossy(&pending.stderr);
    assert!(
        !pending.status.success()
            && stderr.contains("retired: smoke/0002_full-name, smoke/0003_copy-name")
            && stderr.contains("PendingMigrations")
            && !stderr.contains("migration_typedb_record_identity_mismatch"),
        "{stderr}"
    );
    for environment in ["local", "a"] {
        ok(&[
            "migration",
            "apply",
            "--environment",
            environment,
            "--approve",
            "smoke/0005_copy-name",
        ]);
    }
    let verified = ok(&["migration", "verify", "--environment", "local"]);
    assert!(
        verified.contains(
            "migration state is coherent\n  applied frontier: smoke/0005_copy-name\n  \
             retired: smoke/0002_full-name, smoke/0003_copy-name"
        ),
        "{verified}"
    );
    let verified = ok(&["migration", "verify", "--environment", "a"]);
    assert!(
        verified.contains("migration state is coherent\n  applied frontier: smoke/0005_copy-name")
            && !verified.contains("retired"),
        "{verified}"
    );
    for database in &databases {
        let rows = database
            .execute_raw(
                "match $p isa person, has person-id \"p1\", has full-name $f; fetch { \"f\": $f };",
                TxType::Read,
            )
            .await
            .expect("rebased person reads");
        assert!(format!("{rows:?}").contains("ada"), "{rows:?}");
    }

    for database in databases {
        connect(
            type_bridge_schema_migration_typedb::derived_journal_database_name(
                database.database_name(),
            ),
        )
        .await
        .delete_database()
        .await
        .expect("journal cleanup");
        database.delete_database().await.expect("managed cleanup");
    }
}

#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn independently_merged_environments_converge_and_rollback_live() {
    let address = std::env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".into());
    let port = std::env::var("TYPEDB_HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let user = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into());
    let names = [
        support::live_database_name("cross_x"),
        support::live_database_name("cross_y"),
    ];
    let roots = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let [left, right] = roots.each_ref().map(|d| d.path());
    let run = |dir: &Path, args: &[&str], success| {
        let out = Command::new(env!("CARGO_BIN_EXE_type-bridge"))
            .current_dir(dir)
            .env("TYPEDB_USERNAME", &user)
            .env("TYPEDB_PASSWORD", &password)
            .arg("migration")
            .args(args)
            .output()
            .unwrap();
        if success {
            assert_success(&out, &args.join(" "));
        } else {
            assert_failure_contains(&out, "merge refusal", "migration_merge_dropped_change");
        }
        String::from_utf8(out.stdout).unwrap()
    };
    let schema = |dir: &Path, entities: &str| {
        let entries = entities
            .split_whitespace()
            .map(|e| format!("  {e}: {{}}"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(
            dir.join("schema/model.yaml"),
            format!("format: typebridge.schema/v2\nentities:\n{entries}\n"),
        )
        .unwrap();
    };
    let files = |dir: &Path| {
        fs::read_dir(dir.join("migrations/v2"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let copy = |from: &Path, to: &Path, prefix: &str| {
        for file in files(from) {
            if file.to_str().unwrap().starts_with(prefix) {
                fs::copy(
                    from.join("migrations/v2").join(&file),
                    to.join("migrations/v2").join(file),
                )
                .unwrap();
            }
        }
    };
    for (dir, branch, env) in [(left, "company", "x"), (right, "team", "y")] {
        fs::create_dir(dir.join("schema")).unwrap();
        fs::write(
            dir.join("schema/schema.yaml"),
            "format: typebridge.schema-set/v1\nsources: [model.yaml]\n",
        )
        .unwrap();
        write_manifest(dir, &address, &port, &[("x", &names[0]), ("y", &names[1])]);
        schema(dir, "person");
        run(dir, &["make", "--name", "person"], true);
        schema(dir, &format!("person {branch}"));
        run(dir, &["make", "--name", branch], true);
        run(dir, &["apply", "--environment", env], true);
    }
    copy(left, right, "0002_company");
    copy(right, left, "0002_team");
    let joined = [(left, "x", "office"), (right, "y", "league")];
    for (dir, env, extra) in joined {
        schema(dir, &format!("person company team {extra}"));
        let report = run(dir, &["merge", "--name", env, "--output", "json"], true);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&report).unwrap()["format"],
            "typebridge.migration-merge-report/v1"
        );
        run(dir, &["apply", "--environment", env], true);
        assert!(
            run(dir, &["verify", "--environment", env], true)
                .contains(&format!("applied frontier: smoke/0003_{env}"))
        );
    }
    copy(left, right, "0003_x");
    copy(right, left, "0003_y");
    schema(left, "person company office league");
    let before = files(left);
    let refused = run(left, &["merge", "--name", "z", "--output", "json"], false);
    let refusal: serde_json::Value = serde_json::from_str(&refused).unwrap();
    assert_eq!(refusal["format"], "typebridge.migration-merge-report/v2");
    assert_eq!(
        refusal["blocking_keys"],
        serde_json::json!(["declaration team"])
    );
    assert_eq!(files(left), before);
    for (dir, env, extra) in joined {
        schema(dir, "person company team office league");
        let output = if env == "x" { "text" } else { "json" };
        let merged = run(dir, &["merge", "--name", "z", "--output", output], true);
        if output == "text" {
            assert!(merged.contains("comparison:"), "{merged}");
        } else {
            let report: serde_json::Value = serde_json::from_str(&merged).unwrap();
            assert_eq!(report["base"], refusal["base"]);
            assert_eq!(report["format"], refusal["format"]);
            assert_eq!(report["blocking_keys"], serde_json::json!([]));
        }
        run(dir, &["regenerate-previews", "--check"], true);
        run(dir, &["apply", "--environment", env], true);
        assert!(
            run(dir, &["verify", "--environment", env], true)
                .contains("applied frontier: smoke/0004_z")
        );
        let arm = if env == "x" {
            "smoke/0004_z-arm-1"
        } else {
            "smoke/0004_z-arm-2"
        };
        run(
            dir,
            &[
                "rollback",
                "--environment",
                env,
                "--remove",
                "smoke/0004_z",
                "--remove",
                arm,
                "--approve",
                arm,
                "--execute",
            ],
            true,
        );
        // Verify against this environment's original checkout. Its retired
        // Z records may remain in the journal after the successful reversal.
        let original = tempfile::tempdir().unwrap();
        let root = original.path();
        fs::create_dir(root.join("schema")).unwrap();
        fs::create_dir_all(root.join("migrations/v2")).unwrap();
        for file in ["typebridge.yaml", "schema/schema.yaml"] {
            fs::copy(dir.join(file), root.join(file)).unwrap();
        }
        schema(root, &format!("person company team {extra}"));
        for prefix in ["0001_", "0002_", &format!("0003_{env}")] {
            copy(dir, root, prefix);
        }
        assert!(
            run(root, &["verify", "--environment", env], true)
                .contains(&format!("applied frontier: smoke/0003_{env}"))
        );
        let db = &names[usize::from(env == "y")];
        let managed =
            Database::connect_with_options(&address, db, &user, &password, connect_options(&port))
                .await
                .unwrap();
        let journal = type_bridge_schema_migration_typedb::derived_journal_database_name(db);
        Database::connect_with_options(
            &address,
            &journal,
            &user,
            &password,
            connect_options(&port),
        )
        .await
        .unwrap()
        .delete_database()
        .await
        .unwrap();
        managed.delete_database().await.unwrap();
    }
}
