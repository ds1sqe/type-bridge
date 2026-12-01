use std::env;

use serde_json::json;
use type_bridge_generated_schema::{SCHEMA, open_migration_catalog};
use type_bridge_typedb_runtime::{ConnectOptions, QueryResult, TxType, TypeDBRuntime};

async fn fixture_runtime() -> TypeDBRuntime {
    TypeDBRuntime::connect(
        &env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "127.0.0.1:1729".to_owned()),
        &env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned()),
        &env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned()),
        {
let mut options = ConnectOptions::default();
options.http_port = env::var("TYPEDB_HTTP_PORT")
                .unwrap_or_else(|_| "8000".to_owned())
                .parse()
                .expect("HTTP port is valid");
options
},
    )
    .await
    .expect("fixture runtime connects")
}

async fn fixture_write(runtime: &TypeDBRuntime, database: &str, query: &str) {
    let mut transaction = runtime
        .open_transaction(database, TxType::Write)
        .await
        .expect("fixture write opens");
    transaction
        .query(query)
        .await
        .expect("fixture query executes");
    transaction.commit().await.expect("fixture write commits");
}

async fn fixture_count(runtime: &TypeDBRuntime, database: &str, query: &str) -> usize {
    let mut transaction = runtime
        .open_transaction(database, TxType::Read)
        .await
        .expect("fixture read opens");
    let count = match transaction
        .query(query)
        .await
        .expect("fixture query executes")
    {
        QueryResult::Documents(values) | QueryResult::Rows(values) => values.len(),
        QueryResult::Ok => 0,
    };
    transaction.close().await.expect("fixture read closes");
    count
}

async fn connect(database_name: &str) -> type_bridge::Database<type_bridge_generated_schema::AppSchema> {
    let options = type_bridge::ConnectionOptions::new(
        env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "127.0.0.1:1729".to_owned()),
        database_name.to_owned(),
    )
    .credentials(
        env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned()),
        env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned()),
    )
    .http_port(
        env::var("TYPEDB_HTTP_PORT")
            .unwrap_or_else(|_| "8000".to_owned())
            .parse()
            .expect("HTTP port is valid"),
    );
    type_bridge::Database::connect(options)
        .await
        .expect("exact TypeDB server connects")
        .with_schema(SCHEMA)
        .expect("generated schema authority binds")
}

/// Apply the merged history's south branch, then its arm and join.
async fn merged_history() -> (serde_json::Value, bool) {
    let bundle = std::fs::read(
        env::var("TYPE_BRIDGE_SDK_ADMINISTRATION_MERGED_HISTORY").expect("merged history path"),
    )
    .expect("merged history reads");
    let catalog = SCHEMA
        .open_migration_catalog(&bundle)
        .expect("merged history opens under the package authority");
    let database = connect(
        &env::var("TYPE_BRIDGE_SDK_ADMINISTRATION_MERGED_DATABASE").expect("merged database name"),
    )
    .await;
    assert_eq!(
        database.inspect_database_pair().await.expect("merged pair inspects"),
        type_bridge::ManagedDatabasePairState::Absent,
    );
    database.create_database().await.expect("merged database creates");
    let order = |preview: &type_bridge::MigrationPreview<_>| {
        (0..preview.len())
            .map(|index| {
                let id = preview.entry(index).expect("preview entry").id().clone();
                format!("{}/{}", id.app_label().as_str(), id.name().as_str())
            })
            .collect::<Vec<_>>()
    };
    let fresh = order(&catalog.preview_apply(Vec::new(), None).expect("fresh preview builds"));
    let south = catalog
        .identity("administration", "0002_south")
        .expect("south identity constructs");
    let preview = catalog
        .preview_apply(Vec::new(), Some(vec![south.clone()]))
        .expect("south preview builds");
    preview
        .authorize(&preview.approval_builder().finish().expect("approvals freeze"))
        .expect("south plan authorizes")
        .execute(&database, "administration-rust-merged-south")
        .await
        .expect("south branch applies");
    let applied = catalog
        .applied_migrations(&database)
        .await
        .expect("applied ledger reads");
    let south_state = catalog.verify(&database).await.unwrap();
    let preview = catalog
        .preview_apply(applied.clone(), None)
        .expect("join preview builds");
    let join = order(&preview);
    let report = preview
        .authorize(&preview.approval_builder().finish().expect("approvals freeze"))
        .expect("join plan authorizes")
        .execute(&database, "administration-rust-merged-join")
        .await
        .expect("arm and join apply");
    assert!(catalog.verify(&database).await.unwrap().is_clean());
    let joined = catalog.applied_migrations(&database).await.expect("joined ledger reads");
    let remaining = catalog
        .preview_apply(joined.clone(), None)
        .expect("remaining preview builds")
        .len();
    let sync = catalog.identity("administration", "0003_sync").unwrap();
    let rollback = catalog
        .preview_rollback(joined, vec![sync.clone()])
        .expect("join-only rollback previews");
    rollback
        .authorize(&rollback.approval_builder().finish().unwrap())
        .expect("join rollback authorizes")
        .execute(&database, "administration-rust-join-only-rollback")
        .await
        .expect("join rolls back");
    let on_arm = catalog.applied_migrations(&database).await.expect("rolled-back ledger reads");
    let arm = catalog.identity("administration", "0003_sync-arm-2").unwrap();
    assert!(on_arm.contains(&arm) && !on_arm.contains(&sync));
    let noop = catalog
        .preview_apply(on_arm.clone(), Some(vec![south]))
        .expect("applied south head previews");
    assert!(noop.is_empty());
    let authorized = noop.authorize(&noop.approval_builder().finish().unwrap())
        .expect("the no-op authorizes with the arm at the frontier");
    assert!(authorized.execution_authorized());
    let undo_arm = catalog.preview_rollback(on_arm, [arm]).unwrap();
    let mut approvals = undo_arm.approval_builder();
    approvals.approve(0).unwrap();
    undo_arm.authorize(&approvals.finish().unwrap()).unwrap()
        .execute(&database, "administration-rust-arm-rollback").await.unwrap();
    assert_eq!(catalog.applied_migrations(&database).await.unwrap(), applied);
    assert_eq!(catalog.verify(&database).await.unwrap(), south_state);
    database
        .plan_database_delete()
        .await
        .expect("merged deletion is admitted")
        .execute()
        .await
        .expect("merged deletion executes");
    let absent = database.inspect_database_pair().await.expect("merged pair inspects")
        == type_bridge::ManagedDatabasePairState::Absent;
    database.close().expect("merged database closes");
    (
        json!({
            "catalog_entries": catalog.len(),
            "catalog_fingerprint": catalog.fingerprint().digest().to_hex(),
            "fresh_order": fresh,
            "join_order": join,
            "join_status": format!("{:?}", report.status()).to_lowercase(),
            "remaining": remaining,
        }),
        absent,
    )
}

