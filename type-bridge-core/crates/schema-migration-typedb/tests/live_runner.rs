#[path = "../../../../tests/support/duplicate_effect_history.rs"]
mod duplicate_effect_history;
#[path = "../../../../tests/support/historical_manifest.rs"]
mod historical_manifest;
use historical_manifest::historical_manifest;

#[path = "support/merge_smoke.rs"]
mod merge_smoke;
mod support;

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::limits::StructuralLimits;
use type_bridge_contract::managed_scope::SemanticProfileBinding;
use type_bridge_contract::migration::MigrationStep;
use type_bridge_contract::migration::{
    MigrationAppLabel, MigrationFormat, MigrationId, MigrationName, MigrationStepId,
    SchemaDeltaStep,
};
use type_bridge_contract::migration_assertion::AssertionExpectation;
use type_bridge_contract::query_steps::{Step, Thing};
use type_bridge_contract::schema::{
    DeclaredSchema, DocumentId, SchemaFact, SourceSpan, SourcedSchemaFact, SubFact, SubFactId,
    TypeFact,
};
use type_bridge_orm::{ConnectOptions, Database, TxType};
use type_bridge_query::{MigrationAssertionValidationContext, lower_condition_to_plan};
use type_bridge_schema::{
    ManagedDeltaContext, SafetyClass, SafetyDerivationProfile, derive_safety_conditions,
    diff_managed, inverse_delta, managed_schema_state, resolve,
};
use type_bridge_schema_compat::{MANAGED_FENCE_SCHEMA_TYPEQL, typeql_to_declared};
use type_bridge_schema_migration::{
    LeaseHolderId, MigrationApplyApproval, MigrationApplyTarget, MigrationDriftFinding,
    MigrationExecutionOutcome, MigrationHistoryGraph, MigrationMergeRequest, MigrationProfile,
    MigrationRollbackOutcome, MigrationSafetyPolicy, SchemaLoweringBinding, SchemaMigrationDraft,
    VerifiedSchemaMigrationManifest, build_verified_manifest, encode_verified_manifest,
    generate_merge_migration,
};
use type_bridge_schema_migration_typedb::{
    MigrationDirectoryApplyError, MigrationDirectoryApplyOutcome,
    MigrationDirectoryRollbackOutcome, TypeDbMigrationRunner, derived_journal_database_name,
    execution_capability_vocabulary,
};

fn connection() -> (String, String, String, String, ConnectOptions) {
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1730".to_owned());
    let database = env::var("TYPE_BRIDGE_SCHEMA_MIGRATION_TYPEDB_DATABASE")
        .unwrap_or_else(|_| "type_bridge_apply_runner".to_owned());
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());
    let mut options = ConnectOptions::default();
    if let Ok(port) = env::var("TYPEDB_HTTP_PORT") {
        options.http_port = port.parse().expect("TYPEDB_HTTP_PORT must be a u16");
    }
    (address, database, username, password, options)
}

async fn databases() -> (Arc<Database>, Arc<Database>) {
    let (address, database, username, password, options) = connection();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock follows Unix epoch")
        .as_nanos();
    let managed_name = format!("{database}_{}_{unique:x}", std::process::id());
    let journal_name = derived_journal_database_name(&managed_name);
    eprintln!("isolated migration pair: {managed_name}, {journal_name}");
    type_bridge_orm::ensure_database_exists(
        &address,
        &managed_name,
        &username,
        &password,
        options.clone(),
    )
    .await
    .expect("create isolated managed database");
    type_bridge_orm::ensure_database_exists(
        &address,
        &journal_name,
        &username,
        &password,
        options.clone(),
    )
    .await
    .expect("create isolated journal database");
    let managed = Arc::new(
        Database::connect_with_options(
            &address,
            &managed_name,
            &username,
            &password,
            options.clone(),
        )
        .await
        .expect("connect isolated managed database"),
    );
    let journal = Arc::new(
        Database::connect_with_options(&address, &journal_name, &username, &password, options)
            .await
            .expect("connect isolated journal database"),
    );
    (managed, journal)
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock follows Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "typebridge-live-runner-{}-{unique:x}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create migration fixture directory");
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

fn entity_id(label: &str) -> TypeId {
    TypeId::new(TypeKind::Entity, label).expect("fixture type id")
}

fn type_fact(label: &str) -> SchemaFact {
    SchemaFact::Type(TypeFact::new(entity_id(label)).expect("fixture type fact"))
}

fn sub_fact(child: &str, parent: &str) -> SchemaFact {
    SchemaFact::Sub(SubFact::new(
        SubFactId::new(entity_id(child), entity_id(parent)).expect("fixture sub identity"),
    ))
}

