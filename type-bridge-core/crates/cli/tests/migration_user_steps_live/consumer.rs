use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use type_bridge::step::RowStage;
use type_bridge::{
    Database, MigrationCatalog, MigrationPlan, MigrationPreview, MigrationTransaction,
};
use type_bridge_generated_schema::{AppSchema, Person, SCHEMA, open_migration_catalog};
static CANCEL: Mutex<Option<type_bridge::MigrationCancellation>> = Mutex::new(None);
static FAIL: AtomicBool = AtomicBool::new(true);
static REFUSE_WRITE: AtomicBool = AtomicBool::new(false);
static ESCAPED: Mutex<Option<MigrationTransaction<AppSchema>>> = Mutex::new(None);
async fn derive(tx: MigrationTransaction<AppSchema>) -> type_bridge::Result<()> {
    let people: Vec<Person> = tx.read(Person::all()).await?;
    assert_eq!(people.len(), 2);
    assert_eq!(tx.read(Person::all().count()).await?, 2);
    let refused = tx
        .write(Person::insert_many([Person::insert("bulk")]))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "plan_batch_requires_staging");
    assert!(tx.read(Person::get("bulk")).await?.is_empty());
    for person in people {
        let ssn = person.ssn().value();
        let gender = if ssn.as_bytes().last().unwrap() % 2 == 0 {
            "female"
        } else {
            "male"
        };
        let updated = tx
            .write(Person::get(ssn.as_str()).set(Person::GENDER, gender).one())
            .await?;
        assert_eq!(updated.iid(), person.iid());
        assert_eq!(updated.gender().unwrap().value(), gender);
    }
    if REFUSE_WRITE.load(Ordering::SeqCst) {
        // Both people match. The failed one-row proof must abort this callback.
        tx.write(Person::all().set(Person::GENDER, "other").one())
            .await?;
    }
    if FAIL.load(Ordering::SeqCst) {
        return Err(type_bridge::Error::remote(
            "user_step_failed",
            "private failure detail",
            None,
        ));
    }
    let cancellation = CANCEL.lock().unwrap().clone();
    if let Some(cancellation) = cancellation {
        cancellation.cancel();
        std::future::pending::<()>().await;
    }
    let answer = tx
        .execute_query("match $p isa person; fetch {\"ssn\":$p.ssn, \"gender\":$p.gender};")
        .await
        .unwrap();
    assert_eq!(answer["answers"].as_array().unwrap().len(), 2);
    *ESCAPED.lock().unwrap() = Some(tx);
    Ok(())
}
async fn reverse(tx: MigrationTransaction<AppSchema>) -> type_bridge::Result<()> {
    tx.execute_query("match $p isa person, has gender $g; delete has $g of $p;")
        .await
        .unwrap();
    Ok(())
}
async fn assert_state(db: &type_bridge::Database<AppSchema>, applied: bool) {
    let people = db.read(Person::all().sort(Person::SSN)).await.unwrap();
    let genders: Vec<_> = people
        .iter()
        .map(|p| p.gender().map(|g| g.value().as_str()))
        .collect();
    assert_eq!(
        genders,
        if applied {
            [Some("male"), Some("female")]
        } else {
            [None, None]
        }
    );
    let markers = db.execute_query(
        r#"match $m isa typebridge-internal-data-step, has typebridge-internal-data-step-id "derive-gender"; fetch {"step": $m.typebridge-internal-data-step-id};"#,
        type_bridge::raw::TransactionKind::Read,
    ).await.unwrap();
    assert_eq!(
        markers["answers"].as_array().unwrap().len(),
        usize::from(applied)
    );
}

fn authorize(p: MigrationPreview<AppSchema>, approve: bool) -> MigrationPlan<AppSchema> {
    let mut b = p.approval_builder();
    if approve {
        b.approve(0).unwrap();
    }
    p.authorize(&b.finish().unwrap()).unwrap()
}
async fn seeded_database(c: &MigrationCatalog<AppSchema>, suffix: &str) -> Database<AppSchema> {
    let database = std::env::var("TYPE_BRIDGE_CALLBACK_DATABASE").unwrap();
    let db = type_bridge::Database::connect(
        type_bridge::ConnectionOptions::new(
            std::env::var("TYPEDB_ADDRESS").unwrap(),
            format!("{database}{suffix}"),
        )
        .credentials(
            std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".into()),
            std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".into()),
        )
        .http_port(std::env::var("TYPEDB_HTTP_PORT").unwrap().parse().unwrap()),
    )
    .await
    .unwrap()
    .with_schema(SCHEMA)
    .unwrap();
    db.create_database().await.unwrap();
    let first = c.entry(0).unwrap().id().clone();
    authorize(c.preview_apply([], Some(vec![first])).unwrap(), false)
        .execute(&db, "rust-initial")
        .await
        .unwrap();
    db.execute_query(
        "insert $p isa person, has ssn \"1231\"; $q isa person, has ssn \"1232\";",
        type_bridge::raw::TransactionKind::Write,
    )
    .await
    .unwrap();
    db
}

