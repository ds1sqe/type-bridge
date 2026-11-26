//! Live replay of a history 2.3.x bridged from TypeDB 3.12 to 3.13.
//!
//! TypeBridge 3.0 refuses TypeDB 3.12, so it can neither apply a
//! `typedb-3.12.1/v1` history nor author its bridge. A history recorded by
//! 2.x on that retired profile and bridged by 2.3.x `migration upgrade-profile`
//! must still replay: the 3.12.1 ancestors under their own profile, the
//! bridge as a profile flip, then the 3.13.6 steps.
//!
//! The test runs on the server `TYPEDB_ADDRESS` names (HTTP port
//! `TYPEDB_HTTP_PORT`), which must be paired with `typedb-3.13.6/v1`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration::{
    MigrationAppLabel, MigrationId, MigrationName, MigrationStepId, SchemaDeltaStep,
};
use type_bridge_contract::schema::{
    DeclaredSchema, DocumentId, SchemaFact, SourceSpan, SourcedSchemaFact, TypeFact,
};
use type_bridge_core_lib::version::GeneratedPackageRelease;
use type_bridge_orm::{ConnectOptions, Database};
use type_bridge_schema::{ManagedDeltaContext, diff_managed, inverse_delta};
use type_bridge_schema_migration::{
    LeaseHolderId, MigrationApplyTarget, MigrationDirectory, MigrationExecutionOutcome,
    MigrationProfile, MigrationProfileUpgrade, MigrationSafetyPolicy, SchemaLoweringBinding,
    SchemaMigrationDraft, VerifiedSchemaMigrationManifest, build_verified_manifest,
    discover_history_for_profile_upgrade_in, encode_verified_manifest,
};
use type_bridge_schema_migration_typedb::{
    MigrationDirectoryApplyOutcome, TypeDbMigrationRunner, derived_journal_database_name,
    execution_capability_vocabulary,
};

const OLD: MigrationProfile = MigrationProfile::Typedb3_12_1;
const NEW: MigrationProfile = MigrationProfile::Typedb3_13_6;

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new(label: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock follows Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "typebridge-live-upgrade-{label}-{}-{unique:x}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create fixture directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn connect(name: &str) -> Arc<Database> {
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".to_owned());
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());
    let mut options = ConnectOptions::default();
    if let Ok(port) = env::var("TYPEDB_HTTP_PORT") {
        options.http_port = port.parse().expect("TYPEDB_HTTP_PORT must be a u16");
    }
    type_bridge_orm::ensure_database_exists(&address, name, &username, &password, options)
        .await
        .expect("create isolated database");
    let database = Database::connect_with_options(&address, name, &username, &password, options)
        .await
        .expect("connect isolated database");
    let release = GeneratedPackageRelease::for_profile(NEW.semantic_profile_id().as_str())
        .expect("the current profile runs connected migrations");
    let server = database
        .server_version()
        .expect("negotiated server version");
    assert!(
        release.admits(&server),
        "{address} must run a TypeDB server paired with {} ({release}), got {server}",
        NEW.semantic_profile_id().as_str()
    );
    Arc::new(database)
}

fn declared(labels: &[&str]) -> DeclaredSchema {
    let sourced = labels.iter().enumerate().map(|(index, label)| {
        let offset = u64::try_from(index).expect("fixture offset");
        let line = u32::try_from(index + 1).expect("fixture line");
        SourcedSchemaFact::new(
            SchemaFact::Type(
                TypeFact::new(TypeId::new(TypeKind::Entity, *label).expect("fixture type"))
                    .expect("fixture type fact"),
            ),
            SourceSpan::new(
                DocumentId::new("live-upgrade-fixture").expect("document"),
                offset,
                offset + 1,
                line,
                1,
                line,
                2,
            )
            .expect("source span"),
        )
    });
    DeclaredSchema::from_facts(FormatVersion::V1, Default::default(), sourced)
        .expect("declared schema")
}

fn context(profile: MigrationProfile) -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        ManagedScopeId::new("upgrade-live-scope").expect("scope"),
        profile.semantic_profile_id(),
        execution_capability_vocabulary().expect("execution capability vocabulary"),
    )
}

fn migration_id(name: &str) -> MigrationId {
    MigrationId::from_components(
        MigrationAppLabel::new("live-upgrade").expect("app"),
        MigrationName::new(name).expect("name"),
    )
}

