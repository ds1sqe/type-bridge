use super::*;
use crate::plan_builder::steps::tests::{
    delete_people, people, person_pairs, read_count, stage_count,
};
use crate::plan_builder::steps::*;

#[test]
fn step_debug_listener_is_scoped_to_its_database() {
    unsafe extern "C" fn record(view: TypeBridgeByteView, context: *mut std::ffi::c_void) {
        // SAFETY: the test retains this vector and the callback receives live bytes.
        let records = unsafe { &*(context.cast::<std::sync::Mutex<Vec<serde_json::Value>>>()) };
        let bytes = unsafe { std::slice::from_raw_parts(view.data, view.length) };
        records
            .lock()
            .unwrap()
            .push(serde_json::from_slice(bytes).unwrap());
    }
    let records = std::sync::Mutex::new(Vec::<serde_json::Value>::new());
    let a = fixture(vec![rows(0)], COMMIT_SUCCESS);
    let b = fixture(vec![rows(0)], COMMIT_SUCCESS);
    // SAFETY: listener context lives until cleared below; handles are exclusive.
    assert_eq!(
        unsafe {
            crate::runtime::type_bridge_debug_listener_set(
                &*a.database,
                Some(record),
                (&records as *const _ as *mut std::sync::Mutex<Vec<serde_json::Value>>).cast(),
            )
        },
        TypeBridgeStatus::Ok
    );
    let mut plan = people(&a.package);
    let mut transaction = open(&b, TYPE_BRIDGE_TRANSACTION_READ);
    let mut pending = stage_count(transaction, &mut plan);
    assert_eq!(commit(transaction).0, TypeBridgeStatus::Ok);
    assert!(records.lock().unwrap().is_empty());
    // SAFETY: these owned handles are no longer in use.
    unsafe {
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut transaction);
    }
    transaction = open(&a, TYPE_BRIDGE_TRANSACTION_READ);
    pending = stage_count(transaction, &mut plan);
    assert_eq!(commit(transaction).0, TypeBridgeStatus::Ok);
    {
        let events = records.lock().unwrap();
        assert!(
            events
                .iter()
                .any(|record| record["name"] == "type_bridge.plan.commit"),
            "{events:?}"
        );
    }
    // A running transaction can retain a dispatch after the callback is cleared.
    let retained = unsafe { &*transaction }.owner.debug_dispatch().unwrap();
    // SAFETY: clear the callback before its context is released and close owned handles.
    unsafe {
        crate::runtime::type_bridge_debug_listener_set(&*a.database, None, ptr::null_mut());
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut transaction);
    }
    let count = records.lock().unwrap().len();
    tracing::dispatcher::with_default(&retained, || {
        tracing::debug!(target: "type_bridge.plan", "late event");
    });
    assert_eq!(records.lock().unwrap().len(), count);
    // Closing the database also ends the callback context's lifetime.
    let mut database = Box::into_raw(a.database);
    // SAFETY: the database is owned and the records remain live through close.
    assert_eq!(
        unsafe {
            crate::runtime::type_bridge_debug_listener_set(
                database,
                Some(record),
                (&records as *const _ as *mut std::sync::Mutex<Vec<serde_json::Value>>).cast(),
            )
        },
        TypeBridgeStatus::Ok
    );
    assert_eq!(close_database(&mut database), TypeBridgeStatus::Ok);
    assert!(database.is_null());
    tracing::dispatcher::with_default(&retained, || {
        tracing::debug!(target: "type_bridge.plan", "late event after close");
    });
    assert_eq!(records.lock().unwrap().len(), count);
}
#[test]
fn step_a_count_of_every_pair_of_people_warns_the_listener_with_its_code() {
    unsafe extern "C" fn record(view: TypeBridgeByteView, context: *mut std::ffi::c_void) {
        // SAFETY: the test retains this vector and the callback receives live bytes.
        let records = unsafe { &*(context.cast::<Mutex<Vec<serde_json::Value>>>()) };
        let bytes = unsafe { std::slice::from_raw_parts(view.data, view.length) };
        records
            .lock()
            .unwrap()
            .push(serde_json::from_slice(bytes).unwrap());
    }
    let records = Mutex::new(Vec::<serde_json::Value>::new());
    let shop = fixture(vec![], COMMIT_SUCCESS);
    let mut plan = person_pairs(&shop.package);
    // SAFETY: the listener context lives until it is cleared below.
    assert_eq!(
        unsafe {
            crate::runtime::type_bridge_debug_listener_set(
                &*shop.database,
                Some(record),
                (&records as *const _ as *mut Mutex<Vec<serde_json::Value>>).cast(),
            )
        },
        TypeBridgeStatus::Ok
    );
    let mut transaction = open(&shop, TYPE_BRIDGE_TRANSACTION_READ);
    let mut pending = stage_count(transaction, &mut plan);
    let lints: Vec<_> = records
        .lock()
        .unwrap()
        .iter()
        .filter(|record| record["name"] == "type_bridge.plan.lint")
        .map(|record| (record["level"].clone(), record["fields"]["code"].clone()))
        .collect();
    assert_eq!(
        lints,
        [(
            serde_json::json!("WARN"),
            serde_json::json!("lint_disconnected")
        )]
    );
    // SAFETY: clear the callback before its context is released; close owned handles.
    unsafe {
        crate::runtime::type_bridge_debug_listener_set(&*shop.database, None, ptr::null_mut());
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut transaction);
    }
}
#[test]
fn step_transaction_kinds_and_staging_refusals() {
    let fixture = fixture(vec![], COMMIT_SUCCESS);
    let mut transaction = ptr::dangling_mut();
    let mut diagnostics = ptr::dangling_mut();
    for kind in [0, 3, u32::MAX] {
        assert_eq!(
            unsafe {
                type_bridge_database_transaction(
                    &*fixture.database,
                    kind,
                    &mut transaction,
                    &mut diagnostics,
                )
            },
            TypeBridgeStatus::InvalidArgument
        );
        assert!(transaction.is_null() && diagnostics.is_null());
    }
    assert_eq!(
        unsafe {
            type_bridge_database_transaction(
                ptr::null(),
                TYPE_BRIDGE_TRANSACTION_READ,
                &mut transaction,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::InvalidArgument
    );

    let mut plan = delete_people(&fixture.package);
    let mut read_only = open(&fixture, TYPE_BRIDGE_TRANSACTION_READ);
    let mut pending = ptr::dangling_mut();
    let status = unsafe {
        type_bridge_staged_transaction_stage_step(
            read_only,
            &mut *plan.0,
            &plan.1,
            1,
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            &mut pending,
            &mut diagnostics,
        )
    };
    assert_eq!(status, TypeBridgeStatus::InvalidArgument);
    assert!(pending.is_null());
    assert_eq!(diagnostic(diagnostics).1, "staged_read_only");
    close_diagnostics(&mut diagnostics);
    for (transaction, step) in [
        (read_only, ptr::null()),
        (ptr::null_mut(), &plan.1 as *const _),
    ] {
        assert_eq!(
            unsafe {
                type_bridge_staged_transaction_stage_step(
                    transaction,
                    &mut *plan.0,
                    step,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut pending,
                    &mut diagnostics,
                )
            },
            TypeBridgeStatus::InvalidArgument
        );
        assert!(pending.is_null() && diagnostics.is_null());
    }
    // Rollback discards a write transaction's staged work and keeps it.

    let mut write = open(&fixture, TYPE_BRIDGE_TRANSACTION_WRITE);
    let mut staged = stage_count(write, &mut plan);
    let original = write;
    unsafe {
        type_bridge_staged_transaction_close(&mut read_only);
        assert_eq!(
            type_bridge_staged_transaction_rollback(write),
            TypeBridgeStatus::Ok
        );
    }
    assert!(read_only.is_null());
    assert_eq!(write, original, "rollback keeps the handle");
    // Rollback discarded the staged answer for good.
    assert_eq!(read_count(staged), Err(TypeBridgeStatus::ExecutionFailed));
    unsafe {
        type_bridge_staged_transaction_close(&mut write);
        type_bridge_staged_step_free(&mut staged);
    }
    assert!(write.is_null());
    assert!(fixture.state.opened_transactions().is_empty());
}

#[test]
fn step_lifecycle_is_in_use_until_consumed_and_frees_are_idempotent() {
    let Fixture {
        database,
        state,
        package,
        ..
    } = fixture(vec![rows(1)], COMMIT_SUCCESS);
    let mut database = Box::into_raw(database);
    let mut plan = people(&package);
    let mut transaction = ptr::dangling_mut();
    let mut diagnostics = ptr::dangling_mut();
    assert_eq!(
        unsafe {
            type_bridge_database_transaction(
                database,
                TYPE_BRIDGE_TRANSACTION_READ,
                &mut transaction,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::Ok
    );
    let mut pending = stage_count(transaction, &mut plan);
    let original = database;
    assert_eq!(close_database(&mut database), TypeBridgeStatus::InUse);
    assert_eq!(database, original, "a busy database keeps its owner");

    let (status, diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert!(diagnostics.is_null());
    assert_eq!(state.opened_transactions(), vec![TxType::Read]);
    // The committed handle stays open and keeps the database busy.
    assert_eq!(close_database(&mut database), TypeBridgeStatus::InUse);
    // Nothing staged: commit is a no-op success.
    let (status, diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert!(diagnostics.is_null());
    assert_eq!(state.opened_transactions(), vec![TxType::Read]);
    // Null handles and outputs are rejected; the diagnostics output is cleared.
    let mut diagnostics = ptr::dangling_mut();
    let status =
        unsafe { type_bridge_staged_transaction_commit(ptr::null_mut(), &mut diagnostics) };
    assert_eq!(status, TypeBridgeStatus::InvalidArgument);
    assert!(diagnostics.is_null(), "the diagnostics output is cleared");
    assert_eq!(
        unsafe { type_bridge_staged_transaction_commit(transaction, ptr::null_mut()) },
        TypeBridgeStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { type_bridge_staged_transaction_rollback(transaction) },
        TypeBridgeStatus::Ok
    );
    assert_eq!(
        unsafe { type_bridge_staged_transaction_rollback(ptr::null_mut()) },
        TypeBridgeStatus::InvalidArgument
    );
    // Close is the only release, and it is idempotent.
    unsafe {
        type_bridge_staged_transaction_close(&mut transaction);
        type_bridge_staged_transaction_close(&mut transaction);
        type_bridge_staged_transaction_close(ptr::null_mut());
    }
    assert!(transaction.is_null());
    assert_eq!(close_database(&mut database), TypeBridgeStatus::Ok);
    assert!(database.is_null());
    // The answer and plan outlive the database.
    assert_eq!(read_count(pending), Ok(1));
    unsafe {
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_step_free(&mut pending);
    }
    assert!(pending.is_null());
}

#[test]
fn step_commit_failures_keep_the_handle_and_the_released_detail_set() {
    // An unknown outcome leaves the handle for new work.
    let fixture_unknown = fixture(vec![rows(2)], COMMIT_UNKNOWN);
    let mut plan = delete_people(&fixture_unknown.package);
    let mut transaction = open(&fixture_unknown, TYPE_BRIDGE_TRANSACTION_WRITE);
    let original = transaction;
    let mut pending = stage_count(transaction, &mut plan);
    let (status, mut diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::CommitOutcomeUnknown);
    assert_eq!(diagnostic(diagnostics).1, "commit_outcome_unknown");
    close_diagnostics(&mut diagnostics);
    assert_eq!(read_count(pending), Err(TypeBridgeStatus::ExecutionFailed));
    unsafe { type_bridge_staged_step_free(&mut pending) };
    assert_eq!(fixture_unknown.state.opened_transactions().len(), 1);
    unsafe { type_bridge_staged_transaction_close(&mut transaction) };
    assert!(transaction.is_null() && !original.is_null());

    // A typed commit rejection reaches C with the ABI 1.6 detail set.
    assert!(
        ClassifiedCommitError::Driver {
            certainty: CommitFailureCertainty::DefinitelyAborted,
            message: COMMIT_CONFLICT_MESSAGE.to_owned(),
        }
        .failure()
        .is_some(),
        "the fake rejection carries a typed failure"
    );
    let conflict = fixture(vec![rows(2)], COMMIT_CONFLICT);
    let mut transaction = open(&conflict, TYPE_BRIDGE_TRANSACTION_WRITE);
    let mut pending = stage_count(transaction, &mut plan);
    let (status, mut diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::CommitConflict);
    let mut released = Box::into_raw(Box::new(execution_diagnostics_handle(vec![
        SdkExecutionDiagnostic::commit_failure(SdkCommitFailureOutcome::DefinitelyAborted),
    ])));
    assert_eq!(c_shape(diagnostics), c_shape(released));
    // ABI 1.7 reads the typed conflict through its own accessor.
    let mut failure = std::mem::MaybeUninit::uninit();
    assert_eq!(
        unsafe {
            crate::execution_diagnostic::type_bridge_execution_diagnostics_failure_get_v1(
                diagnostics,
                0,
                failure.as_mut_ptr(),
            )
        },
        TypeBridgeStatus::Ok
    );
    let failure: crate::execution_diagnostic::TypeBridgeExecutionFailureV1 =
        unsafe { failure.assume_init() };
    assert_eq!(
        (
            failure.outcome,
            failure.phase,
            failure.reason,
            failure.retry_safe
        ),
        (1, 2, 1, 1)
    );
    assert_ne!(failure.lock_kind, 0, "a conflict reports its lock kind");
    close_diagnostics(&mut diagnostics);
    assert_eq!(
        unsafe { type_bridge_execution_diagnostics_close(&mut released) },
        TypeBridgeStatus::Ok
    );
    assert_eq!(read_count(pending), Err(TypeBridgeStatus::ExecutionFailed));
    // A typed rejection is a definite outcome: the handle stages again.
    let mut next = stage_count(transaction, &mut plan);
    unsafe {
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_step_free(&mut next);
        type_bridge_staged_transaction_close(&mut transaction);
    }

    // A provider panic poisons the handle: only rollback and close remain.
    let Fixture { database, .. } = fixture(vec![rows(2)], COMMIT_PANIC);
    let mut database = Box::into_raw(database);
    let mut transaction = ptr::dangling_mut();
    let mut diagnostics = ptr::dangling_mut();
    assert_eq!(
        unsafe {
            type_bridge_database_transaction(
                database,
                TYPE_BRIDGE_TRANSACTION_WRITE,
                &mut transaction,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::Ok
    );
    let mut pending = stage_count(transaction, &mut plan);
    let original = transaction;
    let (status, diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::Panic);
    assert!(diagnostics.is_null());
    assert_eq!(transaction, original);
    assert_eq!(read_count(pending), Err(TypeBridgeStatus::ExecutionFailed));
    let mut refused = ptr::dangling_mut();
    let mut diagnostics = ptr::dangling_mut();
    assert_eq!(
        unsafe {
            type_bridge_staged_transaction_stage_step(
                transaction,
                &mut *plan.0,
                &plan.1,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut refused,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::ExecutionFailed
    );
    assert!(refused.is_null());
    assert_eq!(diagnostic(diagnostics).1, "c_transaction_poisoned");
    close_diagnostics(&mut diagnostics);
    let (status, mut diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::ExecutionFailed);
    assert_eq!(diagnostic(diagnostics).1, "c_transaction_poisoned");
    close_diagnostics(&mut diagnostics);
    assert_eq!(close_database(&mut database), TypeBridgeStatus::InUse);
    // Rollback recovers the handle; close releases it and the database.
    assert_eq!(
        unsafe { type_bridge_staged_transaction_rollback(transaction) },
        TypeBridgeStatus::Ok
    );
    let mut again = stage_count(transaction, &mut plan);
    unsafe {
        type_bridge_staged_transaction_close(&mut transaction);
    }
    assert_eq!(read_count(again), Err(TypeBridgeStatus::ExecutionFailed));
    assert_eq!(close_database(&mut database), TypeBridgeStatus::Ok);
    unsafe {
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_step_free(&mut again);
    }
}

#[test]
fn step_one_handle_commits_again_after_rollback_and_after_commit() {
    let fixture = fixture(vec![rows(2), rows(2)], COMMIT_SUCCESS);
    let mut plan = delete_people(&fixture.package);
    let mut transaction = open(&fixture, TYPE_BRIDGE_TRANSACTION_WRITE);
    let original = transaction;

    // Rollback, then stage and commit on the same handle.
    let mut ghost = stage_count(transaction, &mut plan);
    assert_eq!(
        unsafe { type_bridge_staged_transaction_rollback(transaction) },
        TypeBridgeStatus::Ok
    );
    assert_eq!(read_count(ghost), Err(TypeBridgeStatus::ExecutionFailed));
    let mut kept = stage_count(transaction, &mut plan);
    let (status, diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert!(diagnostics.is_null());

    assert_eq!(read_count(kept), Ok(2));
    assert_eq!(
        fixture.state.query_count(),
        1,
        "the rolled-back plan never ran"
    );

    // Commit, then stage again: the second commit is its own provider transaction.
    let mut again = stage_count(transaction, &mut plan);
    let (status, diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert!(diagnostics.is_null());
    assert_eq!(read_count(again), Ok(2));
    assert_eq!(read_count(kept), Ok(2));
    assert_eq!(transaction, original);
    assert_eq!(
        fixture.state.opened_transactions(),
        vec![TxType::Write, TxType::Write]
    );
    assert_eq!(
        fixture
            .state
            .commits
            .load(std::sync::atomic::Ordering::Acquire),
        2
    );
    unsafe {
        type_bridge_staged_transaction_close(&mut transaction);
        type_bridge_staged_step_free(&mut ghost);
        type_bridge_staged_step_free(&mut kept);
        type_bridge_staged_step_free(&mut again);
    }
    assert!(transaction.is_null());
}

#[test]
fn step_unknown_proxy_outcome_keeps_the_handle_for_new_work() {
    let Fixture {
        database, package, ..
    } = fixture(vec![], COMMIT_SUCCESS);
    let mut database = Box::into_raw(database);
    let mut transaction = ptr::dangling_mut();
    let mut diagnostics = ptr::dangling_mut();
    assert_eq!(
        unsafe {
            type_bridge_database_transaction(
                database,
                TYPE_BRIDGE_TRANSACTION_WRITE,
                &mut transaction,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::Ok
    );
    // Every reply is lost, so each commit's outcome is unknown.
    let sent = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let log = Arc::clone(&sent);
    let exchange: type_bridge_orm::session::StagedExchangeFn = Arc::new(move |bytes| {
        log.lock().unwrap().push(bytes);
        Box::pin(async {
            Err(SdkExecutionDiagnostic::provider_failure(
                SdkProviderOperation::Write,
            ))
        })
    });
    let mut capabilities = query_plan_capability_vocabulary();
    // A commit sends its handle's answer policy, which the server's
    // answer dimensions admit.
    for capability in [
        CAP_QUERY_REMOTE_STAGED,
        CAP_QUERY_REMOTE_WRITE,
        CAP_QUERY_REMOTE_ANSWER_DIMENSIONS,
    ] {
        capabilities.insert(CapabilityId::new(capability).unwrap());
    }
    let advertisement = RemoteCapabilities::new(
        capabilities,
        RemoteExecutorBinding::new("c-staged-executor-01", "c-staged-epoch-0001").unwrap(),
        RemoteSigningPublicKey::from_bytes([7; 32]),
    )
    .encode()
    .unwrap();
    // SAFETY: the handle is live and unshared; only its staging backend changes.
    unsafe { &mut *transaction }.transaction = Transaction::over_proxy(
        package.state()._authority.declared_schema().clone(),
        &advertisement,
        exchange,
        TransactionOptions::default(),
    )
    .unwrap();
    let mut plan = delete_people(&package);
    let mut pending = stage_count(transaction, &mut plan);
    let original = transaction;

    let (status, mut diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::CommitOutcomeUnknown);
    assert_eq!(transaction, original, "an unknown outcome keeps the owner");
    close_diagnostics(&mut diagnostics);
    assert_eq!(read_count(pending), Err(TypeBridgeStatus::ExecutionFailed));
    assert_eq!(close_database(&mut database), TypeBridgeStatus::InUse);

    // New work is a new request under a fresh nonce.
    let mut again = stage_count(transaction, &mut plan);
    let (status, mut diagnostics) = commit(transaction);
    assert_eq!(status, TypeBridgeStatus::CommitOutcomeUnknown);
    assert_eq!(transaction, original);
    close_diagnostics(&mut diagnostics);
    {
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_ne!(sent[0], sent[1], "each commit is its own request");
    }
    unsafe { type_bridge_staged_transaction_close(&mut transaction) };
    assert!(transaction.is_null());
    assert_eq!(close_database(&mut database), TypeBridgeStatus::Ok);
    unsafe {
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_step_free(&mut again);
    }
}

#[test]
fn default_database_transaction_captures_the_typed_timeout() {
    let f = fixture(vec![], COMMIT_SUCCESS);
    for kind in [TYPE_BRIDGE_TRANSACTION_READ, TYPE_BRIDGE_TRANSACTION_WRITE] {
        let mut tx = open(&f, kind);
        // SAFETY: tx is the uniquely owned transaction just opened.
        unsafe {
            let limits = (*tx).answer_limits();
            assert_eq!(limits.timeout_milliseconds.milliseconds(), Some(60_000));
            assert!(!limits.collect_phase_timestamps);
            type_bridge_staged_transaction_close(&mut tx);
        }
    }
}

#[test]
fn hostile_step_outputs_are_rejected_before_any_write() {
    let f = fixture(vec![], COMMIT_SUCCESS);
    let (mut b, step) = people(&f.package);
    let mut d = ptr::dangling_mut();
    let mut tx = open(&f, TYPE_BRIDGE_TRANSACTION_READ);
    let builder = ptr::from_mut(&mut *b);
    let mut pending = ptr::dangling_mut();
    let sentinel = pending;
    let slot = ptr::from_mut(&mut pending);
    // SAFETY: the aliased outputs must be rejected before any write.
    unsafe {
        let profile = f.package.state().semantic_profile.as_ptr();
        assert_eq!(
            type_bridge_database_transaction(
                &*f.database,
                TYPE_BRIDGE_TRANSACTION_READ,
                profile.cast_mut().cast(),
                &mut d
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(
            type_bridge_staged_transaction_stage_step(
                tx,
                builder,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                slot,
                slot.cast()
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(pending, sentinel);
        for alias in [
            tx.cast(),
            builder.cast(),
            ptr::from_ref(&step).cast_mut().cast(),
        ] {
            assert_eq!(
                type_bridge_staged_transaction_stage_step(
                    tx,
                    builder,
                    &step,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    alias,
                    &mut d
                ),
                TypeBridgeStatus::InvalidArgument
            );
            assert_eq!(d, ptr::dangling_mut());
        }
        let mut storage = [0u8; 2 * size_of::<usize>() + 1];
        let out = storage
            .as_mut_ptr()
            .add(1)
            .cast::<*mut TypeBridgeStagedStep>();
        let diagnostics = out.add(1).cast();
        assert_eq!(
            type_bridge_staged_transaction_stage_step(
                tx,
                builder,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                out,
                diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        pending = out.read_unaligned();
        assert!(diagnostics.read_unaligned().is_null());
        assert_eq!(
            type_bridge_staged_transaction_commit(tx, tx.cast()),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(
            type_bridge_staged_step_rows(pending, pending.cast(), &mut d),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(d, ptr::dangling_mut());
        let mut rows = ptr::dangling_mut();
        let shared = ptr::from_mut(&mut rows);
        assert_eq!(
            type_bridge_staged_step_rows(pending, shared, shared.cast()),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(rows, ptr::dangling_mut());
        assert_eq!(f.state.query_count(), 0);
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut tx);
    }
}

#[test]
fn step_answers_resolve_together_and_outlive_the_transaction() {
    use crate::plan_results::rows::*;
    let f = fixture(
        vec![crate::test_support::names(3), rows(2), rows(1), rows(2)],
        COMMIT_SUCCESS,
    );
    let mut tx = open(&f, TYPE_BRIDGE_TRANSACTION_WRITE);
    let mut pending = [ptr::null_mut(); 4];
    let mut d = ptr::null_mut();
    // SAFETY: each plan stays live through staging, and snapshots are owned below.
    unsafe {
        for (index, kind) in [
            TYPE_BRIDGE_PLAN_STEP_ROWS,
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            TYPE_BRIDGE_PLAN_STEP_EXISTS,
            TYPE_BRIDGE_PLAN_STEP_COUNT,
        ]
        .into_iter()
        .enumerate()
        {
            let (mut b, step) = if index == 0 {
                crate::plan_builder::steps::tests::identifiers(&f.package).0
            } else if index == 3 {
                delete_people(&f.package)
            } else {
                people(&f.package)
            };
            assert_eq!(
                type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *b,
                    &step,
                    1,
                    kind,
                    &mut pending[index],
                    &mut d
                ),
                TypeBridgeStatus::Ok
            );
        }
        assert_eq!(read_count(pending[1]), Err(TypeBridgeStatus::InUse));
        assert!(f.state.opened_transactions().is_empty());
        assert_eq!(f.state.query_count(), 0);
        assert_eq!(
            type_bridge_staged_transaction_commit(tx, &mut d),
            TypeBridgeStatus::Ok,
            "{:?}",
            diagnostic(d)
        );
        assert_eq!(f.state.opened_transactions(), [TxType::Write]);
        assert_eq!(f.state.query_count(), 4);
        assert_eq!(
            f.state.commits.load(std::sync::atomic::Ordering::Acquire),
            1
        );
        type_bridge_staged_transaction_close(&mut tx);
        assert_eq!(read_count(pending[1]), Ok(2));
        assert_eq!(read_count(pending[3]), Ok(2));
        let mut result = ptr::null_mut();
        assert_eq!(
            type_bridge_staged_step_rows(pending[0], &mut result, &mut d),
            TypeBridgeStatus::Ok
        );
        let mut count = usize::MAX;
        assert_eq!(
            type_bridge_rows_result_count(result, &mut count, &mut d),
            TypeBridgeStatus::Ok
        );
        assert_eq!(count, 3);
        type_bridge_rows_result_free(&mut result);
        assert_eq!(
            type_bridge_staged_step_rows(pending[2], &mut result, &mut d),
            TypeBridgeStatus::Ok
        );
        let mut exists = false;
        assert_eq!(
            type_bridge_rows_result_bool(result, 0, 0, &mut exists, &mut d),
            TypeBridgeStatus::Ok
        );
        assert!(exists);
        type_bridge_rows_result_free(&mut result);
        assert_eq!(
            type_bridge_staged_step_rows(pending[0], ptr::null_mut(), ptr::null_mut()),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(
            type_bridge_staged_step_rows(ptr::null(), &mut result, &mut d),
            TypeBridgeStatus::InvalidArgument
        );
        for owner in &mut pending {
            type_bridge_staged_step_free(owner);
            assert!(owner.is_null());
            type_bridge_staged_step_free(owner);
        }
        type_bridge_staged_step_free(ptr::null_mut());
    }
}

#[test]
fn step_delete_commit_conflict_reaches_the_failure_accessor() {
    use std::sync::atomic::Ordering;
    let f = fixture(vec![rows(2)], COMMIT_CONFLICT);
    let mut tx = open(&f, TYPE_BRIDGE_TRANSACTION_WRITE);
    let mut pending = stage_count(tx, &mut delete_people(&f.package));
    let (status, mut d) = commit(tx);
    assert_eq!(status, TypeBridgeStatus::CommitConflict);
    let mut failure = std::mem::MaybeUninit::uninit();
    // SAFETY: the diagnostic is live through the successful view read.
    unsafe {
        assert_eq!(
            crate::execution_diagnostic::type_bridge_execution_diagnostics_failure_get_v1(
                d,
                0,
                failure.as_mut_ptr()
            ),
            TypeBridgeStatus::Ok
        );
        let v = failure.assume_init();
        assert_eq!(
            (v.outcome, v.phase, v.reason, v.lock_kind, v.retry_safe),
            (1, 2, 1, 1, 1)
        );
        close_diagnostics(&mut d);
        assert_eq!(read_count(pending), Err(TypeBridgeStatus::ExecutionFailed));
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut tx);
    }
    assert_eq!(f.state.commits.load(Ordering::Acquire), 1);
    assert_eq!(f.state.rollbacks.load(Ordering::Acquire), 0);
}