#[tokio::test]
async fn generated_step_plans_share_the_callback_transaction() {
    let mut c = open_migration_catalog().unwrap();
    let db = seeded_database(&c, "").await;
    let first = c.entry(0).unwrap().id().clone();
    let second = c.entry(1).unwrap().id().clone();
    c.register_with_reverse("derive-gender", derive, reverse)
        .unwrap();
    let p = authorize(
        c.preview_apply([first.clone()], Some(vec![second.clone()]))
            .unwrap(),
        true,
    );
    let error = p.execute(&db, "rust-error").await.unwrap_err();
    assert!(error.to_string().contains("migration_user_step_failed"));
    assert!(error.to_string().contains("private failure detail"));
    assert_state(&db, false).await;
    FAIL.store(false, Ordering::SeqCst);
    REFUSE_WRITE.store(true, Ordering::SeqCst);
    let refused = p.execute(&db, "rust-refused").await.unwrap_err();
    assert_eq!(refused.code(), "migration_user_step_failed", "{refused:?}");
    assert!(
        format!("{refused:?}").contains("query_model_exactly_one"),
        "{refused:?}"
    );
    assert_state(&db, false).await;
    REFUSE_WRITE.store(false, Ordering::SeqCst);

    let limited = db.with_limits(type_bridge::QueryExecutionResourceLimits {
        items: 1,
        ..Default::default()
    });
    let error = p.execute(&limited, "rust-limited").await.unwrap_err();
    assert_eq!(error.code(), "migration_user_step_failed", "{error:?}");
    assert!(
        error.to_string().contains("processed_item_limit"),
        "{error}"
    );
    assert_state(&db, false).await;

    let cancellation = type_bridge::MigrationCancellation::default();
    *CANCEL.lock().unwrap() = Some(cancellation.clone());
    let control =
        type_bridge::MigrationExecutionControl::new(cancellation, None, Default::default());
    let error = p
        .execute_controlled(&db, "rust-cancel", &control)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("migration_execution_cancelled"));
    *CANCEL.lock().unwrap() = None;
    assert_state(&db, false).await;
    p.execute(&db, "rust-data").await.unwrap();
    assert_state(&db, true).await;
    let tx = ESCAPED.lock().unwrap().take().unwrap();
    assert_eq!(
        tx.execute_query("match $p isa person; fetch {\"ssn\":$p.ssn};")
            .await
            .unwrap_err()
            .code(),
        "raw_transaction_closed"
    );
    assert_eq!(
        tx.read(Person::all()).await.unwrap_err().code(),
        "transaction_state_invalid"
    );
    assert_eq!(
        tx.write(Person::all().delete()).await.unwrap_err().code(),
        "transaction_state_invalid"
    );
    authorize(
        c.preview_rollback([first.clone(), second.clone()], [second.clone()])
            .unwrap(),
        true,
    )
    .execute(&db, "rust-reverse")
    .await
    .unwrap();
    assert_state(&db, false).await;
    authorize(c.preview_apply([first], Some(vec![second])).unwrap(), true)
        .execute(&db, "rust-reapply")
        .await
        .unwrap();
    assert_state(&db, true).await;
}

fn assert_same_cause(error: &type_bridge::Error, first: &type_bridge::Error) {
    assert_eq!(error.code(), first.code());
    assert_eq!(error.message(), first.message());
    assert_eq!(error.path(), first.path());
    assert_eq!(error.details(), first.details());
    assert_eq!(error.failure(), first.failure());
    assert_eq!(error.commit_failure(), first.commit_failure());
    assert_eq!(error.retry_safe(), first.retry_safe());
}

#[tokio::test]
async fn caught_write_reports_the_first_cause() {
    for (suffix, code) in [
        ("_proof", "query_model_exactly_one"),
        ("_provider", "provider_operation_failed"),
    ] {
        let mut c = open_migration_catalog().unwrap();
        let db = seeded_database(&c, suffix).await;
        let observed = Arc::new(Mutex::new(None));
        let caught = Arc::clone(&observed);
        c.register("derive-gender", move |tx| {
            let caught = Arc::clone(&caught);
            async move {
                tx.write(Person::get("1231").set(Person::GENDER, "male").one())
                    .await?;
                let refused = if suffix == "_proof" {
                    tx.write(Person::all().set(Person::GENDER, "other").one())
                        .await
                        .unwrap_err()
                } else {
                    tx.write(Person::insert("1231")).await.unwrap_err()
                };
                assert_eq!(refused.code(), code);
                assert_same_cause(&tx.read(Person::all()).await.unwrap_err(), &refused);
                assert_same_cause(
                    &tx.write(Person::all().delete()).await.unwrap_err(),
                    &refused,
                );
                assert_same_cause(
                    &tx.execute_query("match $p isa person; reduce $n = count;")
                        .await
                        .unwrap_err(),
                    &refused,
                );
                *caught.lock().unwrap() = Some(refused);
                Ok(())
            }
        })
        .unwrap();
        let first = c.entry(0).unwrap().id().clone();
        let second = c.entry(1).unwrap().id().clone();
        let plan = authorize(c.preview_apply([first], Some(vec![second])).unwrap(), true);
        let outcome = plan.execute(&db, "rust-swallowed").await;
        assert_state(&db, false).await;
        db.delete_database().await.unwrap();
        let error = outcome.unwrap_err();
        assert_same_cause(&error, observed.lock().unwrap().as_ref().unwrap());
        assert_eq!(error.code(), code, "{error:?}");
        assert!(!error.to_string().contains("1231"));
    }
}