fn step_manifest(
    name: &str,
    parent: Option<&VerifiedSchemaMigrationManifest>,
    target_labels: &[&str],
    context: &ManagedDeltaContext,
) -> VerifiedSchemaMigrationManifest {
    let genesis = declared(&[]);
    let source = parent.map_or(&genesis, |parent| parent.target_schema());
    let delta = diff_managed(source, &declared(target_labels), context).expect("delta");
    let reverse = inverse_delta(&delta).expect("inverse");
    let step = SchemaDeltaStep::new(
        MigrationStepId::new(format!("step-{name}")).expect("step id"),
        delta,
        Some(reverse),
    )
    .expect("schema step");
    let parents = parent
        .map(|parent| parent.id().clone())
        .into_iter()
        .collect();
    let draft = SchemaMigrationDraft::new(migration_id(name), parents, vec![step]).expect("draft");
    build_verified_manifest(draft, (source, context)).expect("verified manifest")
}

fn write_manifest(directory: &Path, manifest: &VerifiedSchemaMigrationManifest) {
    fs::write(
        directory.join(format!(
            "{}.tbmigration.json",
            manifest.id().name().as_str()
        )),
        encode_verified_manifest(manifest).expect("manifest encoding"),
    )
    .expect("write manifest file");
}

fn runner(
    managed: &Arc<Database>,
    journal: &Arc<Database>,
    profile: MigrationProfile,
) -> TypeDbMigrationRunner {
    let context = context(profile);
    let lowering = SchemaLoweringBinding::for_context(&context).expect("lowering binding");
    TypeDbMigrationRunner::new(
        Arc::clone(managed),
        Arc::clone(journal),
        declared(&[]),
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    )
}

fn applied(outcome: &MigrationDirectoryApplyOutcome) -> bool {
    matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with typedb-3.13.6/v1"]
async fn a_history_bridged_from_3_12_replays_from_empty_on_the_paired_server() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock follows Unix epoch")
        .as_nanos();
    let prefix =
        env::var("TYPE_BRIDGE_TEST_DATABASE_PREFIX").unwrap_or_else(|_| "type_bridge_".into());
    let managed_name = format!("{prefix}upgrade_{}_{unique:x}", std::process::id());
    let history = TempDirectory::new("history");
    let holder = LeaseHolderId::new("live-upgrade").expect("holder");

    // 1. The history 2.x recorded on the retired 3.12.1 profile.
    let old_context = context(OLD);
    let root = step_manifest("0001_person", None, &["person"], &old_context);
    let more = step_manifest(
        "0002_company",
        Some(&root),
        &["company", "person"],
        &old_context,
    );
    write_manifest(history.path(), &root);
    write_manifest(history.path(), &more);
    let managed = connect(&managed_name).await;
    let journal = connect(&derived_journal_database_name(&managed_name)).await;
    let new_runner = runner(&managed, &journal, NEW);
    let error = new_runner
        .apply(
            history.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect_err("an unbridged 3.12.1 history needs the 2.3.x upgrade");
    assert!(
        error
            .to_string()
            .contains("migration_history_profile_upgrade_required"),
        "{error}"
    );

    // 2. The bridge 2.3.x `migration upgrade-profile` authors, then one
    // 3.13.6 step after it.
    let new_context = context(NEW);
    let directory = MigrationDirectory::open_ambient(history.path()).expect("history directory");
    let MigrationProfileUpgrade::Pending {
        graph,
        from: from_profile,
        parent,
    } = discover_history_for_profile_upgrade_in(&directory, &declared(&[]), &new_context)
        .expect("upgrade discovery")
    else {
        panic!("the history has no bridge yet");
    };
    assert_eq!(from_profile, OLD);
    assert!(from_profile.is_retired());
    assert_eq!(&parent, more.id());
    let draft = SchemaMigrationDraft::profile_bridge(
        migration_id("0003_profile_upgrade"),
        parent.clone(),
        from_profile,
    )
    .expect("bridge draft");
    let parent_schema = graph.manifest(&parent).expect("parent").target_schema();
    let bridge =
        build_verified_manifest(draft, (parent_schema, &new_context)).expect("bridge manifest");
    write_manifest(history.path(), &bridge);
    let after = step_manifest(
        "0004_project",
        Some(&bridge),
        &["company", "person", "project"],
        &new_context,
    );
    write_manifest(history.path(), &after);

    // 3. A new environment replays the bridged history from empty.
    let outcome = new_runner
        .apply(
            history.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("replay the bridged history into an empty database");
    assert!(applied(&outcome), "{outcome:?}");
    let report = new_runner
        .verify(history.path(), Some(after.target_schema()))
        .await
        .expect("verify the replayed history");
    assert!(report.is_clean(), "findings: {:?}", report.findings());
    assert_eq!(report.applied_frontier(), &[after.id().clone()]);

    // 4. Recording the bridge again is a no-op.
    let outcome = new_runner
        .upgrade_profile_in(&directory, &holder)
        .await
        .expect("repeat the upgrade");
    assert!(matches!(outcome, MigrationDirectoryApplyOutcome::UpToDate));

    for database in [journal, managed] {
        database
            .delete_database()
            .await
            .expect("delete isolated database");
    }
}