fn declared_facts(facts: Vec<SchemaFact>) -> DeclaredSchema {
    let sourced = facts.into_iter().enumerate().map(|(index, fact)| {
        let offset = u64::try_from(index).expect("fixture offset");
        let line = u32::try_from(index + 1).expect("fixture line");
        SourcedSchemaFact::new(
            fact,
            SourceSpan::new(
                DocumentId::new("live-runner-fixture").expect("document"),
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

fn context() -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        type_bridge_contract::managed_scope::ManagedScopeId::new("runner-live-scope")
            .expect("scope"),
        support::live_profile(),
        execution_capability_vocabulary().expect("execution capability vocabulary"),
    )
}

fn migration_id(name: &str) -> MigrationId {
    MigrationId::from_components(
        MigrationAppLabel::new("live-runner").expect("app"),
        MigrationName::new(name).expect("name"),
    )
}

fn manifest_with_derived_assertions(
    name: &str,
    parents: Vec<MigrationId>,
    source: &DeclaredSchema,
    target: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> VerifiedSchemaMigrationManifest {
    let delta = diff_managed(source, target, context).expect("delta");
    let safety_profile = SafetyDerivationProfile::new(
        SemanticProfileBinding::resolve(context.semantic_profile().clone())
            .expect("semantic profile binding"),
        MigrationProfile::Typedb3_13_6
            .binding()
            .expect("lowering profile binding"),
    )
    .expect("safety profile");
    let resolved = resolve(source, context.semantic_profile()).expect("resolved assertion source");
    let source_state = managed_schema_state(source, context).expect("managed assertion source");
    let validation_context = MigrationAssertionValidationContext::new(&resolved, &source_state);
    let mut steps = Vec::new();
    for (ordinal, operation) in delta.operations().iter().enumerate() {
        let derived = derive_safety_conditions(ordinal, operation, source, target, &safety_profile)
            .expect("derived safety conditions");
        for (index, condition) in derived.conditions().iter().enumerate() {
            let validated = lower_condition_to_plan(
                condition,
                &validation_context,
                StructuralLimits::CANONICAL,
            )
            .expect("derived assertion plan");
            steps.push(
                MigrationStep::assertion(
                    MigrationStepId::new(format!("assert-{name}-{ordinal}-{index}"))
                        .expect("assertion step id"),
                    validated.plan().clone(),
                    AssertionExpectation::NoRows,
                )
                .expect("assertion step"),
            );
        }
    }
    let reverse = inverse_delta(&delta).expect("inverse");
    let step = SchemaDeltaStep::new(
        MigrationStepId::new(format!("step-{name}")).expect("step id"),
        delta,
        Some(reverse),
    )
    .expect("schema step");
    steps.push(MigrationStep::from(step));
    historical_manifest(migration_id(name), parents, steps, (source, context))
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_applies_discovered_chain_incrementally() {
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(Vec::new());
    let first_target = declared_facts(vec![type_fact("person")]);
    // The second migration reproduces the #190 shape end to end: a subtype is
    // added under a parent that exists only in the already-applied source.
    let second_target = declared_facts(vec![
        type_fact("employee"),
        type_fact("person"),
        sub_fact("employee", "person"),
    ]);
    let third_target = declared_facts(vec![
        type_fact("company"),
        type_fact("employee"),
        type_fact("person"),
        sub_fact("employee", "person"),
    ]);
    let first = manifest_with_derived_assertions(
        "0001_person",
        Vec::new(),
        &genesis,
        &first_target,
        &context,
    );
    let second = manifest_with_derived_assertions(
        "0002_employee_sub_person",
        vec![first.id().clone()],
        &first_target,
        &second_target,
        &context,
    );
    let third = manifest_with_derived_assertions(
        "0003_company",
        vec![second.id().clone()],
        &second_target,
        &third_target,
        &context,
    );

    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    write_manifest(directory.path(), &second);

    let lowering = SchemaLoweringBinding::for_context(&context).expect("lowering binding");
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-runner").expect("holder");

    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("first directory apply");
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let export = managed.schema_text().await.expect("post-apply export");
    assert!(export.contains("entity person"), "{export}");
    assert!(export.contains("entity employee"), "{export}");
    assert!(export.contains("sub person"), "{export}");

    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("repeat apply on an up-to-date ledger");
    assert!(matches!(outcome, MigrationDirectoryApplyOutcome::UpToDate));

    write_manifest(directory.path(), &third);
    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("incremental apply from the live applied basis");
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let export = managed.schema_text().await.expect("post-increment export");
    assert!(export.contains("company"), "{export}");

    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("final apply on a fully applied ledger");
    assert!(matches!(outcome, MigrationDirectoryApplyOutcome::UpToDate));

    let mut drift = managed
        .schema_transaction()
        .await
        .expect("open out-of-band schema transaction");
    drift
        .query("define entity intruder;")
        .await
        .expect("add out-of-band type");
    drift.commit().await.expect("commit out-of-band type");
    let error = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect_err("an up-to-date ledger cannot hide live schema drift");
    assert!(
        error
            .to_string()
            .contains("migration_typedb_observation_no_candidate_match"),
        "{error}"
    );

    journal
        .delete_database()
        .await
        .expect("delete isolated journal database");
    managed
        .delete_database()
        .await
        .expect("delete isolated managed database");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_rejects_fresh_list_projection_drift_before_target_or_checkpoint() {
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(Vec::new());
    let first_target = typeql_to_declared(
        DocumentId::new("live-list-first.typeql").expect("document id"),
        "define\nattribute tag, value string;\nentity person, owns tag;\n",
    )
    .expect("portable scalar schema");
    let second_target = typeql_to_declared(
        DocumentId::new("live-list-second.typeql").expect("document id"),
        "define\nattribute tag, value string;\n\
         entity person, owns tag;\nentity company;\n",
    )
    .expect("portable target schema");
    let first = manifest_with_derived_assertions(
        "0001_scalar_ownership",
        Vec::new(),
        &genesis,
        &first_target,
        &context,
    );
    let second = manifest_with_derived_assertions(
        "0002_company",
        vec![first.id().clone()],
        &first_target,
        &second_target,
        &context,
    );
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    write_manifest(directory.path(), &second);

    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context.clone(),
        SchemaLoweringBinding::for_context(&context).expect("lowering binding"),
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-list-drift").expect("holder");
    let first_only = MigrationApplyTarget::Explicit(BTreeSet::from([first.id().clone()]));
    let outcome = runner
        .apply(directory.path(), &first_only, &holder, &[])
        .await
        .expect("apply scalar source schema");
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));

    let mut drift = managed
        .schema_transaction()
        .await
        .expect("open out-of-band schema transaction");
    drift
        .query("undefine owns tag from person;")
        .await
        .expect("remove scalar ownership");
    drift
        .query("define person owns tag[] @distinct;")
        .await
        .expect("install released list semantics");
    drift.commit().await.expect("commit list drift");

    let error = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect_err("fresh authority must reject list projection drift");
    assert!(
        error
            .to_string()
            .contains("migration_typedb_observation_no_candidate_match"),
        "{error}"
    );
    let rejected_export = managed.schema_text().await.expect("rejected export");
    assert!(
        !rejected_export.contains("entity company"),
        "{rejected_export}"
    );
    assert!(rejected_export.contains("owns tag[]"), "{rejected_export}");

    let mut restore = managed
        .schema_transaction()
        .await
        .expect("open restore transaction");
    restore
        .query("undefine owns tag[] from person;")
        .await
        .expect("remove list ownership");
    restore
        .query("define person owns tag;")
        .await
        .expect("restore scalar ownership");
    restore.commit().await.expect("commit restored schema");

    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("rejected migration was not checkpointed");
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let final_export = managed.schema_text().await.expect("final export");
    assert!(final_export.contains("entity company"), "{final_export}");

    journal
        .delete_database()
        .await
        .expect("delete isolated journal database");
    managed
        .delete_database()
        .await
        .expect("delete isolated managed database");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_rolls_back_the_applied_head_and_reapplies() {
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(Vec::new());
    let first_target = declared_facts(vec![type_fact("person")]);
    let second_target = declared_facts(vec![type_fact("company"), type_fact("person")]);
    let first = manifest_with_derived_assertions(
        "0001_person",
        Vec::new(),
        &genesis,
        &first_target,
        &context,
    );
    let second = manifest_with_derived_assertions(
        "0002_company",
        vec![first.id().clone()],
        &first_target,
        &second_target,
        &context,
    );

    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    write_manifest(directory.path(), &second);

    let lowering = SchemaLoweringBinding::for_context(&context).expect("lowering binding");
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-rollback").expect("holder");

    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("apply the two-migration chain");
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let export = managed.schema_text().await.expect("post-apply export");
    assert!(export.contains("entity company"), "{export}");

    // Rolling back the additive head destroys the company type, so the
    // default policy demands an approval bound to the reverse transition.
    let removals = BTreeSet::from([second.id().clone()]);
    let unapproved = runner
        .rollback(directory.path(), &removals, &holder, &[])
        .await
        .expect_err("destructive reverse work requires approval");
    assert!(
        unapproved
            .to_string()
            .contains("migration_rollback_approval_required"),
        "{unapproved}"
    );

    let approval = MigrationApplyApproval::for_rollback(&second, SafetyClass::Destructive)
        .expect("rollback approval");
    let outcome = runner
        .rollback(
            directory.path(),
            &removals,
            &holder,
            std::slice::from_ref(&approval),
        )
        .await
        .expect("approved head rollback");
    assert!(matches!(
        outcome,
        MigrationDirectoryRollbackOutcome::Executed(MigrationRollbackOutcome::RolledBack { .. })
    ));
    let export = managed.schema_text().await.expect("post-rollback export");
    assert!(!export.contains("entity company"), "{export}");
    assert!(export.contains("entity person"), "{export}");

    let unknown = BTreeSet::from([migration_id("9999_unknown")]);
    let error = runner
        .rollback(directory.path(), &unknown, &holder, &[])
        .await
        .expect_err("an unknown rollback identity is not up to date");
    assert!(
        error
            .to_string()
            .contains("migration_history_unknown_rollback_target"),
        "{error}"
    );

    let outcome = runner
        .rollback(
            directory.path(),
            &removals,
            &holder,
            std::slice::from_ref(&approval),
        )
        .await
        .expect("repeat rollback on a retired ledger");
    assert!(matches!(
        outcome,
        MigrationDirectoryRollbackOutcome::UpToDate
    ));

    // The retired head is pending again and re-applies from the directory.
    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("re-apply the rolled-back head");
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let export = managed.schema_text().await.expect("post-reapply export");
    assert!(export.contains("entity company"), "{export}");

    journal
        .delete_database()
        .await
        .expect("delete isolated journal database");
    managed
        .delete_database()
        .await
        .expect("delete isolated managed database");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn joined_heads_preserve_the_applied_bonus_and_backfill() {
    merge_smoke::bonus_routes().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn independent_merges_apply_each_origin_once_and_restore_each_head() {
    merge_smoke::run().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn legacy_v1_arms_apply_and_roll_back_from_both_heads() {
    two_heads_round_trip(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn databases_at_two_heads_apply_the_join_and_roll_back_to_their_own_head() {
    two_heads_round_trip(false).await;
}

async fn two_heads_round_trip(legacy: bool) {
    let context = context();
    let genesis = declared_facts(Vec::new());
    let base_target = declared_facts(vec![type_fact("person")]);
    let company = declared_facts(vec![type_fact("company"), type_fact("person")]);
    let team = declared_facts(vec![type_fact("person"), type_fact("team")]);
    let merged = declared_facts(vec![
        type_fact("company"),
        type_fact("person"),
        type_fact("team"),
    ]);
    let manifest = |name: &str, parent: &VerifiedSchemaMigrationManifest, source, target| {
        manifest_with_derived_assertions(name, vec![parent.id().clone()], source, target, &context)
    };
    let base = manifest_with_derived_assertions(
        "0001_person",
        Vec::new(),
        &genesis,
        &base_target,
        &context,
    );
    let head_a = manifest("0002_company", &base, &base_target, &company);
    let head_b = manifest("0002_team", &base, &base_target, &team);
    let (first, second, join) = if legacy {
        let a = manifest("0003_sync-arm-1", &head_a, &company, &merged);
        let b = manifest("0003_sync-arm-2", &head_b, &team, &merged);
        let draft = SchemaMigrationDraft::join(
            migration_id("0003_sync"),
            vec![a.id().clone(), b.id().clone()],
        )
        .unwrap();
        (
            a,
            b,
            build_verified_manifest(draft, (&merged, &context)).unwrap(),
        )
    } else {
        let graph =
            MigrationHistoryGraph::from_verified([base.clone(), head_a.clone(), head_b.clone()])
                .unwrap();
        let merge = generate_merge_migration(
            &graph,
            &MigrationMergeRequest {
                app_label: "live-runner",
                base_name: "sync",
                heads: &[head_a.id().clone(), head_b.id().clone()],
                genesis_source: &genesis,
                desired: &merged,
                accepted_drops: &BTreeSet::new(),
                context: &context,
            },
        )
        .expect("generate both merge arms");
        let [arm_a, arm_b] = merge.arms() else {
            panic!("both heads need an arm")
        };
        (
            arm_a.manifest().clone(),
            arm_b.manifest().clone(),
            merge.join().manifest().clone(),
        )
    };
    let (arm_a, arm_b, join) = (&first, &second, &join);
    for arm in [arm_a, arm_b] {
        assert_eq!(arm.format(), &MigrationFormat::V1);
    }

    let directory = TempDirectory::new();
    for manifest in [&base, &head_a, &head_b] {
        write_manifest(directory.path(), manifest);
    }
    let holder = LeaseHolderId::new("live-join").expect("holder");
    let mut environments = Vec::new();
    for (head, arm, other_arm, absent) in [
        (&head_a, arm_a, arm_b, "entity team"),
        (&head_b, arm_b, arm_a, "entity company"),
    ] {
        let (managed, journal) = databases().await;
        let runner = TypeDbMigrationRunner::new(
            Arc::clone(&managed),
            Arc::clone(&journal),
            genesis.clone(),
            context.clone(),
            SchemaLoweringBinding::for_context(&context).expect("lowering binding"),
            MigrationSafetyPolicy::default_policy(),
        );
        let outcome = runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::Explicit(BTreeSet::from([head.id().clone()])),
                &holder,
                &[],
            )
            .await
            .expect("apply one branch head");
        assert!(matches!(
            outcome,
            MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
        ));
        environments.push((managed, journal, runner, head, arm, other_arm, absent));
    }
    let two_heads = environments[0]
        .2
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect_err("two heads have no default head");
    assert!(
        two_heads
            .to_string()
            .contains("migration_history_ambiguous_default_head"),
        "{two_heads}"
    );

    for manifest in [arm_a, arm_b, join] {
        write_manifest(directory.path(), manifest);
    }
    for (managed, _, runner, _, _, _, _) in &environments {
        let outcome = runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[],
            )
            .await
            .expect("each head applies its own arm and the join");
        assert!(matches!(
            outcome,
            MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
        ));
        let export = managed.schema_text().await.expect("joined export");
        for entity in ["entity company", "entity person", "entity team"] {
            assert!(export.contains(entity), "{export}");
        }
        let report = runner
            .verify(directory.path(), Some(&merged))
            .await
            .expect("joined verification");
        assert!(report.is_clean(), "findings: {:?}", report.findings());
        assert_eq!(report.applied_frontier(), &[join.id().clone()]);
    }

    for (managed, journal, runner, head, arm, other_arm, absent) in environments {
        // The ledger records which arm ran: the other arm is not applied.
        let foreign = runner
            .rollback(
                directory.path(),
                &BTreeSet::from([join.id().clone(), other_arm.id().clone()]),
                &holder,
                &[],
            )
            .await
            .expect_err("the other arm never ran here");
        assert!(
            foreign
                .to_string()
                .contains("migration_history_rollback_not_applied"),
            "{foreign}"
        );
        let approval = MigrationApplyApproval::for_rollback(arm, SafetyClass::Destructive)
            .expect("arm rollback approval");
        let outcome = runner
            .rollback(
                directory.path(),
                &BTreeSet::from([join.id().clone(), arm.id().clone()]),
                &holder,
                std::slice::from_ref(&approval),
            )
            .await
            .expect("roll back the join and this database's arm");
        assert!(matches!(
            outcome,
            MigrationDirectoryRollbackOutcome::Executed(
                MigrationRollbackOutcome::RolledBack { .. }
            )
        ));
        let export = managed.schema_text().await.expect("rolled-back export");
        assert!(!export.contains(absent), "{export}");
        let report = runner
            .verify(directory.path(), None)
            .await
            .expect("rolled-back verification");
        assert_eq!(report.applied_frontier(), &[head.id().clone()]);
        assert_eq!(
            report.observed_semantics(),
            Some(head.target_state().managed_semantic_schema())
        );
        assert_eq!(
            report.findings(),
            [MigrationDriftFinding::PendingMigrations {
                pending: vec![arm.id().clone(), join.id().clone()]
            }]
        );

        journal
            .delete_database()
            .await
            .expect("delete isolated journal database");
        managed
            .delete_database()
            .await
            .expect("delete isolated managed database");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_verifies_the_migration_state_triad() {
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(Vec::new());
    let first_target = declared_facts(vec![type_fact("person")]);
    let second_target = declared_facts(vec![type_fact("company"), type_fact("person")]);
    let first = manifest_with_derived_assertions(
        "0001_person",
        Vec::new(),
        &genesis,
        &first_target,
        &context,
    );
    let second = manifest_with_derived_assertions(
        "0002_company",
        vec![first.id().clone()],
        &first_target,
        &second_target,
        &context,
    );
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    write_manifest(directory.path(), &second);

    let lowering = SchemaLoweringBinding::for_context(&context).expect("lowering binding");
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-verify").expect("holder");

    // Before any apply, the untouched journal database has no control
    // schema; the read-only load refuses to bootstrap one and cannot
    // distinguish a never-migrated pair from a wiped journal, so verify
    // fails closed instead of reporting everything as merely pending.
    let error = runner
        .verify(directory.path(), Some(&second_target))
        .await
        .expect_err("pre-apply verification fails closed");
    let MigrationDirectoryApplyError::Diagnostic(diagnostic) = &error else {
        panic!("expected a diagnostic failure: {error}");
    };
    assert_eq!(
        diagnostic.code().as_str(),
        "migration_journal_import_pending",
    );

    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .expect("apply the chain");
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));

    // A coherent triad verifies clean.
    let report = runner
        .verify(directory.path(), Some(&second_target))
        .await
        .expect("clean verification");
    assert!(report.is_clean(), "findings: {:?}", report.findings());
    assert_eq!(report.applied_frontier(), &[second.id().clone()]);
    assert_eq!(
        report.observed_semantics(),
        Some(second.target_state().managed_semantic_schema()),
    );

    // A desired schema ahead of the committed head is divergence.
    let desired = declared_facts(vec![
        type_fact("company"),
        type_fact("person"),
        type_fact("team"),
    ]);
    let report = runner
        .verify(directory.path(), Some(&desired))
        .await
        .expect("desired divergence verification");
    assert!(matches!(
        report.findings(),
        [MigrationDriftFinding::DesiredDivergence { .. }]
    ));

    // Out-of-band schema mutation is live drift, never generation input.
    let mut transaction = managed
        .schema_transaction()
        .await
        .expect("open out-of-band transaction");
    transaction
        .query("define entity intruder;")
        .await
        .expect("mutate the managed schema out of band");
    transaction
        .commit()
        .await
        .expect("commit out-of-band change");
    let report = runner
        .verify(directory.path(), Some(&second_target))
        .await
        .expect("live drift verification");
    let [MigrationDriftFinding::LiveSemantics { recorded, observed }] = report.findings() else {
        panic!("expected exactly one live-semantics finding: {report:?}");
    };
    assert_eq!(recorded, second.target_state().managed_semantic_schema());
    assert_ne!(observed, recorded);

    journal
        .delete_database()
        .await
        .expect("delete isolated journal database");
    managed
        .delete_database()
        .await
        .expect("delete isolated managed database");
}

#[path = "../../../../tests/support/adopted_history.rs"]
mod adopted_history;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_applies_a_completed_legacy_frontier() {
    let (managed, journal) = databases().await;
    let context = context();
    let source = "define\nattribute tag, value string;\nentity person, owns tag[] @distinct;\n";
    let head = type_bridge_schema_compat::parse_adopted_genesis(
        DocumentId::new("head.typeql").unwrap(),
        source,
    )
    .unwrap();
    let target = type_bridge_schema_compat::parse_adopted_genesis(
        DocumentId::new("target.typeql").unwrap(),
        &format!("{source}entity company;\n"),
    )
    .unwrap();
    let bridge = adopted_history::bridge(&context, source);
    adopted_history::seed(&managed, &journal, &context, &bridge, source).await;
    // An interrupted importer may have installed the new schema without
    // publishing its mirror; the next apply must still import it.
    managed
        .execute_raw(MANAGED_FENCE_SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    let old = managed.derived_legacy_journal_database();
    let copied_query = "match $r isa typebridge-internal-migration-journal, has typebridge-internal-record-sequence \"1\", has typebridge-internal-record-payload $p, has typebridge-internal-record-payload-digest $d; fetch { \"payload\": $p, \"digest\": $d };";
    let old_query = copied_query.replace("typebridge-internal-", "typebridge-internal-v2-");
    let before = old.execute_raw(&old_query, TxType::Read).await.unwrap();
    let directory = TempDirectory::new();
    fs::write(directory.path().join("adopted-genesis.typeql"), source).unwrap();
    write_manifest(directory.path(), &bridge);
    write_manifest(
        directory.path(),
        &manifest_with_derived_assertions(
            "0001_company",
            vec![bridge.id().clone()],
            &head,
            &target,
            &context,
        ),
    );
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        head,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("completed-adoption").unwrap();
    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .unwrap();
    assert!(matches!(
        outcome,
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::UpToDate
    ));
    let export = managed.schema_text().await.unwrap();
    assert!(export.contains("entity company"), "{export}");
    assert!(export.contains("owns tag[]"), "{export}");
    assert!(export.contains("@distinct"), "{export}");
    adopted_history::assert_released_writers_fenced(&managed).await;
    let copied = journal
        .execute_raw(copied_query, TxType::Read)
        .await
        .unwrap();
    assert_eq!(
        format!("{before:?}"),
        format!("{copied:?}"),
        "copied payload and digest bytes must be unchanged"
    );
    let untouched = old.execute_raw(&old_query, TxType::Read).await.unwrap();
    assert_eq!(format!("{before:?}"), format!("{untouched:?}"));
    // Once imported, the old applied ledger is no longer an execution dependency.
    managed
        .execute_raw(
            "match $r isa type_bridge_migration; delete $r;",
            TxType::Write,
        )
        .await
        .unwrap();
    runner.verify(directory.path(), None).await.unwrap();
    // A restarted old runner is detected without reading its applied ledger.
    // A record edit is detected even when the old sequence counter is unchanged.
    old.execute_raw(
        "match $r isa typebridge-internal-v2-migration-journal; delete $r;",
        TxType::Write,
    )
    .await
    .unwrap();
    let error = runner.verify(directory.path(), None).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("migration_old_writer_after_import"),
        "{error}"
    );
    old.delete_database().await.unwrap();
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn atomic_typeql_data_step_applies_once_reverses_and_reapplies() {
    atomic_data_round_trip(0, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn atomic_plan_data_step_applies_once_reverses_and_reapplies() {
    atomic_data_round_trip(1, false).await;
}

fn entity_data_programs(
    schema: &DeclaredSchema,
    context: &ManagedDeltaContext,
    label: &str,
    fields: Vec<(
        type_bridge_contract::schema::OwnsFactId,
        type_bridge_contract::query_plan::QueryOperand,
    )>,
) -> (
    type_bridge_contract::migration_data::DataProgram,
    type_bridge_contract::migration_data::DataProgram,
) {
    use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
    use type_bridge_contract::migration_data::DataProgram;
    use type_bridge_contract::query_plan::{
        DeleteItem, InsertThing, Operation, PlanSpec, QueryOutput, QueryPattern, QueryPlan, Stage,
        WriteReturns,
    };
    let binding = BindingId::new(0).unwrap();
    let semantics = managed_schema_state(schema, context)
        .unwrap()
        .managed_semantic_schema()
        .clone();
    let build = |pipeline| {
        QueryPlan::new(
            PlanSpec {
                bindings: vec![AssertionBinding::new(
                    binding,
                    QueryVariable::new("person").unwrap(),
                )],
                inputs: vec![],
                given_rows: None,
                operation: Operation::Write {
                    returns: WriteReturns::Matched,
                },
                pipeline,
                output: QueryOutput::Rows { columns: vec![] },
                managed_semantics: semantics.clone(),
                functions: vec![],
            },
            schema,
        )
        .unwrap()
    };
    let forward = build(vec![Stage::Insert {
        things: vec![InsertThing {
            binding,
            type_id: entity_id(label),
            fields,
            players: vec![],
        }],
    }]);
    let reverse = build(vec![
        Stage::Match {
            patterns: vec![
                QueryPattern::Isa {
                    binding,
                    type_id: entity_id(label),
                    include_subtypes: false,
                }
                .into(),
            ],
        },
        Stage::Delete {
            items: vec![DeleteItem::Thing {
                optional: false,
                binding,
            }],
        },
    ]);
    (
        DataProgram::Plan {
            plan: Box::new(forward),
        },
        DataProgram::Plan {
            plan: Box::new(reverse),
        },
    )
}

fn data_person_step(
    schema: &DeclaredSchema,
    build: impl FnOnce(&Thing) -> Step,
) -> type_bridge_orm::step_program::StepProgram {
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};

    let projection = type_bridge_schema::project(
        &resolve(schema, &support::live_profile()).unwrap(),
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &[ProjectionHandler::python_v1()],
        &[],
    )
    .unwrap();
    let registry = type_bridge_orm::InstalledRuntimeProjection::try_new(projection)
        .unwrap()
        .manager_registry()
        .unwrap();
    let person = Thing::exact(entity_id("data-person"));
    type_bridge_orm::step_program::StepProgram::new(registry, build(&person).record().unwrap())
        .unwrap()
}

fn delete_one_after_first_person(
    schema: &DeclaredSchema,
) -> type_bridge_orm::step_program::StepProgram {
    data_person_step(schema, |p| p.step().offset(1).delete(p).one())
}

/// Inspect fresh managed and journal snapshots, without acquiring a lease or
/// relying on the runner's in-memory view of the unsuccessful attempt.
async fn assert_aborted_data_steps(managed: &Database, journal: &Database, attempts: usize) {
    use type_bridge_contract::reserved::{
        APPLIED_RECORD_KIND, DATA_STEP_ENTITY, DATA_STEP_EVENT_RECORD_KIND, JOURNAL_ENTITY,
        RECORD_KIND, RECORD_PAYLOAD, RECORD_SEQUENCE,
    };
    use type_bridge_orm::session::backend::QueryResult;
    let markers = format!("match $m isa {DATA_STEP_ENTITY}; fetch {{ \"iid\": iid($m) }};");
    assert!(
        matches!(managed.execute_raw(&markers, TxType::Read).await.unwrap(),
        QueryResult::Documents(rows) if rows.is_empty())
    );
    let records = format!(
        "match $r isa {JOURNAL_ENTITY}, has {RECORD_KIND} $kind, has {RECORD_PAYLOAD} $payload, has {RECORD_SEQUENCE} $seq; fetch {{ \"kind\": $kind, \"payload\": $payload, \"seq\": $seq }};"
    );
    let QueryResult::Documents(mut rows) =
        journal.execute_raw(&records, TxType::Read).await.unwrap()
    else {
        panic!("expected journal records");
    };
    rows.sort_by_key(|row| row["seq"].as_str().unwrap().parse::<u64>().unwrap());
    assert_eq!(
        rows.iter()
            .filter(|row| row["kind"] == APPLIED_RECORD_KIND)
            .count(),
        1
    );
    let events: Vec<_> = rows
        .iter()
        .filter(|row| row["kind"] == DATA_STEP_EVENT_RECORD_KIND)
        .map(|row| {
            let event: serde_json::Value =
                serde_json::from_str(row["payload"].as_str().unwrap()).unwrap();
            assert_eq!(event["step_id"], "seed-person");
            assert_eq!(event["direction"], "forward");
            event["event_kind"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        events,
        ["before_commit", "definitely_aborted"].repeat(attempts)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn data_plan_and_caught_provider_failure_leave_only_an_aborted_attempt() {
    use type_bridge_contract::id::AttributeId;
    use type_bridge_contract::migration_data::{DataProgram, DataStep};
    use type_bridge_contract::query_plan::QueryOperand;
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};

    let context = context();
    let empty = declared_facts(vec![]);
    let schema = typeql_to_declared(
        DocumentId::new("person-key.tql").unwrap(),
        "define attribute person-code, value string; entity data-person, owns person-code @key;",
    )
    .unwrap();
    let first = manifest_with_derived_assertions("0001_schema", vec![], &empty, &schema, &context);
    let key = OwnsFactId::new(
        entity_id("data-person"),
        AttributeId::new("person-code").unwrap(),
    )
    .unwrap();
    let value = QueryOperand::Literal {
        value: CanonicalValue::String(CanonicalString::new("private-key").unwrap()),
    };
    let (DataProgram::Plan { plan }, _) =
        entity_data_programs(&schema, &context, "data-person", vec![(key, value)])
    else {
        unreachable!()
    };
    let step_id = MigrationStepId::new("seed-person").unwrap();

    for callback in [false, true] {
        let (managed, journal) = databases().await;
        let mut users = type_bridge_schema_migration_typedb::MigrationUserSteps::default();
        let program = if callback {
            let plan = plan.clone();
            users
                .register(step_id.clone(), move |tx| {
                    let plan = plan.clone();
                    async move {
                        tx.execute_query("insert $p isa data-person, has person-code \"prefix\";")
                            .await
                            .unwrap();
                        let (limits, signal, deadline) = tx.step_execution_budget().unwrap();
                        let error = tx
                            .execute_plans(&[*plan], &limits, &signal, deadline)
                            .await
                            .unwrap_err();
                        let cause = type_bridge_orm::lower_execution_error(
                            error,
                            SdkProviderOperation::Write,
                        );
                        assert_eq!(cause.code(), ErrorCode::PROVIDER_OPERATION_FAILED);
                        let next = tx
                            .query("match $p isa data-person; reduce $n = count;")
                            .await
                            .unwrap_err();
                        assert_eq!(
                            type_bridge_orm::lower_execution_error(
                                next,
                                SdkProviderOperation::Read
                            ),
                            cause
                        );
                        let raw = tx
                            .execute_query("insert $p isa data-person;")
                            .await
                            .unwrap_err();
                        assert_eq!(raw.error_code(), cause.code());
                        assert_eq!(raw.message, cause.error_message());
                        Ok(())
                    }
                })
                .unwrap();
            DataProgram::User {
                step_id: step_id.clone(),
            }
        } else {
            DataProgram::Plan { plan: plan.clone() }
        };
        let data = build_verified_manifest(
            SchemaMigrationDraft::new(
                migration_id("0002_data"),
                vec![first.id().clone()],
                vec![MigrationStep::Data(
                    DataStep::new(step_id.clone(), program, None).unwrap(),
                )],
            )
            .unwrap(),
            (&schema, &context),
        )
        .unwrap();
        let directory = TempDirectory::new();
        write_manifest(directory.path(), &first);
        write_manifest(directory.path(), &data);
        let runner = TypeDbMigrationRunner::new(
            Arc::clone(&managed),
            Arc::clone(&journal),
            empty.clone(),
            context.clone(),
            SchemaLoweringBinding::for_context(&context).unwrap(),
            MigrationSafetyPolicy::default_policy(),
        )
        .with_user_steps(users);
        let holder = LeaseHolderId::new("duplicate-key").unwrap();
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::Explicit(BTreeSet::from([first.id().clone()])),
                &holder,
                &[],
            )
            .await
            .unwrap();
        managed
            .execute_raw(
                "insert $p isa data-person, has person-code \"private-key\";",
                TxType::Write,
            )
            .await
            .unwrap();
        let error = runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[MigrationApplyApproval::for_manifest(&data).unwrap()],
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&error, MigrationDirectoryApplyError::Diagnostic(diagnostic)
            if diagnostic.code() == ErrorCode::PROVIDER_OPERATION_FAILED),
            "callback={callback}: {error:?}"
        );
        assert!(!format!("{error:?}").contains("private-key"));
        assert_aborted_data_steps(&managed, &journal, 1).await;
        let rows = managed
            .execute_raw(
                "match $p isa data-person, has person-code $code; fetch {\"code\": $code};",
                TxType::Read,
            )
            .await
            .unwrap();
        assert!(
            matches!(rows, type_bridge_orm::session::backend::QueryResult::Documents(rows)
            if rows == [serde_json::json!({"code":"private-key"})])
        );
        journal.delete_database().await.unwrap();
        managed.delete_database().await.unwrap();
    }
}

async fn atomic_data_round_trip(program_kind: u8, checkpoint_gap: bool) {
    use type_bridge_contract::migration_data::{DataProgram, DataStep};
    let (managed, journal) = databases().await;
    let context = context();
    let empty = declared_facts(vec![]);
    let schema = declared_facts(vec![type_fact("data-person")]);
    let first = manifest_with_derived_assertions("0001_schema", vec![], &empty, &schema, &context);
    let (forward, reverse) = if program_kind == 1 {
        entity_data_programs(&schema, &context, "data-person", vec![])
    } else if matches!(program_kind, 2..=4 | 6) {
        let user = DataProgram::User {
            step_id: MigrationStepId::new("seed-person").unwrap(),
        };
        (user.clone(), user)
    } else {
        (
            DataProgram::Typeql {
                text: "insert $p isa data-person;".into(),
            },
            DataProgram::Typeql {
                text: "match $p isa data-person; delete $p;".into(),
            },
        )
    };
    let step = DataStep::new(
        MigrationStepId::new("seed-person").unwrap(),
        forward,
        (program_kind != 5).then_some(reverse),
    )
    .unwrap();
    let data = build_verified_manifest(
        SchemaMigrationDraft::new(
            migration_id("0002_data"),
            vec![first.id().clone()],
            vec![MigrationStep::Data(step)],
        )
        .unwrap(),
        (&schema, &context),
    )
    .unwrap();
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    write_manifest(directory.path(), &data);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        empty,
        context.clone(),
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let mut users = type_bridge_schema_migration_typedb::MigrationUserSteps::default();
    let escaped = Arc::new(std::sync::Mutex::new(None));
    let attempted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let failures: &[ErrorCode] = match program_kind {
        2 => &[
            ErrorCode::MIGRATION_EXECUTION_UNEXPECTED_OBSERVATION,
            ErrorCode::QUERY_MODEL_EXACTLY_ONE,
        ],
        4 => &[ErrorCode::MIGRATION_USER_STEP_PANICKED],
        6 => &[ErrorCode::RAW_TRANSACTION_FAILED],
        _ => &[],
    };
    if matches!(program_kind, 2..=4 | 6) {
        let program = Arc::new(if program_kind == 6 {
            data_person_step(&schema, |p| p.step().count())
        } else {
            delete_one_after_first_person(&schema)
        });
        let escaped = Arc::clone(&escaped);
        let attempted = Arc::clone(&attempted);
        users
            .register_with_reverse(
                MigrationStepId::new("seed-person").unwrap(),
                move |tx| {
                    let program = Arc::clone(&program);
                    let escaped = Arc::clone(&escaped);
                    let attempted = Arc::clone(&attempted);
                    async move {
                        assert!(tx.commit().await.is_err());
                        assert!(tx.rollback().await.is_err());
                        assert!(tx.close().await.is_err());
                        *escaped.lock().unwrap() = Some(tx.clone());
                        tx.execute_query("insert $p isa data-person;")
                            .await
                            .unwrap();
                        let attempt = attempted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if program_kind == 6 {
                            let (limits, signal, deadline) = tx.step_execution_budget().unwrap();
                            let query = if attempt == 0 {
                                "insert $p isa no-such-type;"
                            } else {
                                "match $p isa no-such-type; fetch { 'iid': iid($p) };"
                            };
                            let error = tx.execute_query(query).await.unwrap_err();
                            assert_eq!(error.error_code(), ErrorCode::PROVIDER_OPERATION_FAILED);
                            let next = program.execute(&tx, limits, &signal, deadline).await;
                            if attempt == 0 {
                                let diagnostic = type_bridge_orm::lower_execution_error(
                                    next.unwrap_err(),
                                    type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read,
                                );
                                assert_eq!(diagnostic.code(), ErrorCode::RAW_TRANSACTION_FAILED);
                                assert_eq!(
                                    tx.execute_query("match $p isa data-person; reduce $n = count;")
                                        .await.unwrap_err().error_code(),
                                    ErrorCode::RAW_TRANSACTION_FAILED
                                );
                            } else {
                                assert!(matches!(next.unwrap(), type_bridge_orm::step_program::StepOutcome::Count(1)));
                            }
                        } else if attempt < failures.len() {
                            assert_ne!(program_kind, 4, "injected callback panic");
                            let (limits, signal, deadline) = tx.step_execution_budget().unwrap();
                            let error = program
                                .execute(&tx, limits, &signal, deadline)
                                .await
                                .unwrap_err();
                            assert!(
                                matches!(error, type_bridge_orm::OrmError::Match(ref proof)
                                if proof.code() == ErrorCode::QUERY_MODEL_EXACTLY_ONE),
                                "{error}"
                            );
                            let cause = type_bridge_orm::lower_execution_error(
                                error, type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write,
                            );
                            let next = program.execute(&tx, limits, &signal, deadline).await.unwrap_err();
                            assert_eq!(type_bridge_orm::lower_execution_error(
                                next, type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Write,
                            ), cause);
                            let raw = tx.execute_query("insert $p isa data-person;").await.unwrap_err();
                            assert_eq!(raw.error_code(), cause.code());
                            assert_eq!(raw.message, cause.error_message());
                            if attempt == 0 {
                                return Err(type_bridge_contract::diagnostic::Diagnostic::new(
                                    ErrorCode::MIGRATION_EXECUTION_UNEXPECTED_OBSERVATION,
                                    "failure after data write",
                                ));
                            }
                        }
                        Ok(())
                    }
                },
                |tx| async move {
                    tx.execute_query("match $p isa data-person; delete $p;")
                        .await
                        .unwrap();
                    Ok(())
                },
            )
            .unwrap();
    }
    let runner = runner.with_user_steps(users);
    let holder = LeaseHolderId::new("data-runner").unwrap();
    let approval = MigrationApplyApproval::for_manifest(&data).unwrap();
    let count = |rows: type_bridge_orm::session::backend::QueryResult| match rows {
        type_bridge_orm::session::backend::QueryResult::Documents(rows)
        | type_bridge_orm::session::backend::QueryResult::Rows(rows) => rows.len(),
        other => panic!("unexpected answer {other:?}"),
    };
    let query = "match $p isa data-person; fetch { \"iid\": iid($p) };";
    if checkpoint_gap {
        use type_bridge_schema_migration::{
            MigrationExecutionJournal, MigrationExecutionProvider, MigrationLeaseStore,
        };
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::Explicit(BTreeSet::from([first.id().clone()])),
                &holder,
                &[],
            )
            .await
            .unwrap();
        let graph = type_bridge_schema_migration::MigrationHistoryGraph::from_verified([
            first.clone(),
            data.clone(),
        ])
        .unwrap();
        let plan = type_bridge_schema_migration::build_verified_migration_apply_plan(
            &graph,
            &BTreeSet::from([first.id().clone()]),
            &MigrationApplyTarget::DefaultHead,
            &context,
            &SchemaLoweringBinding::for_context(&context).unwrap(),
            &MigrationSafetyPolicy::default_policy(),
            std::slice::from_ref(&approval),
        )
        .unwrap();
        let binding = type_bridge_schema_migration_typedb::TypeDbExecutionBinding::new(
            Arc::clone(&managed),
            Arc::clone(&journal),
            context.clone(),
        )
        .unwrap();
        let catalog = type_bridge_schema_migration_typedb::VerifiedMigrationCatalog::new(
            graph.manifests().map(|(_, manifest)| manifest),
        )
        .unwrap();
        let store =
            type_bridge_schema_migration_typedb::TypeDbMigrationStore::new(&binding, catalog)
                .unwrap()
                .bind_plan(&plan)
                .unwrap();
        let provider = type_bridge_schema_migration_typedb::TypeDbMigrationProvider::new(
            &binding,
            plan.schema_authorities(),
        )
        .unwrap();
        let lease = store
            .acquire(
                &type_bridge_schema_migration::ExecutionScope::new(context.scope_id().clone()),
                &holder,
            )
            .await
            .unwrap();
        let source = plan.source_state().unwrap();
        let observed = provider
            .observe_managed_state(&lease, source, source)
            .await
            .unwrap();
        let record = type_bridge_schema_migration::PlanRecord::from_verified_plan(
            &lease,
            &plan,
            &[first.id().clone()],
            &observed,
        )
        .unwrap();
        store.begin_plan(&lease, record).await.unwrap();
        let step = data.steps()[0].as_data().unwrap();
        let event = type_bridge_schema_migration::DataStepEventRecord::new(
            &lease,
            &data,
            step,
            type_bridge_schema_migration::DataStepDirection::Forward,
            type_bridge_schema_migration::GroupJournalEventKind::BeforeCommit,
        )
        .unwrap();
        store.record_data_event(&lease, event).await.unwrap();
        if program_kind == 3 {
            let mut provider = provider;
            for stage in [None, Some(Arc::new(delete_one_after_first_person(&schema)))] {
                let cancellation = type_bridge_schema_migration::MigrationCancellation::default();
                let signal = cancellation.clone();
                let mut callbacks =
                    type_bridge_schema_migration_typedb::MigrationUserSteps::default();
                let escaped = Arc::new(std::sync::Mutex::new(None));
                let retained = Arc::clone(&escaped);
                callbacks
                    .register(MigrationStepId::new("seed-person").unwrap(), move |tx| {
                        let signal = signal.clone();
                        let retained = Arc::clone(&retained);
                        let stage = stage.clone();
                        async move {
                            *retained.lock().unwrap() = Some(tx.clone());
                            tx.execute_query("insert $p isa data-person;")
                                .await
                                .unwrap();
                            if let Some(stage) = stage {
                                // SDK callback workers can outlive the future awaiting them.
                                tokio::spawn(async move {
                                    let (limits, stop, deadline) =
                                        tx.step_execution_budget().unwrap();
                                    let mut write =
                                        std::pin::pin!(stage.execute(&tx, limits, &stop, deadline));
                                    let first_poll = std::future::poll_fn(|cx| {
                                        std::task::Poll::Ready(write.as_mut().poll(cx))
                                    })
                                    .await;
                                    assert!(
                                        first_poll.is_pending(),
                                        "expected an in-flight TypeDB write"
                                    );
                                    tokio::spawn(async move { signal.cancel() });
                                    stop.cancelled().await;
                                    let _ = write.await;
                                })
                                .await
                                .unwrap();
                            } else {
                                signal.cancel();
                            }
                            std::future::pending().await
                        }
                    })
                    .unwrap();
                provider = provider.with_user_steps(callbacks);
                let control = type_bridge_schema_migration::MigrationExecutionControl::new(
                    cancellation,
                    None,
                    Default::default(),
                );
                let failure = provider
                    .execute_data_step(
                        &lease,
                        &data,
                        step,
                        type_bridge_schema_migration::DataStepDirection::Forward,
                        &control,
                    )
                    .await
                    .unwrap_err();
                assert_eq!(
                    failure.certainty(),
                    type_bridge_schema_migration::GroupCommitCertainty::DefinitelyAborted
                );
                assert_eq!(
                    failure.diagnostic().code().as_str(),
                    "migration_execution_cancelled"
                );
                let saved = escaped.lock().unwrap().take().unwrap();
                assert!(saved.query("insert $p isa data-person;").await.is_err());
                assert_eq!(
                    count(managed.execute_raw(query, TxType::Read).await.unwrap()),
                    0
                );
                assert!(
                    !provider
                        .observe_data_step(
                            &lease,
                            &data,
                            step,
                            type_bridge_schema_migration::DataStepDirection::Forward
                        )
                        .await
                        .unwrap()
                );
            }
            let event = type_bridge_schema_migration::DataStepEventRecord::new(
                &lease,
                &data,
                step,
                type_bridge_schema_migration::DataStepDirection::Forward,
                type_bridge_schema_migration::GroupJournalEventKind::DefinitelyAborted,
            )
            .unwrap();
            store.record_data_event(&lease, event).await.unwrap();
        } else {
            provider
                .execute_data_step(
                    &lease,
                    &data,
                    step,
                    type_bridge_schema_migration::DataStepDirection::Forward,
                    &type_bridge_schema_migration::MigrationExecutionControl::default(),
                )
                .await
                .unwrap();
        }
        // Stop at the real durability boundary: data and marker committed,
        // but no Committed event or applied record was ever written.
        store.release(&lease).await.unwrap();
    }
    for (attempt, &expected) in failures.iter().enumerate() {
        let error = runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                std::slice::from_ref(&approval),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&error, MigrationDirectoryApplyError::Diagnostic(diagnostic)
            if diagnostic.code() == expected),
            "{error}"
        );
        let saved = escaped.lock().unwrap().take().unwrap();
        assert!(matches!(
            saved.query("insert $p isa data-person;").await,
            Err(type_bridge_orm::OrmError::Transaction(_))
        ));
        assert_eq!(
            saved
                .execute_query("insert $p isa data-person;")
                .await
                .unwrap_err()
                .error_code(),
            ErrorCode::RAW_TRANSACTION_CLOSED
        );
        assert_aborted_data_steps(&managed, &journal, attempt + 1).await;
        let rows = managed
            .execute_raw(
                "match $p isa data-person; fetch { \"iid\": iid($p) };",
                TxType::Read,
            )
            .await
            .unwrap();
        assert!(
            matches!(rows, type_bridge_orm::session::backend::QueryResult::Documents(rows) if rows.is_empty())
        );
    }
    runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            std::slice::from_ref(&approval),
        )
        .await
        .unwrap();
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                std::slice::from_ref(&approval)
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::UpToDate
    ));
    assert_eq!(
        count(managed.execute_raw(query, TxType::Read).await.unwrap()),
        1
    );
    if program_kind == 5 {
        let control_query = "match $c isa typebridge-internal-migration-control, has typebridge-internal-lease-fence $f, has typebridge-internal-next-sequence $n; fetch { \"fence\": $f, \"next\": $n };";
        let before = journal
            .execute_raw(control_query, TxType::Read)
            .await
            .unwrap();
        let error = runner
            .rollback(
                directory.path(),
                &BTreeSet::from([data.id().clone()]),
                &holder,
                &[],
            )
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("migration_rollback_irreversible_data"),
            "{error}"
        );
        let after = journal
            .execute_raw(control_query, TxType::Read)
            .await
            .unwrap();
        assert_eq!(format!("{before:?}"), format!("{after:?}"));
        assert_eq!(
            count(managed.execute_raw(query, TxType::Read).await.unwrap()),
            1
        );
        journal.delete_database().await.unwrap();
        managed.delete_database().await.unwrap();
        return;
    }
    let reverse = MigrationApplyApproval::for_rollback(&data, SafetyClass::Opaque).unwrap();
    runner
        .rollback(
            directory.path(),
            &BTreeSet::from([data.id().clone()]),
            &holder,
            &[reverse],
        )
        .await
        .unwrap();
    assert_eq!(
        count(managed.execute_raw(query, TxType::Read).await.unwrap()),
        0
    );
    runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[approval],
        )
        .await
        .unwrap();
    assert_eq!(
        count(managed.execute_raw(query, TxType::Read).await.unwrap()),
        1
    );
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn unregistered_user_step_refuses_before_any_control_write() {
    use type_bridge_contract::migration_data::{DataProgram, DataStep};
    let (managed, journal) = databases().await;
    let context = context();
    let empty = declared_facts(vec![]);
    let schema = declared_facts(vec![type_fact("data-person")]);
    let first = manifest_with_derived_assertions("0001_schema", vec![], &empty, &schema, &context);
    let data = build_verified_manifest(
        SchemaMigrationDraft::new(
            migration_id("0002_user"),
            vec![first.id().clone()],
            vec![MigrationStep::Data(
                DataStep::new(
                    MigrationStepId::new("derive").unwrap(),
                    DataProgram::User {
                        step_id: MigrationStepId::new("derive-person").unwrap(),
                    },
                    None,
                )
                .unwrap(),
            )],
        )
        .unwrap(),
        (&schema, &context),
    )
    .unwrap();
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    write_manifest(directory.path(), &data);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        empty,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let before_managed = managed.schema_text().await.unwrap();
    let before_journal = journal.schema_text().await.unwrap();
    let holder = LeaseHolderId::new("unregistered-user").unwrap();
    let error = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[MigrationApplyApproval::for_manifest(&data).unwrap()],
        )
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("migration_user_step_unregistered"),
        "{error}"
    );
    assert_eq!(managed.schema_text().await.unwrap(), before_managed);
    assert_eq!(journal.schema_text().await.unwrap(), before_journal);
    // A user program outside the selected closure does not block schema apply.
    runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::Explicit(BTreeSet::from([first.id().clone()])),
            &holder,
            &[],
        )
        .await
        .unwrap();
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn atomic_user_callback_rolls_back_errors_and_reverses() {
    atomic_data_round_trip(2, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn user_callback_step_after_raw_error_follows_provider_liveness() {
    atomic_data_round_trip(6, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn committed_data_marker_repairs_missing_journal_checkpoint_live() {
    atomic_data_round_trip(0, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn cancelled_user_callback_rolls_back_and_invalidates_handles_live() {
    atomic_data_round_trip(3, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn panicking_user_callback_rolls_back_before_retry_live() {
    atomic_data_round_trip(4, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn irreversible_data_refuses_rollback_before_lease_write_live() {
    atomic_data_round_trip(5, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB server paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn mixed_data_history_recovers_after_a_retired_rollback_prefix() {
    use type_bridge_contract::migration_data::{DataProgram, DataStep};
    let (managed, journal) = databases().await;
    let context = context();
    let empty = declared_facts(vec![]);
    let schema = declared_facts(vec![
        type_fact("data-a"),
        type_fact("data-b"),
        type_fact("data-c"),
    ]);
    let first = manifest_with_derived_assertions("0001_schema", vec![], &empty, &schema, &context);
    let user = DataProgram::User {
        step_id: MigrationStepId::new("derive-a").unwrap(),
    };
    let plan = entity_data_programs(&schema, &context, "data-c", vec![]);
    let programs = [
        ("0002_user", user.clone(), user),
        (
            "0003_typeql",
            DataProgram::Typeql {
                text: "insert $p isa data-b;".into(),
            },
            DataProgram::Typeql {
                text: "match $p isa data-b; delete $p;".into(),
            },
        ),
        ("0004_plan", plan.0, plan.1),
    ];
    let mut manifests = vec![first];
    for (name, forward, reverse) in programs {
        let step = DataStep::new(
            MigrationStepId::new("derive").unwrap(),
            forward,
            Some(reverse),
        )
        .unwrap();
        manifests.push(
            build_verified_manifest(
                SchemaMigrationDraft::new(
                    migration_id(name),
                    vec![manifests.last().unwrap().id().clone()],
                    vec![MigrationStep::Data(step)],
                )
                .unwrap(),
                (&schema, &context),
            )
            .unwrap(),
        );
    }
    let directory = TempDirectory::new();
    for manifest in &manifests {
        write_manifest(directory.path(), manifest);
    }
    let forward = manifests[1..]
        .iter()
        .map(|manifest| MigrationApplyApproval::for_manifest(manifest).unwrap())
        .collect::<Vec<_>>();
    let reverse = manifests[1..]
        .iter()
        .map(|manifest| {
            MigrationApplyApproval::for_rollback(manifest, SafetyClass::Opaque).unwrap()
        })
        .collect::<Vec<_>>();
    let removals = manifests[1..]
        .iter()
        .map(|manifest| manifest.id().clone())
        .collect();
    let reverse_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let reverse_attempt = Arc::clone(&reverse_calls);
    let mut users = type_bridge_schema_migration_typedb::MigrationUserSteps::default();
    users
        .register_with_reverse(
            MigrationStepId::new("derive-a").unwrap(),
            |tx| async move {
                tx.execute_query("insert $p isa data-a;").await.unwrap();
                Ok(())
            },
            move |tx| {
                let attempts = Arc::clone(&reverse_attempt);
                async move {
                    tx.execute_query("match $p isa data-a; delete $p;")
                        .await
                        .unwrap();
                    if attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                        return Err(type_bridge_contract::diagnostic::Diagnostic::new(
                            ErrorCode::MIGRATION_EXECUTION_ROLLBACK_STEP_POSITION,
                            "failure after reverse write",
                        ));
                    }
                    Ok(())
                }
            },
        )
        .unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        empty,
        context.clone(),
        SchemaLoweringBinding::for_context(&context).unwrap(),
        MigrationSafetyPolicy::default_policy(),
    )
    .with_user_steps(users);
    let holder = LeaseHolderId::new("mixed-data").unwrap();
    runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &forward,
        )
        .await
        .unwrap();
    let error = runner
        .rollback(directory.path(), &removals, &holder, &reverse)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("migration_execution_rollback_step_position"),
        "{error}"
    );
    for (label, expected) in [("data-a", 1), ("data-b", 0), ("data-c", 0)] {
        let result = managed
            .execute_raw(
                &format!("match $p isa {label}; fetch {{ \"iid\": iid($p) }};"),
                TxType::Read,
            )
            .await
            .unwrap();
        assert!(
            matches!(result, type_bridge_orm::session::backend::QueryResult::Documents(rows) if rows.len() == expected)
        );
    }
    runner
        .rollback(directory.path(), &removals, &holder, &reverse)
        .await
        .unwrap();
    assert_eq!(reverse_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &forward,
        )
        .await
        .unwrap();
    for label in ["data-a", "data-b", "data-c"] {
        let result = managed
            .execute_raw(
                &format!("match $p isa {label}; fetch {{ \"iid\": iid($p) }};"),
                TxType::Read,
            )
            .await
            .unwrap();
        assert!(
            matches!(result, type_bridge_orm::session::backend::QueryResult::Documents(rows) if rows.len() == 1)
        );
    }
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB server"]
async fn catalog_import_checks_adoption_evidence_before_any_new_journal_write() {
    use type_bridge_schema_migration::{
        MigrationCatalog, VerifiedMigrationHistoryBundle, discover_verified_migration_chain,
        encode_verified_migration_history_bundle,
    };
    use type_bridge_schema_migration_typedb::{
        ManagedDatabasePairAdministrator, ManagedDatabasePairCreateOutcome,
        ManagedDatabasePairState, execute_catalog_apply_plan_controlled,
    };
    for mismatch in [
        None,
        Some("anchor"),
        Some("sentinel"),
        Some("applied-set"),
        Some("bridge"),
    ] {
        let (managed, journal) = databases().await;
        journal.delete_database().await.unwrap();
        let context = context();
        let source = "define entity person;\n";
        let head = type_bridge_schema_compat::parse_adopted_genesis(
            DocumentId::new("catalog-adopted.typeql").unwrap(),
            source,
        )
        .unwrap();
        let target = type_bridge_schema_compat::parse_adopted_genesis(
            DocumentId::new("catalog-target.typeql").unwrap(),
            "define entity person; entity company;\n",
        )
        .unwrap();
        let bridge = adopted_history::bridge(&context, source);
        adopted_history::seed(&managed, &journal, &context, &bridge, source).await;
        let old = managed.derived_legacy_journal_database();
        let administrator = ManagedDatabasePairAdministrator::new(
            Arc::clone(&managed),
            Arc::clone(&journal),
            context.scope_id().clone(),
        )
        .unwrap();
        assert_eq!(
            administrator.inspect().await.unwrap(),
            ManagedDatabasePairState::ImportPending
        );
        assert_eq!(
            administrator.create_database_outcome().await.unwrap(),
            ManagedDatabasePairCreateOutcome::AlreadyExists
        );
        let mut tx = managed.read_transaction().await.unwrap();
        type_bridge_orm::plan_authority::verify_import_pending_query_control_scope(
            &mut tx,
            context.scope_id(),
            false,
            None,
            &type_bridge_orm::session::backend::AnswerCancellation::default(),
        )
        .await
        .unwrap();
        tx.close().await.unwrap();
        let tamper = match mismatch {
            Some("anchor") => Some((
                managed.as_ref(),
                "match $a isa typebridge-internal-v2-legacy-cutover; delete $a;",
            )),
            Some("sentinel") => Some((
                managed.as_ref(),
                "match $a isa type_bridge_migration, has migration_name \"__legacy_writer_cutover__\"; delete $a;",
            )),
            Some("applied-set") => Some((
                managed.as_ref(),
                "match $a isa type_bridge_migration, has migration_name \"0001_initial\", has migration_checksum $checksum; delete has $checksum of $a; insert $a has migration_checksum \"2222222222222222\";",
            )),
            Some("bridge") => Some((
                &old,
                "match $a isa typebridge-internal-v2-migration-journal; delete $a;",
            )),
            None => None,
            _ => unreachable!(),
        };
        if let Some((database, query)) = tamper {
            database.execute_raw(query, TxType::Write).await.unwrap();
        }
        let directory = TempDirectory::new();
        write_manifest(directory.path(), &bridge);
        write_manifest(
            directory.path(),
            &manifest_with_derived_assertions(
                "0001_company",
                vec![bridge.id().clone()],
                &head,
                &target,
                &context,
            ),
        );
        let graph = discover_verified_migration_chain(directory.path(), &head, &context).unwrap();
        let bundle = VerifiedMigrationHistoryBundle::from_graph(&graph).unwrap();
        let catalog = MigrationCatalog::open(
            &encode_verified_migration_history_bundle(&bundle).unwrap(),
            &context,
        )
        .unwrap();
        let plan = catalog
            .authorize_apply(
                &BTreeSet::from([bridge.id().clone()]),
                &MigrationApplyTarget::DefaultHead,
                &MigrationSafetyPolicy::default_policy(),
                &[],
            )
            .unwrap();
        let result = execute_catalog_apply_plan_controlled(
            Arc::clone(&managed),
            &catalog,
            &LeaseHolderId::new("sdk-first-import").unwrap(),
            &plan,
            &type_bridge_schema_migration::MigrationExecutionControl::default(),
        )
        .await;
        if let Some(mismatch) = mismatch {
            let error = result.expect_err(mismatch);
            assert_eq!(
                error.code().as_str(),
                "migration_journal_import_invalid",
                "{mismatch}: {error}"
            );
            assert!(
                !journal.database_exists().await.unwrap(),
                "{mismatch} wrote a new journal"
            );
        } else {
            assert!(matches!(
                result.unwrap(),
                MigrationExecutionOutcome::Applied { .. }
            ));
            assert_eq!(
                administrator.inspect().await.unwrap(),
                ManagedDatabasePairState::OwnedPair
            );
            assert!(
                managed
                    .schema_text()
                    .await
                    .unwrap()
                    .contains("entity company")
            );
            managed
                .execute_raw(
                    "match $row isa type_bridge_migration; delete $row;",
                    TxType::Write,
                )
                .await
                .unwrap();
            let next_target = type_bridge_schema_compat::parse_adopted_genesis(
                DocumentId::new("catalog-next.typeql").unwrap(),
                "define entity person; entity company; entity project;\n",
            )
            .unwrap();
            write_manifest(
                directory.path(),
                &manifest_with_derived_assertions(
                    "0002_project",
                    vec![migration_id("0001_company")],
                    &target,
                    &next_target,
                    &context,
                ),
            );
            let graph =
                discover_verified_migration_chain(directory.path(), &head, &context).unwrap();
            let bundle = VerifiedMigrationHistoryBundle::from_graph(&graph).unwrap();
            let catalog = MigrationCatalog::open(
                &encode_verified_migration_history_bundle(&bundle).unwrap(),
                &context,
            )
            .unwrap();
            let applied = type_bridge_schema_migration_typedb::load_catalog_applied_migrations(
                Arc::clone(&managed),
                &catalog,
            )
            .await
            .unwrap()
            .into_iter()
            .collect();
            let repeat = catalog
                .authorize_apply(
                    &applied,
                    &MigrationApplyTarget::DefaultHead,
                    &MigrationSafetyPolicy::default_policy(),
                    &[],
                )
                .unwrap();
            let repeated = execute_catalog_apply_plan_controlled(
                Arc::clone(&managed),
                &catalog,
                &LeaseHolderId::new("sdk-after-import").unwrap(),
                &repeat,
                &type_bridge_schema_migration::MigrationExecutionControl::default(),
            )
            .await
            .unwrap();
            assert!(matches!(
                repeated,
                MigrationExecutionOutcome::Applied { .. }
            ));
        }
        administrator
            .plan_delete()
            .await
            .unwrap()
            .execute()
            .await
            .unwrap();
        assert!(!old.database_exists().await.unwrap());
        assert!(!managed.database_exists().await.unwrap());
        assert!(!journal.database_exists().await.unwrap());
        administrator.create_database_outcome().await.unwrap();
        assert_eq!(
            administrator.inspect().await.unwrap(),
            ManagedDatabasePairState::StandaloneManaged
        );
        managed.delete_database().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_regex_escapes_round_trip_and_accept_matching_data() {
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(Vec::new());
    let target = typeql_to_declared(
        DocumentId::new("regex.tql").unwrap(),
        r#"define attribute code, value string @regex("^[A-Z]{2}\d+$");
        attribute ref, value string;
        entity item, owns code, owns ref @regex("^\w+\.\w+$");"#,
    )
    .unwrap();
    let manifest =
        manifest_with_derived_assertions("0001_regex", vec![], &genesis, &target, &context);
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &manifest);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-regex").unwrap();
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let mut tx = managed.write_transaction().await.unwrap();
    tx.query(r#"insert $x isa item, has code "AB12", has ref "abc.def";"#)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::UpToDate
    ));
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn refused_plans_close_and_stuck_plans_can_be_abandoned_safely() {
    use type_bridge_schema_migration::{
        ExecutionScope, GroupEventRecord, GroupJournalEventKind, MigrationDirectory,
        MigrationExecutionJournal, MigrationLeaseStore, PlanRecord,
        build_verified_migration_apply_plan,
    };
    use type_bridge_schema_migration_typedb::{
        TypeDbExecutionBinding, TypeDbMigrationStore, VerifiedMigrationCatalog,
    };
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(vec![]);
    let base = declared_facts(vec![type_fact("person")]);
    let abstract_target = typeql_to_declared(
        DocumentId::new("abstract.tql").unwrap(),
        "define entity person @abstract;",
    )
    .unwrap();
    let next = declared_facts(vec![type_fact("person"), type_fact("company")]);
    let first = manifest_with_derived_assertions("0001_base", vec![], &genesis, &base, &context);
    let refused = manifest_with_derived_assertions(
        "0002_abstract",
        vec![first.id().clone()],
        &base,
        &abstract_target,
        &context,
    );
    let second = manifest_with_derived_assertions(
        "0002_company",
        vec![first.id().clone()],
        &base,
        &next,
        &context,
    );
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context.clone(),
        lowering.clone(),
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-refused-plan").unwrap();
    runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .unwrap();
    let mut tx = managed.write_transaction().await.unwrap();
    tx.query("insert $p isa person;").await.unwrap();
    tx.commit().await.unwrap();
    write_manifest(directory.path(), &refused);
    let error = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("migration_typedb_assertion_failed"),
        "{error}"
    );
    let report = runner.verify(directory.path(), None).await.unwrap();
    assert!(!format!("{:?}", report.findings()).contains("migration_typedb_open_plan"));
    fs::remove_file(directory.path().join("0002_abstract.tbmigration.json")).unwrap();
    write_manifest(directory.path(), &second);
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let mut tx = managed.write_transaction().await.unwrap();
    tx.query("insert $c isa company;").await.unwrap();
    tx.commit().await.unwrap();
    let reverse_approval =
        MigrationApplyApproval::for_rollback(&second, SafetyClass::Destructive).unwrap();
    let refusal = runner
        .rollback(
            directory.path(),
            &BTreeSet::from([second.id().clone()]),
            &holder,
            &[reverse_approval],
        )
        .await;
    assert!(!matches!(
        refusal,
        Ok(MigrationDirectoryRollbackOutcome::Executed(
            MigrationRollbackOutcome::RolledBack { .. }
        ))
    ));
    assert!(
        !format!(
            "{:?}",
            runner
                .verify(directory.path(), None)
                .await
                .unwrap()
                .findings()
        )
        .contains("migration_typedb_open_plan")
    );
    let third_target = declared_facts(vec![
        type_fact("person"),
        type_fact("company"),
        type_fact("other"),
    ]);
    let third = manifest_with_derived_assertions(
        "0003_other",
        vec![second.id().clone()],
        &next,
        &third_target,
        &context,
    );
    write_manifest(directory.path(), &third);
    // Simulate a historical refusal: persist the plan without executing any group.
    let graph = runner.discover(directory.path()).unwrap();
    let basis = BTreeSet::from([first.id().clone(), second.id().clone()]);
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
    let binding =
        TypeDbExecutionBinding::new(Arc::clone(&managed), Arc::clone(&journal), context.clone())
            .unwrap();
    let catalog =
        VerifiedMigrationCatalog::new(graph.manifests().map(|(_, manifest)| manifest)).unwrap();
    let store = TypeDbMigrationStore::new(&binding, catalog)
        .unwrap()
        .bind_plan(&plan)
        .unwrap();
    let scope = ExecutionScope::new(context.scope_id().clone());
    let lease = store.acquire(&scope, &holder).await.unwrap();
    let record = PlanRecord::from_verified_plan(
        &lease,
        &plan,
        plan.applied_migrations(),
        plan.source_state().unwrap(),
    )
    .unwrap();
    store.begin_plan(&lease, record).await.unwrap();
    store.release(&lease).await.unwrap();
    let report = runner.verify(directory.path(), None).await.unwrap();
    assert!(format!("{:?}", report.findings()).contains("migration_typedb_open_plan"));
    let capability = MigrationDirectory::open_ambient(directory.path()).unwrap();
    assert!(runner.abandon_plan_in(&capability, &holder).await.unwrap());
    assert!(!runner.abandon_plan_in(&capability, &holder).await.unwrap());
    // Unknown commit evidence is preserved even when the live schema looks unchanged.
    let lease = store.acquire(&scope, &holder).await.unwrap();
    store
        .begin_plan(
            &lease,
            PlanRecord::from_verified_plan(
                &lease,
                &plan,
                plan.applied_migrations(),
                plan.source_state().unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let migration = &plan.migrations()[0];
    let group = &migration.transaction_groups()[0];
    store
        .record_group_event(
            &lease,
            GroupEventRecord::new(
                &lease,
                migration,
                group,
                GroupJournalEventKind::BeforeCommit,
                None,
            )
            .unwrap(),
        )
        .await
        .unwrap();
    store
        .record_group_event(
            &lease,
            GroupEventRecord::new(
                &lease,
                migration,
                group,
                GroupJournalEventKind::CommitOutcomeUnknown,
                None,
            )
            .unwrap(),
        )
        .await
        .unwrap();
    store.release(&lease).await.unwrap();
    let error = runner
        .abandon_plan_in(&capability, &holder)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("migration_typedb_abandon_plan_unsafe"),
        "{error}"
    );
    // Restore exact history and let normal recovery prove source and execute once.
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    assert!(
        runner
            .verify(directory.path(), None)
            .await
            .unwrap()
            .is_clean()
    );
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_tightens_maximum_and_removes_widened_interfaces() {
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(vec![]);
    let source_text = "define attribute nick, value string; entity person, owns nick @card(0..), plays friendship:friend; relation friendship, relates friend @card(0..);";
    let source =
        typeql_to_declared(DocumentId::new("card-source.tql").unwrap(), source_text).unwrap();
    let tightened = typeql_to_declared(
        DocumentId::new("card-tightened.tql").unwrap(),
        &source_text.replace("owns nick @card(0..)", "owns nick @card(0..2)"),
    )
    .unwrap();
    let target = typeql_to_declared(
        DocumentId::new("card-target.tql").unwrap(),
        "define attribute nick, value string; entity person;",
    )
    .unwrap();
    let first = manifest_with_derived_assertions("0001_cards", vec![], &genesis, &source, &context);
    let second = manifest_with_derived_assertions(
        "0002_tighten",
        vec![first.id().clone()],
        &source,
        &tightened,
        &context,
    );
    let third = manifest_with_derived_assertions(
        "0003_drop",
        vec![second.id().clone()],
        &tightened,
        &target,
        &context,
    );
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &first);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-card").unwrap();
    runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .unwrap();
    let mut tx = managed.write_transaction().await.unwrap();
    tx.query("insert $a isa person, has nick \"a\", has nick \"b\"; $b isa person; $r isa friendship, links (friend: $a, friend: $b);").await.unwrap();
    tx.commit().await.unwrap();
    write_manifest(directory.path(), &second);
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    let mut tx = managed.write_transaction().await.unwrap();
    tx.query("match $r isa friendship; delete $r;")
        .await
        .unwrap();
    tx.query("match $p isa person; delete $p;").await.unwrap();
    tx.commit().await.unwrap();
    write_manifest(directory.path(), &third);
    let approval = MigrationApplyApproval::for_manifest(&third).unwrap();
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[approval]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    assert!(
        runner
            .verify(directory.path(), None)
            .await
            .unwrap()
            .is_clean()
    );
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_migrates_role_specialization_in_first_and_later_migrations() {
    let (managed, journal) = databases().await;
    let context = context();
    let genesis = declared_facts(vec![]);
    let initial = "define relation base @abstract, relates source; relation initial-link sub base, relates origin as source; relation later-link sub base, relates local;";
    let added = format!("{initial} relation added-link sub base, relates added-origin as source;");
    let changed = added.replace("relates local;", "relates local as source;");
    let first_target =
        typeql_to_declared(DocumentId::new("role-first.tql").unwrap(), initial).unwrap();
    let second_target =
        typeql_to_declared(DocumentId::new("role-added.tql").unwrap(), &added).unwrap();
    let third_target =
        typeql_to_declared(DocumentId::new("role-changed.tql").unwrap(), &changed).unwrap();
    let first = manifest_with_derived_assertions(
        "0001_specialization",
        vec![],
        &genesis,
        &first_target,
        &context,
    );
    let second = manifest_with_derived_assertions(
        "0002_specialization",
        vec![first.id().clone()],
        &first_target,
        &second_target,
        &context,
    );
    let graph = type_bridge_schema_migration::MigrationHistoryGraph::from_verified([
        first.clone(),
        second.clone(),
    ])
    .unwrap();
    let generated = type_bridge_schema_migration::generate_next_migration(
        &graph,
        &type_bridge_schema_migration::MigrationGenerationRequest {
            app_label: "live-runner",
            base_name: "specialization",
            genesis_source: &genesis,
            desired: &third_target,
            context: &context,
        },
    )
    .unwrap();
    let type_bridge_schema_migration::MigrationGenerationOutcome::Generated(generated) = generated
    else {
        panic!("expected specialization migration")
    };
    let third = generated.manifest().clone();
    let directory = TempDirectory::new();
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-specialization").unwrap();
    for migration in [&first, &second, &third] {
        write_manifest(directory.path(), migration);
        assert!(matches!(
            runner
                .apply(
                    directory.path(),
                    &MigrationApplyTarget::DefaultHead,
                    &holder,
                    &[]
                )
                .await
                .unwrap(),
            MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
        ));
        assert!(
            runner
                .verify(directory.path(), None)
                .await
                .unwrap()
                .is_clean()
        );
    }
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_adds_executes_observes_and_removes_functions_with_metadata() {
    use type_bridge_schema_migration::{
        MigrationGenerationOutcome, MigrationGenerationRequest, MigrationHistoryGraph,
        generate_next_migration,
    };
    let context = context();
    let genesis = declared_facts(vec![]);
    let target = typeql_to_declared(DocumentId::new("functions.tql").unwrap(),
        "define fun z_value() -> integer: match let $n = 7; return first $n; fun a_caller() -> integer @doc(\"calls z_value\"): match let $n = z_value(); return first $n;").unwrap();
    let MigrationGenerationOutcome::Generated(first) = generate_next_migration(
        &MigrationHistoryGraph::from_verified([]).unwrap(),
        &MigrationGenerationRequest {
            app_label: "live-runner",
            base_name: "functions",
            genesis_source: &genesis,
            desired: &target,
            context: &context,
        },
    )
    .unwrap() else {
        panic!("function migration")
    };
    let graph = MigrationHistoryGraph::from_verified([first.manifest().clone()]).unwrap();
    let MigrationGenerationOutcome::Generated(second) = generate_next_migration(
        &graph,
        &MigrationGenerationRequest {
            app_label: "live-runner",
            base_name: "remove_functions",
            genesis_source: &genesis,
            desired: &genesis,
            context: &context,
        },
    )
    .unwrap() else {
        panic!("function removal")
    };
    let (managed, journal) = databases().await;
    let directory = TempDirectory::new();
    write_manifest(directory.path(), first.manifest());
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-functions").unwrap();
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    assert!(
        runner
            .verify(directory.path(), None)
            .await
            .unwrap()
            .is_clean()
    );
    let mut tx = managed.read_transaction().await.unwrap();
    let result = tx
        .query("match let $answer = a_caller(); fetch { \"answer\": $answer };")
        .await
        .unwrap();
    let type_bridge_orm::session::backend::QueryResult::Documents(documents) = result else {
        panic!("function fetch documents")
    };
    assert_eq!(documents, vec![serde_json::json!({"answer": 7})]);
    tx.close().await.unwrap();
    write_manifest(directory.path(), second.manifest());
    let approval = MigrationApplyApproval::for_manifest(second.manifest()).unwrap();
    assert!(matches!(
        runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &holder,
                &[approval]
            )
            .await
            .unwrap(),
        MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
    ));
    assert!(
        runner
            .verify(directory.path(), None)
            .await
            .unwrap()
            .is_clean()
    );
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_applies_split_yaml_reference_fixture_as_first_migration() {
    let context = context();
    let genesis = declared_facts(vec![]);
    let documents = type_bridge_schema::SchemaDocumentSet::parse([(
        DocumentId::new("reference-fixture.yaml").unwrap(),
        include_str!("../../../../docs/fixtures/split-yaml-v1/schema/fixture.yaml"),
    )])
    .unwrap();
    let target = type_bridge_schema::normalize_documents(&documents).unwrap();
    let migration =
        manifest_with_derived_assertions("0001_reference", vec![], &genesis, &target, &context);
    let (managed, journal) = databases().await;
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &migration);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-reference-fixture").unwrap();
    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .unwrap();
    assert!(
        matches!(
            outcome,
            MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
        ),
        "{outcome:?}"
    );
    assert!(
        runner
            .verify(directory.path(), None)
            .await
            .unwrap()
            .is_clean()
    );
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn specializing_role_requires_its_inherited_player() {
    let context = context();
    let genesis = declared_facts(vec![]);
    let target = typeql_to_declared(DocumentId::new("required-specialization.tql").unwrap(),
        "define relation base @abstract, relates source @card(1); relation child sub base, relates origin as source; entity person, plays child:origin;").unwrap();
    let migration =
        manifest_with_derived_assertions("0001_required_role", vec![], &genesis, &target, &context);
    let (managed, journal) = databases().await;
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &migration);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let holder = LeaseHolderId::new("live-required-role").unwrap();
    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &holder,
            &[],
        )
        .await
        .unwrap();
    assert!(
        matches!(
            outcome,
            MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
        ),
        "{outcome:?}"
    );
    let mut tx = managed.write_transaction().await.unwrap();
    tx.query("insert $r isa child;").await.unwrap();
    let error = tx.commit().await.unwrap_err();
    assert!(error.to_string().contains("CNT5"), "{error}");
    tx.close().await.unwrap();
    let mut tx = managed.write_transaction().await.unwrap();
    tx.query("insert $p isa person; $r isa child, links (origin: $p);")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    tx.close().await.unwrap();
    assert!(
        runner
            .verify(directory.path(), None)
            .await
            .unwrap()
            .is_clean()
    );
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn runner_applies_strictly_narrowed_ownership_constraints() {
    let context = context();
    let genesis = declared_facts(vec![]);
    let target = typeql_to_declared(DocumentId::new("narrowed-owns.tql").unwrap(),
        "define attribute score, value integer @range(0..100); attribute choice, value integer @values(1, 2, 3); attribute code, value string @regex(\"^[A-Z]+$\"); entity person, owns score @range(10..90), owns choice @values(1, 2), owns code @regex(\"^ABC$\");").unwrap();
    let migration =
        manifest_with_derived_assertions("0001_narrowed", vec![], &genesis, &target, &context);
    let (managed, journal) = databases().await;
    let directory = TempDirectory::new();
    write_manifest(directory.path(), &migration);
    let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
    let runner = TypeDbMigrationRunner::new(
        Arc::clone(&managed),
        Arc::clone(&journal),
        genesis,
        context,
        lowering,
        MigrationSafetyPolicy::default_policy(),
    );
    let outcome = runner
        .apply(
            directory.path(),
            &MigrationApplyTarget::DefaultHead,
            &LeaseHolderId::new("live-narrowed-owns").unwrap(),
            &[],
        )
        .await
        .unwrap();
    assert!(
        matches!(
            outcome,
            MigrationDirectoryApplyOutcome::Executed(MigrationExecutionOutcome::Applied { .. })
        ),
        "{outcome:?}"
    );
    managed
        .execute_raw(
            "insert $p isa person, has score 50, has choice 2, has code \"ABC\";",
            TxType::Write,
        )
        .await
        .unwrap();
    for query in [
        "insert $p isa person, has score 5;",
        "insert $p isa person, has choice 3;",
        "insert $p isa person, has code \"ABCD\";",
    ] {
        assert!(
            managed.execute_raw(query, TxType::Write).await.is_err(),
            "accepted {query}"
        );
    }
    assert!(
        runner
            .verify(directory.path(), None)
            .await
            .unwrap()
            .is_clean()
    );
    journal.delete_database().await.unwrap();
    managed.delete_database().await.unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB paired with TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"]
async fn killed_schema_group_resumes_before_or_after_commit() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use type_bridge_schema_migration::{
        ExecutionScope, GroupEventRecord, GroupJournalEventKind, MigrationExecutionJournal,
        MigrationExecutionProvider, MigrationLeaseStore, PlanRecord,
        build_verified_migration_apply_plan,
    };
    use type_bridge_schema_migration_typedb::{
        TypeDbExecutionBinding, TypeDbMigrationProvider, TypeDbMigrationStore,
        VerifiedMigrationCatalog,
    };

    // The child uses the real provider/store and stops at an exact durable boundary.
    // Killing it leaves neither a Rust drop nor a lease-release cleanup path.
    if let Ok(mode) = env::var("TYPE_BRIDGE_KILL_GROUP_CHILD") {
        let (address, _, username, password, options) = connection();
        let name = env::var("TYPE_BRIDGE_KILL_GROUP_DATABASE").unwrap();
        let managed = Arc::new(
            Database::connect_with_options(&address, &name, &username, &password, options.clone())
                .await
                .unwrap(),
        );
        let journal = Arc::new(
            Database::connect_with_options(
                &address,
                &derived_journal_database_name(&name),
                &username,
                &password,
                options,
            )
            .await
            .unwrap(),
        );
        let context = context();
        let lowering = SchemaLoweringBinding::for_context(&context).unwrap();
        let policy = MigrationSafetyPolicy::default_policy();
        let runner = TypeDbMigrationRunner::new(
            Arc::clone(&managed),
            Arc::clone(&journal),
            declared_facts(vec![]),
            context.clone(),
            lowering.clone(),
            policy.clone(),
        );
        let directory = env::var("TYPE_BRIDGE_KILL_GROUP_DIRECTORY").unwrap();
        let graph = runner.discover(Path::new(&directory)).unwrap();
        let plan = build_verified_migration_apply_plan(
            &graph,
            &BTreeSet::new(),
            &MigrationApplyTarget::DefaultHead,
            &context,
            &lowering,
            &policy,
            &[],
        )
        .unwrap();
        let binding = TypeDbExecutionBinding::new(managed, journal, context.clone()).unwrap();
        let catalog = VerifiedMigrationCatalog::new(graph.manifests().map(|(_, m)| m)).unwrap();
        let store = TypeDbMigrationStore::new(&binding, catalog)
            .unwrap()
            .bind_plan(&plan)
            .unwrap();
        store.ensure_control_schema().await.unwrap();
        let provider = TypeDbMigrationProvider::new(&binding, plan.schema_authorities()).unwrap();
        let lease = store
            .acquire(
                &ExecutionScope::new(context.scope_id().clone()),
                &LeaseHolderId::new("killed-schema-child").unwrap(),
            )
            .await
            .unwrap();
        store
            .begin_plan(
                &lease,
                PlanRecord::from_verified_plan(
                    &lease,
                    &plan,
                    plan.applied_migrations(),
                    plan.source_state().unwrap(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        let migration = &plan.migrations()[0];
        let group = &migration.transaction_groups()[0];
        let step = &migration.steps()[group.end_step_index() - 1];
        let delta = step.step().as_schema_delta().unwrap().delta();
        let mut transaction = provider
            .prepare_group(&lease, delta.source(), delta.target())
            .await
            .unwrap();
        for unit in step.lowering().unwrap().units() {
            transaction.execute_statement_unit(unit).await.unwrap();
        }
        store
            .record_group_event(
                &lease,
                GroupEventRecord::new(
                    &lease,
                    migration,
                    group,
                    GroupJournalEventKind::BeforeCommit,
                    None,
                )
                .unwrap(),
            )
            .await
            .unwrap();
        if mode == "after" {
            transaction.commit(&lease).await.unwrap();
        }
        fs::write(env::var("TYPE_BRIDGE_KILL_GROUP_READY").unwrap(), "ready").unwrap();
        std::future::pending::<()>().await;
        unreachable!();
    }

    for (mode, count) in [("after", 1), ("after", 2), ("before", 1)] {
        let (managed, journal) = databases().await;
        let context = context();
        let genesis = declared_facts(vec![]);
        let first_target = declared_facts(vec![type_fact("person")]);
        let first = manifest_with_derived_assertions(
            "0001_first",
            vec![],
            &genesis,
            &first_target,
            &context,
        );
        let directory = TempDirectory::new();
        write_manifest(directory.path(), &first);
        if count == 2 {
            let target = declared_facts(vec![type_fact("person"), type_fact("company")]);
            write_manifest(
                directory.path(),
                &manifest_with_derived_assertions(
                    "0002_second",
                    vec![first.id().clone()],
                    &first_target,
                    &target,
                    &context,
                ),
            );
        }
        let ready = directory.path().join("child-ready");
        let child_log = fs::File::create(directory.path().join("child.log")).unwrap();
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "killed_schema_group_resumes_before_or_after_commit",
                "--ignored",
                "--nocapture",
            ])
            .env("TYPE_BRIDGE_KILL_GROUP_CHILD", mode)
            .env("TYPE_BRIDGE_KILL_GROUP_DATABASE", managed.database_name())
            .env("TYPE_BRIDGE_KILL_GROUP_DIRECTORY", directory.path())
            .env("TYPE_BRIDGE_KILL_GROUP_READY", &ready)
            .stdout(Stdio::from(child_log.try_clone().unwrap()))
            .stderr(Stdio::from(child_log))
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(90);
        while !ready.exists() && Instant::now() < deadline && child.try_wait().unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let reached_boundary = ready.exists();
        let _ = child.kill();
        let status = child.wait().unwrap();
        let runner = TypeDbMigrationRunner::new(
            Arc::clone(&managed),
            Arc::clone(&journal),
            genesis,
            context.clone(),
            SchemaLoweringBinding::for_context(&context).unwrap(),
            MigrationSafetyPolicy::default_policy(),
        );
        let resumed = runner
            .apply(
                directory.path(),
                &MigrationApplyTarget::DefaultHead,
                &LeaseHolderId::new("resume-killed-schema").unwrap(),
                &[],
            )
            .await;
        let verified = runner.verify(directory.path(), None).await;
        journal.delete_database().await.unwrap();
        managed.delete_database().await.unwrap();
        assert!(
            reached_boundary,
            "child did not reach {mode}: {}",
            fs::read_to_string(directory.path().join("child.log")).unwrap()
        );
        assert_eq!(status.signal(), Some(9), "real SIGKILL");
        assert!(
            matches!(
                resumed,
                Ok(MigrationDirectoryApplyOutcome::Executed(
                    MigrationExecutionOutcome::Applied { .. }
                ))
            ),
            "{mode}/{count}: {resumed:?}"
        );
        assert!(verified.unwrap().is_clean(), "resumed history is coherent");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB database pair"]
async fn data_only_arm_frontier_then_ordinary_target() {
    merge_smoke::refuse_duplicate(
        merge_smoke::Applied::CompanyAfterJoinRollback,
        &["0002_team"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB database pair"]
async fn explicit_pair_from_one_input() {
    merge_smoke::refuse_duplicate(merge_smoke::Applied::Empty, &["0002_team", "0003_x"]).await;
    for basis in [
        merge_smoke::Applied::Team,
        merge_smoke::Applied::TeamBeforeImport,
    ] {
        merge_smoke::refuse_duplicate(basis, &["0002_company", "0003_x"]).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated TypeDB database pair"]
async fn explicit_two_joins() {
    merge_smoke::refuse_duplicate(merge_smoke::Applied::Empty, &["0003_x", "0003_y"]).await;
}
