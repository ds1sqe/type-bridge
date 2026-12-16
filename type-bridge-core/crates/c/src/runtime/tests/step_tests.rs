//! Runtime policy and lifecycle through the deferred transaction ABI.
use super::*;
use crate::plan_builder::steps::tests::{delete_people, people, read_count, stage_count};
use crate::plan_builder::steps::*;
use crate::staged::*;

struct RuntimeFixture {
    state: Arc<FakeState>,
    runtime: *mut TypeBridgeRuntime,
    package: *mut TypeBridgeSchemaPackage,
    database: *mut TypeBridgeDatabase,
    token: *mut TypeBridgeCancellation,
}

impl RuntimeFixture {
    fn new() -> Self {
        let state = Arc::new(FakeState::default());
        let runtime = runtime(state.clone(), Version::new(3, 16, 0));
        let package = Box::into_raw(Box::new(crate::test_support::package("runtimesteps")));
        let mut token = ptr::null_mut();
        // SAFETY: these handles are live until fixture drop.
        unsafe {
            let (database, d, status) = open_database(runtime, package, ptr::null());
            assert_eq!(status, TypeBridgeStatus::Ok);
            assert!(d.is_null());
            assert_eq!(
                type_bridge_cancellation_open(&mut token),
                TypeBridgeStatus::Ok
            );
            Self {
                state,
                runtime,
                package,
                database,
                token,
            }
        }
    }