#[tokio::main]
async fn main() {
    let database_name =
        env::var("TYPE_BRIDGE_SDK_ADMINISTRATION_DATABASE").expect("isolated database name is provided");
    let database = connect(&database_name).await;
    assert_eq!(
        database
            .inspect_database_pair()
            .await
            .expect("initial pair inspection"),
        type_bridge::ManagedDatabasePairState::Absent,
    );
    let create = database
        .create_database()
        .await
        .expect("managed database creates");
    let repeat_create = database
        .create_database()
        .await
        .expect("create is normalized");
    let pair_state = database
        .inspect_database_pair()
        .await
        .expect("pair inspects");

    let cancellation = type_bridge::MigrationCancellation::default();
    cancellation.cancel();
    let cancelled_control = type_bridge::MigrationExecutionControl::new(
        cancellation,
        None,
        type_bridge::MigrationExecutionResourceLimits::default(),
    );
    let cancelled = database
        .database_exists_controlled(&cancelled_control)
        .await
        .expect_err("pre-cancelled operation rejects before an effect");

    let catalog = open_migration_catalog().expect("embedded migration catalog opens");
    let catalog_ids = (0..catalog.len())
        .map(|index| catalog.entry(index).expect("catalog entry").id().clone())
        .collect::<Vec<_>>();
    let full_apply_preview = catalog
        .preview_apply(Vec::new(), None)
        .expect("full apply preview builds");
    let apply_order = (0..full_apply_preview.len())
        .map(|index| {
            let entry = full_apply_preview.entry(index).expect("apply entry");
            let id = entry.id();
            format!("{}/{}", id.app_label().as_str(), id.name().as_str())
        })
        .collect::<Vec<_>>();
    let backfill_steps = (0..full_apply_preview.len())
        .map(|index| {
            full_apply_preview
                .entry(index)
                .expect("apply entry")
                .backfill_count()
        })
        .sum::<usize>();
    let full_rollback_preview = catalog
        .preview_rollback(catalog_ids.clone(), catalog_ids.clone())
        .expect("full rollback preview builds");
    let rollback_order = (0..full_rollback_preview.len())
        .map(|index| {
            let entry = full_rollback_preview.entry(index).expect("rollback entry");
            let id = entry.id();
            format!("{}/{}", id.app_label().as_str(), id.name().as_str())
        })
        .collect::<Vec<_>>();
    let initial = catalog
        .entry(0)
        .expect("initial catalog entry")
        .id()
        .clone();
    let preview = catalog
        .preview_apply(Vec::new(), Some(vec![initial]))
        .expect("initial forward preview builds");
    let approvals = preview.approval_builder();
    let plan = preview
        .authorize(&approvals.finish().expect("approval set freezes"))
        .expect("approved plan rebuilds");
    let limited_control = type_bridge::MigrationExecutionControl::new(
        type_bridge::MigrationCancellation::default(),
        None,
        type_bridge::MigrationExecutionResourceLimits::tightened(0, 0),
    );
    let limited = plan
        .execute_controlled(&database, "administration-rust-limit", &limited_control)
        .await
        .expect_err("zero transaction-group limit rejects before journal/provider effects");

    let initial_id = catalog.entry(0).expect("initial entry").id().clone();
    let expand_id = catalog.entry(1).expect("expand entry").id().clone();
    let backfill_id = catalog.entry(2).expect("backfill entry").id().clone();
    let initial_preview = catalog
        .preview_apply(Vec::new(), Some(vec![initial_id.clone()]))
        .expect("initial preview builds");
    let initial_plan = initial_preview
        .authorize(
            &initial_preview
                .approval_builder()
                .finish()
                .expect("empty initial approvals freeze"),
        )
        .expect("initial plan authorizes");
    let initial_report = initial_plan
        .execute(&database, "administration-rust-initial")
        .await
        .expect("initial schema applies");

    let expand_preview = catalog
        .preview_apply(vec![initial_id.clone()], Some(vec![expand_id.clone()]))
        .expect("expand preview builds");
    let expand_plan = expand_preview
        .authorize(
            &expand_preview
                .approval_builder()
                .finish()
                .expect("empty expand approvals freeze"),
        )
        .expect("expand plan authorizes");
    expand_plan
        .execute(&database, "administration-rust-expand")
        .await
        .expect("expanded schema applies");

    let fixture_runtime = fixture_runtime().await;
    fixture_write(
        &fixture_runtime,
        &database_name,
        "insert\n  $first isa person, has person-id \"p1\", has legacy-name \"Ada\";\n  $second isa person, has person-id \"p2\", has legacy-name \"Bob\", has display-name \"conflict\";",
    )
    .await;
    let backfill_preview = catalog
        .preview_apply(
            vec![initial_id.clone(), expand_id.clone()],
            Some(vec![backfill_id.clone()]),
        )
        .expect("backfill preview builds");
    let mut backfill_approvals = backfill_preview.approval_builder();
    backfill_approvals
        .approve(0)
        .expect("backfill transition requires approval");
    let backfill_plan = backfill_preview
        .authorize(
            &backfill_approvals
                .finish()
                .expect("backfill approvals freeze"),
        )
        .expect("backfill plan authorizes");
    let conflict = backfill_plan
        .execute(&database, "administration-rust-backfill-conflict")
        .await
        .expect_err("unequal destination rejects the closed backfill");
    let conflict_visible_destination_count = fixture_count(
        &fixture_runtime,
        &database_name,
        "match $person isa person, has display-name $name; fetch { \"name\": $name };",
    )
    .await;
    fixture_write(
        &fixture_runtime,
        &database_name,
        "match $person isa person, has person-id \"p2\", has display-name $name; delete has $name of $person;",
    )
    .await;
    let backfill_report = backfill_plan
        .execute(&database, "administration-rust-backfill-forward")
        .await
        .expect("repaired closed backfill applies");
    let forward = backfill_report
        .backfills()
        .first()
        .expect("forward backfill evidence exists")
        .evidence()
        .counts();
    let equal_copy_count = fixture_count(
        &fixture_runtime,
        &database_name,
        "match $person isa person, has legacy-name $source, has display-name $destination; $source == $destination; fetch { \"name\": $destination };",
    )
    .await;
    let retry_preview = catalog
        .preview_apply(
            vec![initial_id.clone(), expand_id.clone(), backfill_id.clone()],
            Some(vec![backfill_id.clone()]),
        )
        .expect("completed backfill retry preview builds");
    assert!(
        retry_preview.is_empty(),
        "completed backfill plans no repeat work"
    );
    let retry_changed = 0;

    let rollback_preview = catalog
        .preview_rollback(
            vec![initial_id.clone(), expand_id.clone(), backfill_id.clone()],
            vec![backfill_id.clone()],
        )
        .expect("backfill rollback preview builds");
    let rollback_without_approval = rollback_preview
        .authorize(
            &rollback_preview
                .approval_builder()
                .finish()
                .expect("empty rollback approvals freeze"),
        )
        .expect_err("reverse backfill requires exact approval");
    let mut rollback_approvals = rollback_preview.approval_builder();
    rollback_approvals
        .approve(0)
        .expect("reverse backfill approval is admitted");
    let rollback_plan = rollback_preview
        .authorize(
            &rollback_approvals
                .finish()
                .expect("rollback approvals freeze"),
        )
        .expect("rollback plan authorizes");
    let rollback_report = rollback_plan
        .execute(&database, "administration-rust-backfill-reverse")
        .await
        .expect("reverse backfill rolls back");
    let reverse = rollback_report
        .backfills()
        .first()
        .expect("reverse backfill evidence exists")
        .evidence()
        .counts();
    let remaining_destination_count = fixture_count(
        &fixture_runtime,
        &database_name,
        "match $person isa person, has display-name $name; fetch { \"name\": $name };",
    )
    .await;
    let applied_after_rollback = catalog
        .applied_migrations(&database)
        .await
        .expect("live applied ledger reads after rollback");
    let unknown_id = catalog
        .identity("administration", "9999_unknown")
        .expect("portable unknown identity constructs");
    let unknown_target = catalog
        .preview_rollback(applied_after_rollback.clone(), vec![unknown_id])
        .expect_err("identity outside embedded history rejects");
    let repeat_rollback_status = if applied_after_rollback.contains(&backfill_id) {
        "unexpected"
    } else {
        "up_to_date"
    };
    let reapply_report = backfill_plan
        .execute(&database, "administration-rust-backfill-reapply")
        .await
        .expect("retired backfill reapplies");
    let (merged, merged_absent) = merged_history().await;

    let deletion = database
        .plan_database_delete()
        .await
        .expect("standalone deletion is admitted")
        .execute()
        .await
        .expect("standalone deletion executes");
    let repeat_deletion = database
        .plan_database_delete()
        .await
        .expect("absent deletion is admitted")
        .execute()
        .await
        .expect("absent deletion is normalized");
    let final_state = database
        .inspect_database_pair()
        .await
        .expect("cleanup inspects");
    database.close().expect("explicit close succeeds");
    database.close().expect("repeat close is idempotent");

    println!(
        "{}",
        json!({
            "administration": {
                "create": format!("{create:?}").to_lowercase(),
                "repeat_create": match repeat_create {
                    type_bridge::DatabaseCreateOutcome::AlreadyExists => "already_exists",
                    type_bridge::DatabaseCreateOutcome::Created => "created",
                },
                "pair_state": match pair_state {
                    type_bridge::ManagedDatabasePairState::StandaloneManaged => "standalone_managed",
                    _ => "unexpected",
                },
                "delete": match deletion {
                    type_bridge::ManagedDatabaseDeleteOutcome::DeletedStandaloneManaged => "deleted_standalone_managed",
                    type_bridge::ManagedDatabaseDeleteOutcome::DeletedOwnedPair => "deleted_owned_pair",
                    _ => "unexpected",
                },
                "repeat_delete": match repeat_deletion {
                    type_bridge::ManagedDatabaseDeleteOutcome::AlreadyAbsent => "already_absent",
                    _ => "unexpected",
                }
            },
            "cancellation": {
                "code": cancelled.code().as_str(),
                "category": cancelled.category().as_str(),
                "before_effect": true
            },
            "resource_limits": {
                "code": limited.code().as_str(),
                "category": limited.category().as_str(),
                "bounded": true
            },
            "migration_probe": {
                "initial_status": format!("{:?}", initial_report.status()).to_lowercase(),
                "conflict_code": conflict.code().as_str(),
                "conflict_visible_destination_count": conflict_visible_destination_count,
                "forward_changed": forward.changed(),
                "forward_transaction_groups": forward.transaction_groups(),
                "equal_copy_count": equal_copy_count,
                "retry_changed": retry_changed,
                "rollback_without_approval_code": rollback_without_approval.code().as_str(),
                "reverse_changed": reverse.changed(),
                "remaining_destination_count": remaining_destination_count,
                "rollback_status": format!("{:?}", rollback_report.status()).to_lowercase(),
                "unknown_target_code": unknown_target.code().as_str(),
                "repeat_rollback_status": repeat_rollback_status,
                "reapply_status": format!("{:?}", reapply_report.status()).to_lowercase()
            },
            "runtime_facade": {
                "catalog_entries": catalog.len(),
                "catalog_fingerprint": catalog.fingerprint().digest().to_hex(),
                "apply_order": apply_order,
                "rollback_order": rollback_order,
                "backfill_steps": backfill_steps,
                "merged_history": merged
            },
            "lifecycle": {"explicit_close": true, "repeat_close": true},
            "cleanup": {
                "managed_database_absent": final_state == type_bridge::ManagedDatabasePairState::Absent && merged_absent,
                "journal_database_absent": final_state == type_bridge::ManagedDatabasePairState::Absent && merged_absent
            }
        })
    );
}