    fn derive(&mut self, limits: QueryExecutionResourceLimits) {
        let mut derived = ptr::null_mut();
        let mut d = ptr::null_mut();
        // SAFETY: replace the owned database only after its child opens.
        unsafe {
            assert_eq!(
                type_bridge_database_with_limits(
                    self.database,
                    &limits_descriptor(limits),
                    &mut derived,
                    &mut d
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_database_close(&mut self.database, &mut d),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_database_with_cancellation(
                    derived,
                    self.token,
                    &mut self.database,
                    &mut d
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_database_close(&mut derived, &mut d),
                TypeBridgeStatus::Ok
            );
            assert!(d.is_null());
        }
    }

    fn run(&self, kind: u32, status: TypeBridgeStatus, code: &str) {
        let mut d = ptr::null_mut();
        let mut tx = ptr::null_mut();
        // SAFETY: fixture owns all inputs and each returned handle is freed once.
        unsafe {
            assert_eq!(
                type_bridge_database_transaction(self.database, kind, &mut tx, &mut d),
                TypeBridgeStatus::Ok
            );
            let mut plan = if kind == TYPE_BRIDGE_TRANSACTION_WRITE {
                delete_people(&*self.package)
            } else {
                people(&*self.package)
            };
            let mut pending = stage_count(tx, &mut plan);
            let actual = type_bridge_staged_transaction_commit(tx, &mut d);
            let actual_code = if d.is_null() {
                String::new()
            } else {
                diagnostic_code(d)
            };
            assert_eq!((actual, actual_code.as_str()), (status, code));
            if !d.is_null() {
                let text = diagnostic_components(d);
                for secret in ["secret", "/private"] {
                    assert!(!String::from_utf8_lossy(&text).contains(secret));
                }
                close_diagnostics(&mut d);
            }
            if actual == TypeBridgeStatus::Ok {
                assert_eq!(read_count(pending), Ok(1));
            } else {
                assert_eq!(read_count(pending), Err(TypeBridgeStatus::ExecutionFailed));
            }
            if actual == TypeBridgeStatus::Panic {
                assert_eq!(
                    type_bridge_staged_transaction_commit(tx, &mut d),
                    TypeBridgeStatus::ExecutionFailed
                );
                close_diagnostics(&mut d);
                assert_eq!(
                    type_bridge_staged_transaction_rollback(tx),
                    TypeBridgeStatus::Ok
                );
            }
            type_bridge_staged_step_free(&mut pending);
            type_bridge_staged_transaction_close(&mut tx);
            assert!(tx.is_null());
        }
    }
}

impl Drop for RuntimeFixture {
    fn drop(&mut self) {
        let mut d = ptr::null_mut();
        // SAFETY: this fixture owns the remaining slots.
        unsafe {
            assert_eq!(
                type_bridge_cancellation_close(&mut self.token),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_database_close(&mut self.database, &mut d),
                TypeBridgeStatus::Ok
            );
            assert_eq!(self.state.database_closes.load(Ordering::Acquire), 1);
            assert_eq!(
                type_bridge_schema_package_close(&mut self.package),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_runtime_close(&mut self.runtime, &mut d),
                TypeBridgeStatus::Ok
            );
        }
    }
}

#[test]
fn step_parent_lifecycle_keeps_busy_slots_until_children_close() {
    let mut f = RuntimeFixture::new();
    let mut d = ptr::null_mut();
    // SAFETY: parents and children have separate owned slots.
    unsafe {
        let runtime = f.runtime;
        assert_eq!(
            type_bridge_runtime_close(&mut f.runtime, &mut d),
            TypeBridgeStatus::InUse
        );
        assert_eq!(runtime, f.runtime);
        assert!(!d.is_null());
        close_diagnostics(&mut d);
        assert_eq!(
            type_bridge_schema_package_close(&mut f.package),
            TypeBridgeStatus::Ok
        );
        assert!(f.package.is_null());
        for kind in [TYPE_BRIDGE_TRANSACTION_READ, TYPE_BRIDGE_TRANSACTION_WRITE] {
            let mut tx = ptr::null_mut();
            assert_eq!(
                type_bridge_database_transaction(f.database, kind, &mut tx, &mut d),
                TypeBridgeStatus::Ok
            );
            let db = f.database;
            assert_eq!(
                type_bridge_database_close(&mut f.database, &mut d),
                TypeBridgeStatus::InUse
            );
            assert_eq!(f.database, db);
            close_diagnostics(&mut d);
            type_bridge_staged_transaction_close(&mut tx);
            assert!(tx.is_null());
        }
    }
    // Uncommitted work has no provider transaction to clean up.
    assert_eq!(f.state.opens.load(Ordering::Acquire), 0);
}

#[test]
fn step_write_certainty_and_cancellation_before_dispatch() {
    let mut f = RuntimeFixture::new();
    f.derive(QueryExecutionResourceLimits::default());
    f.state.commit.store(COMMIT_ABORTED, Ordering::Release);
    f.run(
        TYPE_BRIDGE_TRANSACTION_WRITE,
        TypeBridgeStatus::CommitRejected,
        "commit_definitely_aborted",
    );
    f.state.commit.store(COMMIT_UNKNOWN, Ordering::Release);
    f.run(
        TYPE_BRIDGE_TRANSACTION_WRITE,
        TypeBridgeStatus::CommitOutcomeUnknown,
        "commit_outcome_unknown",
    );
    f.state.commit.store(COMMIT_SUCCESS, Ordering::Release);
    // SAFETY: the fixture retains the token.
    assert_eq!(
        unsafe { type_bridge_cancellation_request(f.token) },
        TypeBridgeStatus::Ok
    );
    f.run(
        TYPE_BRIDGE_TRANSACTION_WRITE,
        TypeBridgeStatus::Cancelled,
        "provider_cancelled",
    );
    assert_eq!(f.state.commits.load(Ordering::Acquire), 2);
    assert_eq!(f.state.opens.load(Ordering::Acquire), 2);
}

#[test]
fn step_terminal_panics_poison_until_rollback_and_release_children_on_close() {
    let f = RuntimeFixture::new();
    f.state
        .panic_transaction_close
        .store(true, Ordering::Release);
    f.run(TYPE_BRIDGE_TRANSACTION_READ, TypeBridgeStatus::Panic, "");
    assert_eq!(f.state.transaction_closes.load(Ordering::Acquire), 1);
    f.state
        .panic_transaction_close
        .store(false, Ordering::Release);
    f.state.panic_rollback.store(true, Ordering::Release);
    f.state.fail_query.store(true, Ordering::Release);
    f.run(TYPE_BRIDGE_TRANSACTION_WRITE, TypeBridgeStatus::Panic, "");
    assert_eq!(f.state.rollbacks.load(Ordering::Acquire), 1);
    f.state.fail_query.store(false, Ordering::Release);
    f.state.panic_rollback.store(false, Ordering::Release);
    f.state.commit.store(COMMIT_PANIC, Ordering::Release);
    f.run(TYPE_BRIDGE_TRANSACTION_WRITE, TypeBridgeStatus::Panic, "");
    assert_eq!(f.state.commits.load(Ordering::Acquire), 1);
}

fn deadline(milliseconds: u64) -> QueryExecutionResourceLimits {
    QueryExecutionResourceLimits {
        timeout_milliseconds: type_bridge_orm::QueryTimeout::from_milliseconds(milliseconds),
        ..Default::default()
    }
}

#[test]
fn step_open_wakes_for_cancellation_and_deadline() {
    let mut f = RuntimeFixture::new();
    f.derive(QueryExecutionResourceLimits::default());
    f.state.pending_open.store(true, Ordering::Release);
    let observed = f.state.clone();
    // SAFETY: clone the thread-safe state while the owner is live.
    let answer = unsafe { &*f.token }.answer_cancellation();
    let requester = std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while observed.opens.load(Ordering::Acquire) == 0 {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::yield_now();
        }
        answer.cancel();
    });
    f.run(
        TYPE_BRIDGE_TRANSACTION_READ,
        TypeBridgeStatus::Cancelled,
        "provider_cancelled",
    );
    requester.join().unwrap();
    let mut timed = RuntimeFixture::new();
    timed.derive(deadline(30));
    timed.state.pending_open.store(true, Ordering::Release);
    for kind in [TYPE_BRIDGE_TRANSACTION_READ, TYPE_BRIDGE_TRANSACTION_WRITE] {
        timed.run(
            kind,
            TypeBridgeStatus::ResourceLimit,
            "transaction_deadline_exceeded",
        );
    }
    assert_eq!(timed.state.opens.load(Ordering::Acquire), 2);
}

#[test]
fn step_commit_deadline_awaits_actual_outcome_and_keeps_token_reusable() {
    let mut f = RuntimeFixture::new();
    f.derive(deadline(50));
    f.state
        .commit_delay_milliseconds
        .store(150, Ordering::Release);
    // SAFETY: the fixture retains this token across both operations.
    let answer = unsafe { &*f.token }.answer_cancellation();
    let observed = f.state.clone();
    let observer = std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while !observed.commit_started.load(Ordering::Acquire) {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::yield_now();
        }
        std::thread::sleep(std::time::Duration::from_millis(75));
        answer.is_cancelled()
    });
    f.run(TYPE_BRIDGE_TRANSACTION_WRITE, TypeBridgeStatus::Ok, "");
    assert!(!observer.join().unwrap());
    assert_eq!(f.state.commits.load(Ordering::Acquire), 1);
    let mut requested = 1;
    assert_eq!(
        unsafe { type_bridge_cancellation_is_requested(f.token, &mut requested) },
        TypeBridgeStatus::Ok
    );
    assert_eq!(requested, 0);
    f.run(TYPE_BRIDGE_TRANSACTION_READ, TypeBridgeStatus::Ok, "");
}

#[test]
fn step_commit_rejects_inherited_budget_but_dispatched_outcome_wins() {
    let mut f = RuntimeFixture::new();
    f.derive(QueryExecutionResourceLimits {
        statements: Some(0),
        ..Default::default()
    });
    f.run(
        TYPE_BRIDGE_TRANSACTION_WRITE,
        TypeBridgeStatus::ResourceLimit,
        type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str(),
    );
    assert_eq!(f.state.commits.load(Ordering::Acquire), 0);
    let mut f = RuntimeFixture::new();
    f.derive(deadline(0));
    f.run(TYPE_BRIDGE_TRANSACTION_WRITE, TypeBridgeStatus::Ok, "");
    f.state
        .commit_delay_milliseconds
        .store(100, Ordering::Release);
    f.state.commit_started.store(false, Ordering::Release);
    // SAFETY: the token outlives the requester.
    let answer = unsafe { &*f.token }.answer_cancellation();
    let observed = f.state.clone();
    let requester = std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while !observed.commit_started.load(Ordering::Acquire) {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::yield_now();
        }
        answer.cancel();
    });
    f.run(TYPE_BRIDGE_TRANSACTION_WRITE, TypeBridgeStatus::Ok, "");
    requester.join().unwrap();
    assert_eq!(f.state.commits.load(Ordering::Acquire), 2);
}
#[test]
fn step_output_preflight_fences_nested_and_live_handle_storage_before_writes() {
    let state = Arc::new(FakeState::default());
    state.lacks_given_rows.store(false, Ordering::Release);
    let mut runtime = runtime(Arc::clone(&state), Version::new(3, 16, 0));
    let mut package = Box::into_raw(Box::new(package("typedb-3.13.6/v1", "alias")));
    let fixture = DatabaseConfigFixture::plaintext(QueryExecutionResourceLimits::default());
    let preserved_address = fixture._address.clone();
    // SAFETY: this hostile output starts inside the readable address bytes;
    // correct preflight rejects it without attempting an unaligned write.
    let nested_database_output = unsafe { fixture.config.address.data.add(1) }
        .cast_mut()
        .cast::<*mut TypeBridgeDatabase>();
    let mut diagnostics = ptr::null_mut();
    assert_eq!(
        unsafe {
            type_bridge_database_open_impl(
                runtime,
                package,
                &fixture.config,
                ptr::null(),
                nested_database_output,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::InvalidArgument
    );
    assert!(diagnostics.is_null());
    assert_eq!(fixture._address, preserved_address);
    assert_eq!(state.connects.load(Ordering::Acquire), 0);

    let (mut database, mut diagnostics, status) =
        unsafe { open_database(runtime, package, ptr::null()) };
    assert_eq!(status, TypeBridgeStatus::Ok);
    let preserved_profile = unsafe { &*database }
        .package_state()
        .semantic_profile
        .clone();
    let profile_pointer = unsafe { &*database }
        .package_state()
        .semantic_profile
        .as_ptr();
    // SAFETY: the output range is deliberately forged into retained
    // package bytes and must be rejected before provider dispatch.
    let nested_transaction_output = unsafe { profile_pointer.add(1) }
        .cast_mut()
        .cast::<*mut TypeBridgeStagedTransaction>();
    assert_eq!(
        unsafe {
            type_bridge_database_transaction(
                database,
                TYPE_BRIDGE_TRANSACTION_READ,
                nested_transaction_output,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::InvalidArgument
    );
    assert!(diagnostics.is_null());
    assert_eq!(
        unsafe { &*database }.package_state().semantic_profile,
        preserved_profile
    );
    assert_eq!(state.opens.load(Ordering::Acquire), 0);

    let mut write = ptr::null_mut();
    assert_eq!(
        unsafe {
            type_bridge_database_transaction(
                database,
                TYPE_BRIDGE_TRANSACTION_WRITE,
                &mut write,
                &mut diagnostics,
            )
        },
        TypeBridgeStatus::Ok
    );
    let write_before = write;
    // SAFETY: the hostile diagnostic slot lies within the live transaction
    // object; complete-handle preflight must reject it without consuming.
    let nested_diagnostics =
        unsafe { write.cast::<u8>().add(1) }.cast::<*mut TypeBridgeExecutionDiagnostics>();
    assert_eq!(
        unsafe { type_bridge_staged_transaction_commit(write, nested_diagnostics) },
        TypeBridgeStatus::InvalidArgument
    );
    assert_eq!(write, write_before);
    assert_eq!(state.commits.load(Ordering::Acquire), 0);
    unsafe { type_bridge_staged_transaction_close(&mut write) };
    assert_eq!(
        unsafe { type_bridge_database_close(&mut database, &mut diagnostics) },
        TypeBridgeStatus::Ok
    );
    assert_eq!(
        unsafe { type_bridge_runtime_close(&mut runtime, &mut diagnostics) },
        TypeBridgeStatus::Ok
    );
    assert_eq!(
        unsafe { type_bridge_schema_package_close(&mut package) },
        TypeBridgeStatus::Ok
    );
}

#[test]
fn step_lifecycle_fences_every_retained_input() {
    let mut f = RuntimeFixture::new();
    // SAFETY: deliberately overlapping outputs must be refused before any writes.
    unsafe {
        let db = f.database;
        let profile = (&*db).package_state().semantic_profile.clone();
        let version = (&*db).state.server_version.clone();
        let mut d = ptr::dangling_mut();
        let mut tx = ptr::dangling_mut();
        let profile_ptr = (&*db)
            .package_state()
            .semantic_profile
            .as_ptr()
            .add(1)
            .cast_mut();
        let version_ptr = (&*db).state.server_version.as_ptr().add(1).cast_mut();
        assert_eq!(
            type_bridge_database_transaction(
                db,
                TYPE_BRIDGE_TRANSACTION_READ,
                profile_ptr.cast(),
                &mut d
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(d, ptr::dangling_mut());
        assert_eq!(
            type_bridge_database_transaction(
                db,
                TYPE_BRIDGE_TRANSACTION_WRITE,
                &mut tx,
                version_ptr.cast()
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(tx, ptr::dangling_mut());
        for kind in [TYPE_BRIDGE_TRANSACTION_READ, TYPE_BRIDGE_TRANSACTION_WRITE] {
            assert_eq!(
                type_bridge_database_transaction(db, kind, &mut tx, &mut d),
                TypeBridgeStatus::Ok
            );
            for bytes in [profile_ptr, version_ptr] {
                assert_eq!(
                    type_bridge_database_close(&mut f.database, bytes.cast()),
                    TypeBridgeStatus::InvalidArgument
                );
                assert_eq!(f.database, db);
                assert_eq!(
                    type_bridge_staged_transaction_commit(tx, bytes.cast()),
                    TypeBridgeStatus::InvalidArgument
                );
            }
            type_bridge_staged_transaction_close(&mut tx);
            assert!(tx.is_null());
        }
        assert_eq!((&*db).package_state().semantic_profile, profile);
        assert_eq!((&*db).state.server_version, version);
    }
    assert_eq!(f.state.opens.load(Ordering::Acquire), 0);
    assert_eq!(f.state.commits.load(Ordering::Acquire), 0);
    assert_eq!(f.state.database_closes.load(Ordering::Acquire), 0);
}
#[test]
fn step_database_requires_band10_and_transactions_intersect_and_inherit_answer_policy() {
    let state = Arc::new(FakeState::default());
    state.lacks_given_rows.store(true, Ordering::Release);
    let mut runtime = runtime(Arc::clone(&state), Version::new(3, 16, 0));
    let mut package = Box::into_raw(Box::new(package("typedb-3.13.6/v1", "policy")));
    let answer_limits = QueryExecutionResourceLimits::tightened(9_000, 11, 101, 13, 17, 19, 23, 2);
    let fixture = DatabaseConfigFixture::plaintext(answer_limits);

    let (rejected, mut diagnostics, status) =
        unsafe { open_database_with_config(runtime, package, &fixture.config, ptr::null()) };
    assert_eq!(status, TypeBridgeStatus::Unsupported);
    assert!(rejected.is_null());
    assert_eq!(state.connects.load(Ordering::Acquire), 1);
    assert_eq!(state.database_closes.load(Ordering::Acquire), 1);
    assert_eq!(
        unsafe { diagnostic_code(diagnostics) },
        "c_database_given_rows_unsupported"
    );
    unsafe { close_diagnostics(&mut diagnostics) };

    state.lacks_given_rows.store(false, Ordering::Release);
    let (mut database, mut diagnostics, status) =
        unsafe { open_database_with_config(runtime, package, &fixture.config, ptr::null()) };
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert!(diagnostics.is_null());
    assert_eq!(unsafe { &*database }.answer_limits(), Some(answer_limits));

    let call_limits = QueryExecutionResourceLimits::tightened(8_000, 7, 97, 11, 13, 17, 19, 1);
    let call_descriptor = limits_descriptor(call_limits);
    let expected = call_limits.constrained_by(answer_limits);
    let mut child = ptr::null_mut();
    let mut tx = ptr::null_mut();
    // SAFETY: child and transactions live within their parents.
    unsafe {
        assert_eq!(
            type_bridge_database_with_limits(
                database,
                &call_descriptor,
                &mut child,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        for (db, kind, limits) in [
            (database, TYPE_BRIDGE_TRANSACTION_WRITE, answer_limits),
            (child, TYPE_BRIDGE_TRANSACTION_READ, expected),
        ] {
            assert_eq!(
                type_bridge_database_transaction(db, kind, &mut tx, &mut diagnostics),
                TypeBridgeStatus::Ok
            );
            assert_eq!((*tx).answer_limits(), limits);
            type_bridge_staged_transaction_close(&mut tx);
        }
        assert_eq!(
            type_bridge_database_close(&mut child, &mut diagnostics),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_database_close(&mut database, &mut diagnostics),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_schema_package_close(&mut package),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_runtime_close(&mut runtime, &mut diagnostics),
            TypeBridgeStatus::Ok
        );
    }
    let mut f = RuntimeFixture::new();
    f.derive(QueryExecutionResourceLimits {
        statements: Some(0),
        ..Default::default()
    });
    f.run(
        TYPE_BRIDGE_TRANSACTION_READ,
        TypeBridgeStatus::ResourceLimit,
        type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str(),
    );
    assert_eq!(f.state.opens.load(Ordering::Acquire), 0);
}

#[test]
fn step_cancellation_and_invalid_layout_reject_before_provider_io() {
    let mut f = RuntimeFixture::new();
    f.derive(QueryExecutionResourceLimits::default());
    // SAFETY: retained token and descriptor storage remain live.
    unsafe {
        assert_eq!(
            type_bridge_cancellation_request(f.token),
            TypeBridgeStatus::Ok
        );
        let mut requested = 0;
        assert_eq!(
            type_bridge_cancellation_is_requested(f.token, &mut requested),
            TypeBridgeStatus::Ok
        );
        assert_eq!(requested, 1);
        f.run(
            TYPE_BRIDGE_TRANSACTION_READ,
            TypeBridgeStatus::Cancelled,
            "provider_cancelled",
        );
        assert_eq!(f.state.opens.load(Ordering::Acquire), 0);
        let (_address, _database, _username, _password, mut invalid) = database_config();
        invalid.reserved[0] = 1;
        let mut rejected = ptr::dangling_mut();
        let mut d = ptr::null_mut();
        assert_eq!(
            type_bridge_database_open_impl(
                f.runtime,
                f.package,
                &invalid,
                ptr::null(),
                &mut rejected,
                &mut d
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert!(rejected.is_null());
        assert_eq!(f.state.connects.load(Ordering::Acquire), 1);
        close_diagnostics(&mut d);
    }
}

#[test]
fn invalid_database_limits_are_rejected_without_provider_io() {
    let f = RuntimeFixture::new();
    for reserved in [false, true] {
        let mut descriptor = limits_descriptor(QueryExecutionResourceLimits::default());
        if reserved {
            descriptor.reserved[0] = 1;
        } else {
            descriptor.version = 2;
        }
        let mut db = ptr::dangling_mut();
        let mut d = ptr::null_mut();
        // SAFETY: invalid fields in a live descriptor, disjoint writable outputs.
        unsafe {
            assert_eq!(
                type_bridge_database_with_limits(f.database, &descriptor, &mut db, &mut d),
                TypeBridgeStatus::InvalidArgument
            );
            assert!(db.is_null());
            assert_eq!(diagnostic_code(d), "c_query_execution_limits_invalid");
            close_diagnostics(&mut d);
        }
    }
    assert_eq!(f.state.connects.load(Ordering::Acquire), 1);
    assert_eq!(f.state.opens.load(Ordering::Acquire), 0);
}

#[test]
fn database_limits_descriptor_cannot_alias_output() {
    let f = RuntimeFixture::new();
    let mut limits = limits_descriptor(QueryExecutionResourceLimits::default());
    let before = (limits.struct_size, limits.version);
    let mut d = ptr::dangling_mut();
    let out = ptr::from_mut(&mut limits).cast();
    // SAFETY: deliberate alias of the first two fields must fail preflight.
    unsafe {
        assert_eq!(
            type_bridge_database_with_limits(f.database, &limits, out, &mut d),
            TypeBridgeStatus::InvalidArgument
        );
    }
    assert_eq!(before, (limits.struct_size, limits.version));
    assert_eq!(d, ptr::dangling_mut());
    assert_eq!(f.state.opens.load(Ordering::Acquire), 0);
}

#[test]
fn database_server_version_is_fenced_on_parent_and_derived_handles() {
    let mut f = RuntimeFixture::new();
    for derived in [false, true] {
        if derived {
            f.derive(QueryExecutionResourceLimits::default());
        }
        let mut view = view(&[]);
        let mut d = ptr::dangling_mut();
        // SAFETY: borrowed bytes remain live and must be fenced before either write.
        unsafe {
            let (mut builder, step) = people(&*f.package);
            assert_eq!(
                type_bridge_database_server_version(f.database, &mut view),
                TypeBridgeStatus::Ok
            );
            let before = std::slice::from_raw_parts(view.data, view.length).to_vec();
            assert_eq!(
                type_bridge_database_transaction(
                    f.database,
                    TYPE_BRIDGE_TRANSACTION_READ,
                    view.data.cast_mut().cast(),
                    &mut d
                ),
                TypeBridgeStatus::InvalidArgument
            );
            assert_eq!(d, ptr::dangling_mut());
            assert_eq!(
                type_bridge_database_read(
                    f.database,
                    &mut *builder,
                    &step,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    view.data.cast_mut().cast(),
                    &mut d
                ),
                TypeBridgeStatus::InvalidArgument
            );
            assert_eq!(d, ptr::dangling_mut());
            assert_eq!(std::slice::from_raw_parts(view.data, view.length), before);
        }
    }
    assert_eq!(f.state.opens.load(Ordering::Acquire), 0);
}

#[test]
fn migration_callback_fences_transaction_and_retained_bytes_before_queries() {
    fn callback(f: &RuntimeFixture, tx: &mut TypeBridgeWriteTransaction) {
        use crate::raw::{
            type_bridge_migration_transaction_execute_query, type_bridge_raw_result_close,
        };
        let tx = ptr::from_mut(tx);
        let query = view(b"match $p isa person; select $p;");
        let mut d = ptr::dangling_mut();
        // SAFETY: all retained storage lives until the callback returns. Deliberate
        // overlaps must fail before output initialization or provider dispatch.
        unsafe {
            let db = &*f.database;
            let profile = db.package_state().semantic_profile.clone();
            let version = db.state.server_version.clone();
            let (mut b, step) = people(&*f.package);
            for out in [
                tx.cast::<u8>(),
                db.package_state().semantic_profile.as_ptr().cast_mut(),
                db.state.server_version.as_ptr().cast_mut(),
            ] {
                assert_eq!(
                    type_bridge_migration_transaction_execute_query(tx, query, out.cast(), &mut d),
                    TypeBridgeStatus::InvalidArgument
                );
                assert_eq!(d, ptr::dangling_mut());
                for fire in [
                    type_bridge_migration_transaction_read,
                    type_bridge_migration_transaction_write,
                ] {
                    assert_eq!(
                        fire(
                            tx,
                            &mut *b,
                            &step,
                            1,
                            TYPE_BRIDGE_PLAN_STEP_COUNT,
                            out.cast(),
                            &mut d
                        ),
                        TypeBridgeStatus::InvalidArgument
                    );
                    assert_eq!(d, ptr::dangling_mut());
                }
            }
            assert_eq!(db.package_state().semantic_profile, profile);
            assert_eq!(db.state.server_version, version);
            assert_eq!(f.state.queries.load(Ordering::Acquire), 0);
            let mut result = ptr::null_mut();
            assert_eq!(
                type_bridge_migration_transaction_execute_query(tx, query, &mut result, &mut d),
                TypeBridgeStatus::Ok
            );
            assert!(!result.is_null());
            assert_eq!(
                type_bridge_raw_result_close(&mut result),
                TypeBridgeStatus::Ok
            );
            for (fire, (mut builder, step)) in [
                (
                    type_bridge_migration_transaction_read
                        as unsafe extern "C" fn(_, _, _, _, _, _, _) -> _,
                    people(&*f.package),
                ),
                (
                    type_bridge_migration_transaction_write,
                    delete_people(&*f.package),
                ),
            ] {
                let mut rows = ptr::null_mut();
                assert_eq!(
                    fire(
                        tx,
                        &mut *builder,
                        &step,
                        1,
                        TYPE_BRIDGE_PLAN_STEP_COUNT,
                        &mut rows,
                        &mut d
                    ),
                    TypeBridgeStatus::Ok,
                    "{:?}",
                    crate::test_support::diagnostic(d)
                );
                assert!(!rows.is_null());
                crate::plan_results::rows::type_bridge_rows_result_free(&mut rows);
            }
            assert_eq!(f.state.queries.load(Ordering::Acquire), 3);
        }
    }
    let f = RuntimeFixture::new();
    // SAFETY: the fixture and borrowed context outlive all callback uses.
    let database = unsafe { &*f.database };
    let orm = database.orm_database();
    let mut owner = database.block_on(orm.write_transaction()).unwrap();
    f.state.migration_fence.store(true, Ordering::Release);
    let borrowed = database
        .block_on(owner.borrow_migration_context(
            orm,
            &type_bridge_contract::managed_scope::ManagedScopeId::new("scope").unwrap(),
            1,
            "engine",
            &AnswerCancellation::default(),
            QueryExecutionDeadline::from_timeout_milliseconds(5000),
        ))
        .unwrap();
    assert_eq!(f.state.queries.swap(0, Ordering::AcqRel), 1);
    let mut handle =
        TypeBridgeWriteTransaction::from_borrowed(database, borrowed.context().clone()).unwrap();
    callback(&f, &mut handle);
    drop(handle);
    database.block_on(borrowed.finish()).unwrap();
    database.block_on(owner.rollback()).unwrap();
}
