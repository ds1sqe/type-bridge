//! Direct execution and limits shared by the step read and staged APIs.
use crate::abi::TypeBridgeStatus as Status;

use crate::plan_builder::steps::{
    tests::{Statement, code, delete_people, identifiers, people, read_count, stage_count},
    *,
};
use crate::plan_results::rows::*;
use crate::runtime::{tests::limits_descriptor, *};
use crate::staged::*;
use crate::test_support::{query as mock, *};
use std::{ptr, sync::atomic::Ordering};
use type_bridge_contract::{error_code::ErrorCode, value::CanonicalValue};
use type_bridge_orm::{
    QueryExecutionResourceLimits as Limits, QueryTimeout, session::backend::QueryResult,
};

fn derived(db: &TypeBridgeDatabase, limits: Limits) -> *mut TypeBridgeDatabase {
    let (mut child, mut d) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: all inputs remain live, the caller owns the returned child.
    unsafe {
        assert_eq!(
            type_bridge_database_with_limits(db, &limits_descriptor(limits), &mut child, &mut d),
            Status::Ok
        );
    }
    child
}

fn read(db: &TypeBridgeDatabase, mut statement: Statement, kind: u32, status: Status) -> String {
    let (mut out, mut d) = (ptr::dangling_mut(), ptr::null_mut());
    // SAFETY: live database and plan, distinct owner slots released here.
    unsafe {
        let actual = type_bridge_database_read(
            db,
            &mut *statement.0,
            &statement.1,
            1,
            kind,
            &mut out,
            &mut d,
        );
        let message = if d.is_null() {
            String::new()
        } else {
            assert!(
                !String::from_utf8_lossy(&mock::diagnostic_visible_text(d))
                    .contains("provider-secret")
            );
            code(d)
        };
        assert_eq!(actual, status, "{message}");
        assert_eq!(out.is_null(), status != Status::Ok);
        type_bridge_rows_result_free(&mut out);
        message
    }
}

fn open(db: &TypeBridgeDatabase) -> *mut TypeBridgeStagedTransaction {
    let (mut tx, mut d) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: the caller retains the database and takes ownership of the slot.
    assert_eq!(
        unsafe {
            type_bridge_database_transaction(db, TYPE_BRIDGE_TRANSACTION_READ, &mut tx, &mut d)
        },
        Status::Ok
    );
    tx
}

#[test]
fn staged_step_results_equal_immediate_reads_and_outlive_both_owners() {
    for case in ["rows", "first", "page", "count", "exists", "reduce"] {
        let answer = || {
            if case == "reduce" {
                Response::Result(QueryResult::Rows(vec![
                    serde_json::json!({"count":{"kind":"value","value":CanonicalValue::Long(1)}}),
                ]))
            } else {
                names(1)
            }
        };
        let f = fixture(vec![answer(), answer()], COMMIT_SUCCESS);
        let ((mut b, mut step), value) = identifiers(&f.package);
        let (mut direct, mut pending, mut d) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
        // SAFETY: each plan is dropped after staging. All readers retain their snapshots.
        unsafe {
            let kind = match case {
                "first" => TYPE_BRIDGE_PLAN_STEP_FIRST,
                "count" => TYPE_BRIDGE_PLAN_STEP_COUNT,
                "exists" => TYPE_BRIDGE_PLAN_STEP_EXISTS,
                "page" => {
                    assert_eq!(
                        type_bridge_plan_step_sort(
                            &mut *b,
                            step,
                            &value,
                            &TYPE_BRIDGE_PLAN_STEP_ASCENDING,
                            1,
                            &mut step
                        ),
                        Status::Ok
                    );
                    assert_eq!(
                        type_bridge_plan_step_offset(&mut *b, step, 1, &mut step),
                        Status::Ok
                    );
                    assert_eq!(
                        type_bridge_plan_step_limit(&mut *b, step, 1, &mut step),
                        Status::Ok
                    );
                    TYPE_BRIDGE_PLAN_STEP_ROWS
                }
                "reduce" => {
                    assert_eq!(
                        type_bridge_plan_step_reduce(
                            &mut *b,
                            step,
                            ptr::null(),
                            0,
                            &TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT,
                            &TYPE_BRIDGE_PLAN_STEP_NO_VALUE,
                            1,
                            &mut step
                        ),
                        Status::Ok
                    );
                    TYPE_BRIDGE_PLAN_STEP_ROWS
                }
                _ => TYPE_BRIDGE_PLAN_STEP_ROWS,
            };
            assert_eq!(
                type_bridge_database_read(
                    &*f.database,
                    &mut *b,
                    &step,
                    1,
                    kind,
                    &mut direct,
                    &mut d
                ),
                Status::Ok,
                "{case}: {:?}",
                diagnostic(d)
            );
            let mut tx = open(&f.database);
            assert_eq!(
                type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *b,
                    &step,
                    1,
                    kind,
                    &mut pending,
                    &mut d
                ),
                Status::Ok
            );
            drop(b);
            assert_eq!(f.state.opened_transactions().len(), 1);
            let mut result = ptr::dangling_mut();
            assert_eq!(
                type_bridge_staged_step_rows(pending, &mut result, &mut d),
                Status::InUse
            );
            assert!(result.is_null());
            close_diagnostics(&mut d);
            assert_eq!(
                type_bridge_staged_transaction_commit(tx, &mut d),
                Status::Ok
            );
            type_bridge_staged_transaction_close(&mut tx);
            let mut again = ptr::null_mut();
            for out in [&mut result, &mut again] {
                assert_eq!(
                    type_bridge_staged_step_rows(pending, out, &mut d),
                    Status::Ok
                );
            }
            type_bridge_staged_step_free(&mut pending);
            assert!(std::sync::Arc::ptr_eq(&(*result).state, &(*again).state));
            for out in [&mut direct, &mut result, &mut again] {
                let mut count = 0;
                assert_eq!(
                    type_bridge_rows_result_count(*out, &mut count, &mut d),
                    Status::Ok
                );
                assert_eq!(count, 1);
                match case {
                    "count" | "reduce" => {
                        let mut n = 0;
                        assert_eq!(
                            type_bridge_rows_result_integer_64(*out, 0, 0, &mut n, &mut d),
                            Status::Ok
                        );
                        assert_eq!(n, 1);
                    }
                    "exists" => {
                        let mut yes = false;
                        assert_eq!(
                            type_bridge_rows_result_bool(*out, 0, 0, &mut yes, &mut d),
                            Status::Ok
                        );
                        assert!(yes);
                    }
                    _ => {
                        let mut name = ptr::null();
                        assert_eq!(
                            type_bridge_rows_result_string(*out, 0, 0, &mut name, &mut d),
                            Status::Ok
                        );
                        assert_eq!(std::ffi::CStr::from_ptr(name).to_bytes(), b"Ada");
                    }
                }
                type_bridge_rows_result_free(out);
            }
        }
    }
}

#[test]
fn stage_refusals_and_rollback_publish_no_rows() {
    let f = fixture(vec![], COMMIT_SUCCESS);
    let mut tx = open(&f.database);
    let (mut pending, mut d) = (ptr::dangling_mut(), ptr::null_mut());
    // SAFETY: each refused call uses live inputs and disjoint slots.
    unsafe {
        for (mut statement, kind) in [
            (people(&f.package), u32::MAX),
            (delete_people(&f.package), TYPE_BRIDGE_PLAN_STEP_COUNT),
            (people(&package("foreign")), TYPE_BRIDGE_PLAN_STEP_ROWS),
        ] {
            assert_ne!(
                type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *statement.0,
                    &statement.1,
                    1,
                    kind,
                    &mut pending,
                    &mut d
                ),
                Status::Ok
            );
            assert!(pending.is_null());
            close_diagnostics(&mut d);
        }
        pending = stage_count(tx, &mut people(&f.package));
        assert_eq!(type_bridge_staged_transaction_rollback(tx), Status::Ok);
        let mut rows = ptr::dangling_mut();
        assert_eq!(
            type_bridge_staged_step_rows(pending, &mut rows, &mut d),
            Status::ExecutionFailed
        );
        assert!(rows.is_null());
        assert_eq!(code(d), "transaction_rolled_back");
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut tx);
    }
    assert!(f.state.opened_transactions().is_empty());
}

#[test]
fn staged_reads_inherit_limits_and_retain_cancellation_after_handle_close() {
    for case in ["statements", "items", "cancel"] {
        let f = fixture(vec![names(1)], COMMIT_SUCCESS);
        let (mut token, mut db, mut d) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
        // SAFETY: the transaction retains the connection and cancellation while owners close.
        unsafe {
            if case == "cancel" {
                assert_eq!(type_bridge_cancellation_open(&mut token), Status::Ok);
                assert_eq!(
                    type_bridge_database_with_cancellation(&*f.database, token, &mut db, &mut d),
                    Status::Ok
                );
            } else {
                let mut limits = Limits::default();
                if case == "items" {
                    limits.items = 0;
                } else {
                    limits.statements = Some(0);
                }
                db = derived(&f.database, limits);
            }
            let mut tx = open(&*db);
            let mut pending = stage_count(tx, &mut people(&f.package));
            assert_eq!(type_bridge_database_close(&mut db, &mut d), Status::InUse);
            close_diagnostics(&mut d);
            if case == "cancel" {
                assert_eq!(type_bridge_cancellation_request(token), Status::Ok);
                assert_eq!(type_bridge_cancellation_close(&mut token), Status::Ok);
            }
            let status = type_bridge_staged_transaction_commit(tx, &mut d);
            assert!(!d.is_null(), "{status:?}");
            let message = code(d);
            if case == "cancel" {
                assert_eq!(status, Status::Cancelled);
                assert_eq!(message, "provider_cancelled");
            } else {
                assert_eq!(status, Status::ResourceLimit);
                assert_eq!(
                    message,
                    if case == "items" {
                        ErrorCode::QUERY_REMOTE_LIMITS
                    } else {
                        ErrorCode::STATEMENT_COUNT_LIMIT
                    }
                    .as_str()
                );
            }
            assert_eq!(read_count(pending), Err(Status::ExecutionFailed));
            type_bridge_staged_step_free(&mut pending);
            type_bridge_staged_transaction_close(&mut tx);
            assert_eq!(type_bridge_database_close(&mut db, &mut d), Status::Ok);
        }
    }
}

#[test]
fn provider_failure_beats_close_failure_and_allows_reuse() {
    let p = package("closefailure");
    let db = mock::fake_database_with_close_failure(&p, true);
    assert_eq!(
        read(
            &db.value,
            people(&p),
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            Status::ExecutionFailed
        ),
        "provider_operation_failed"
    );
    assert_eq!(db.events.closes.load(Ordering::Acquire), 1);
    let f = fixture(vec![Response::Error, names(1)], COMMIT_SUCCESS);
    let mut tx = open(&f.database);
    // SAFETY: both commits use the same retained owner and fresh pending handles.
    unsafe {
        for expected in [Status::ExecutionFailed, Status::Ok] {
            let mut d = ptr::null_mut();
            let mut pending = stage_count(tx, &mut people(&f.package));
            assert_eq!(type_bridge_staged_transaction_commit(tx, &mut d), expected);
            if expected == Status::Ok {
                assert_eq!(read_count(pending), Ok(1));
            } else {
                assert_eq!(code(d), "provider_operation_failed");
            }
            type_bridge_staged_step_free(&mut pending);
        }
        type_bridge_staged_transaction_close(&mut tx);
    }
    assert_eq!(f.state.query_count(), 2);
    assert_eq!(f.state.closes.load(Ordering::Acquire), 2);
}

#[test]
fn step_execution_cannot_widen_a_database_statement_ceiling() {
    let f = fixture_with_answer_ceiling(
        vec![],
        COMMIT_SUCCESS,
        Some(Limits {
            statements: Some(0),
            ..Default::default()
        }),
    );
    let mut child = derived(&f.database, Limits::default());
    // SAFETY: child stays live for both execution paths.
    unsafe {
        let db = &*child;
        let expected = ErrorCode::STATEMENT_COUNT_LIMIT.as_str();
        assert_eq!(
            read(
                db,
                people(&f.package),
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                Status::ResourceLimit
            ),
            expected
        );
        let mut tx = open(db);
        let mut pending = stage_count(tx, &mut people(&f.package));
        let mut d = ptr::null_mut();
        assert_eq!(
            type_bridge_staged_transaction_commit(tx, &mut d),
            Status::ResourceLimit
        );
        assert_eq!(code(d), expected);
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut tx);
        assert_eq!(type_bridge_database_close(&mut child, &mut d), Status::Ok);
    }
    assert!(f.state.opened_transactions().is_empty());
}

#[test]
fn immediate_reads_obey_both_orm_and_derived_item_ceilings() {
    let one = Limits {
        items: 1,
        ..Default::default()
    };
    let unlimited = Limits {
        timeout_milliseconds: QueryTimeout::NONE,
        ..Default::default()
    };
    let mut refusals = Vec::new();
    for (ceiling, requested, status) in [
        (None, Limits::default(), Status::Ok),
        (None, one, Status::ResourceLimit),
        (None, unlimited, Status::Ok),
        (Some(one), Limits::default(), Status::ResourceLimit),
        (Some(unlimited), Limits::default(), Status::Ok),
    ] {
        let f = fixture_with_answer_ceiling(vec![names(2)], COMMIT_SUCCESS, ceiling);
        let mut db = derived(&f.database, requested);
        // SAFETY: one derived database with one exclusive close.
        unsafe {
            let message = read(
                &*db,
                identifiers(&f.package).0,
                TYPE_BRIDGE_PLAN_STEP_ROWS,
                status,
            );
            if status != Status::Ok {
                refusals.push(message);
            }
            let mut d = ptr::null_mut();
            assert_eq!(type_bridge_database_close(&mut db, &mut d), Status::Ok);
        }
        assert_eq!(f.state.opened_transactions().len(), 1);
    }
    assert!(!refusals[0].is_empty());
    assert_eq!(refusals[0], refusals[1]);
}

#[test]
fn step_predispatch_fences_limits_kind_cancellation_and_package_identity() {
    let f = fixture(vec![names(1)], COMMIT_SUCCESS);
    let mut invalid = limits_descriptor(Limits::default());
    invalid.reserved[0] = 1;
    let (mut db, mut token, mut d) = (ptr::dangling_mut(), ptr::null_mut(), ptr::null_mut());
    // SAFETY: derived handles are released before the fixture.
    unsafe {
        assert_eq!(
            type_bridge_database_with_limits(&*f.database, &invalid, &mut db, &mut d),
            Status::InvalidArgument
        );
        assert!(db.is_null());
        assert_eq!(code(d), "c_query_execution_limits_invalid");
        assert_eq!(type_bridge_cancellation_open(&mut token), Status::Ok);
        assert_eq!(type_bridge_cancellation_request(token), Status::Ok);
        assert_eq!(
            type_bridge_database_with_cancellation(&*f.database, token, &mut db, &mut d),
            Status::Ok
        );
        assert_eq!(
            read(
                &*db,
                people(&f.package),
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                Status::Cancelled
            ),
            "provider_cancelled"
        );
        assert_eq!(type_bridge_database_close(&mut db, &mut d), Status::Ok);
        assert_eq!(type_bridge_cancellation_close(&mut token), Status::Ok);
    }
    assert_eq!(
        read(
            &f.database,
            delete_people(&f.package),
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            Status::InvalidArgument
        ),
        "staged_read_only"
    );
    assert_eq!(
        read(
            &f.database,
            people(&package("otherprefix")),
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            Status::ExecutionFailed
        ),
        "generated_token_package_mismatch"
    );
    assert!(f.state.opened_transactions().is_empty());
    // An equivalent re-open has the same semantic and projection fingerprints.
    read(
        &f.database,
        people(&package("entitycrud")),
        TYPE_BRIDGE_PLAN_STEP_COUNT,
        Status::Ok,
    );
    assert_eq!(f.state.opened_transactions().len(), 1);
    assert_eq!(f.state.closes.load(Ordering::Acquire), 1);
}

#[test]
fn step_outputs_cannot_alias_target_version_even_through_a_transaction() {
    let f = fixture(vec![], COMMIT_SUCCESS);
    let mut view = byte_view(&[]);
    let (mut b, step) = people(&f.package);
    let mut tx = open(&f.database);
    let mut d = ptr::dangling_mut();
    // SAFETY: hostile slots into the live version must not be written.
    unsafe {
        assert_eq!(
            type_bridge_database_server_version(&*f.database, &mut view),
            Status::Ok
        );
        assert!(!view.data.is_null());
        let expected = std::slice::from_raw_parts(view.data, view.length).to_vec();
        let alias = view.data.cast_mut();
        assert_eq!(
            type_bridge_database_read(
                &*f.database,
                &mut *b,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                alias.cast(),
                &mut d
            ),
            Status::InvalidArgument
        );
        assert_eq!(d, ptr::dangling_mut());
        assert_eq!(
            type_bridge_staged_transaction_stage_step(
                tx,
                &mut *b,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                alias.cast(),
                &mut d
            ),
            Status::InvalidArgument
        );
        assert_eq!(d, ptr::dangling_mut());
        assert_eq!(std::slice::from_raw_parts(view.data, view.length), expected);
        type_bridge_staged_transaction_close(&mut tx);
    }
    assert!(f.state.opened_transactions().is_empty());
}

#[test]
fn step_deadline_and_cooperative_cancellation_keep_distinct_statuses() {
    let f = fixture(vec![Response::Pending, Response::Pending], COMMIT_SUCCESS);
    let mut db = derived(
        &f.database,
        Limits {
            timeout_milliseconds: QueryTimeout::from_milliseconds(50),
            ..Default::default()
        },
    );
    let (mut token, mut d) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: live deadlines and cancellation; the requester holds a cloned signal.
    unsafe {
        assert_eq!(
            read(
                &*db,
                people(&f.package),
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                Status::ResourceLimit
            ),
            "transaction_deadline_exceeded"
        );
        assert_eq!(type_bridge_database_close(&mut db, &mut d), Status::Ok);
        assert_eq!(type_bridge_cancellation_open(&mut token), Status::Ok);
        assert_eq!(
            type_bridge_database_with_cancellation(&*f.database, token, &mut db, &mut d),
            Status::Ok
        );
        let signal = (*token).answer_cancellation();
        let state = f.state.clone();
        let requester = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            while state.query_count() != 2 {
                assert!(start.elapsed().as_secs() < 10);
                std::thread::yield_now();
            }
            signal.cancel();
        });
        assert_eq!(
            read(
                &*db,
                people(&f.package),
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                Status::Cancelled
            ),
            "provider_cancelled"
        );
        requester.join().unwrap();
        assert_eq!(type_bridge_database_close(&mut db, &mut d), Status::Ok);
        assert_eq!(type_bridge_cancellation_close(&mut token), Status::Ok);
        let opening = mock::fake_database_with_pending_open(&f.package);
        assert_eq!(type_bridge_cancellation_open(&mut token), Status::Ok);
        assert_eq!(
            type_bridge_database_with_cancellation(&*opening.value, token, &mut db, &mut d),
            Status::Ok
        );
        let requester = mock::request_cancellation_after_pending(token, opening.events.clone());
        assert_eq!(
            read(
                &*db,
                people(&f.package),
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                Status::Cancelled
            ),
            "provider_cancelled"
        );
        assert_eq!(requester.join().unwrap(), Status::Ok);
        assert_eq!(opening.events.queries.load(Ordering::Acquire), 0);
        assert_eq!(type_bridge_database_close(&mut db, &mut d), Status::Ok);
        assert_eq!(type_bridge_cancellation_close(&mut token), Status::Ok);
    }
    assert_eq!(f.state.drops.load(Ordering::Acquire), 2);
}

#[test]
fn panicking_step_reads_drop_the_provider_and_poison_explicit_handles() {
    let f = fixture(
        vec![Response::Panic, Response::Panic, names(1)],
        COMMIT_SUCCESS,
    );
    assert_eq!(
        read(
            &f.database,
            people(&f.package),
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            Status::Panic
        ),
        ""
    );
    assert_eq!(f.state.drops.load(Ordering::Acquire), 1);
    let mut tx = open(&f.database);
    let mut pending = stage_count(tx, &mut people(&f.package));
    let mut d = ptr::dangling_mut();
    // SAFETY: each commit and rollback exclusively borrows the same live transaction.
    unsafe {
        assert_eq!(
            type_bridge_staged_transaction_commit(tx, &mut d),
            Status::Panic
        );
        assert!(d.is_null());
        assert_eq!(read_count(pending), Err(Status::ExecutionFailed));
        type_bridge_staged_step_free(&mut pending);
        assert_eq!(f.state.drops.load(Ordering::Acquire), 2);
        assert_eq!(
            type_bridge_staged_transaction_commit(tx, &mut d),
            Status::ExecutionFailed
        );
        close_diagnostics(&mut d);
        assert_eq!(f.state.query_count(), 2);
        assert_eq!(type_bridge_staged_transaction_rollback(tx), Status::Ok);
        pending = stage_count(tx, &mut people(&f.package));
        assert_eq!(
            type_bridge_staged_transaction_commit(tx, &mut d),
            Status::Ok
        );
        assert_eq!(read_count(pending), Ok(1));
        type_bridge_staged_step_free(&mut pending);
        type_bridge_staged_transaction_close(&mut tx);
    }
    assert_eq!(f.state.drops.load(Ordering::Acquire), 3);
}

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
))]
mod layout {
    use super::*;
    use crate::abi::TypeBridgeSchemaPackage;
    use crate::plan_builder::context::*;
    use crate::plan_builder::idioms::*;
    use crate::plan_builder::{TypeBridgePlanBuilder, type_bridge_plan_builder_free};
    use crate::query::TypeBridgeQueryLimitOverrideV1;
    use type_bridge_contract::id::{TypeId, TypeKind};

    fn limit(name: &'static str, value: u64) -> TypeBridgeQueryLimitOverrideV1 {
        TypeBridgeQueryLimitOverrideV1 {
            name: name.as_ptr(),
            name_length: name.len(),
            value,
        }
    }

    fn builder(
        package: &TypeBridgeSchemaPackage,
        limits: Option<&[TypeBridgeQueryLimitOverrideV1]>,
        status: Status,
    ) -> *mut TypeBridgePlanBuilder {
        let digest = type_bridge_contract::projection::c_view::CViewLayouts::for_projection(
            &package.state()._projection,
        )
        .unwrap()
        .digest();
        let options = TypeBridgePlanOptionsV1 {
            struct_size: size_of::<TypeBridgePlanOptionsV1>() as u32,
            version: 1,
            query_limits: limits.map_or(ptr::null(), <[TypeBridgeQueryLimitOverrideV1]>::as_ptr),
            query_limit_count: limits.map_or(1, <[TypeBridgeQueryLimitOverrideV1]>::len),
            reserved: [0; 4],
        };
        let (mut b, mut d) = (ptr::dangling_mut(), ptr::null_mut());
        // SAFETY: inputs outlive this call, including nested override names.
        unsafe {
            assert_eq!(
                type_bridge_plan_builder_new_with_layout(
                    package,
                    &options,
                    byte_view(&digest),
                    &mut b,
                    &mut d
                ),
                status
            );
        }
        if limits.is_none() {
            assert_eq!(b, ptr::dangling_mut());
        } else {
            assert_eq!(b.is_null(), status != Status::Ok);
        }
        close_diagnostics(&mut d);
        b
    }

    #[test]
    fn step_query_limits_are_admitted_or_open_nothing() {
        let p = package("querylimits");
        for refused in [
            vec![limit("made_up", 1)],
            vec![limit("boolean_terms", 0)],
            vec![limit("canonical_depth", 1000)],
            vec![limit("boolean_terms", 4), limit("boolean_terms", 8)],
        ] {
            builder(&p, Some(&refused), Status::InvalidArgument);
        }
        builder(&p, None, Status::InvalidArgument);
    }

    /// A limit one side leaves unset does not count as its default.
    #[test]
    fn plan_and_connection_limits_merge_limit_by_limit() {
        let named = |limits: &[(&'static str, u64)]| {
            let entries: Vec<_> = limits
                .iter()
                .map(|(name, value)| limit(name, *value))
                .collect();
            // SAFETY: the entries and their static names outlive the call.
            unsafe { crate::query::query_limits_from_overrides(entries.as_ptr(), entries.len()) }
                .unwrap()
        };
        let expected = |limits: &[(&str, u64)]| {
            type_bridge_contract::limits::QueryLimits::from_overrides(limits.iter().copied())
                .unwrap()
        };
        for (plan, connection, merged) in [
            (&[][..], &[][..], &[][..]),
            (
                &[("selected_slots", 65)],
                &[("boolean_terms", 512)],
                &[("selected_slots", 65), ("boolean_terms", 512)],
            ),
            (
                &[("boolean_terms", 512)],
                &[("selected_slots", 64)],
                &[("selected_slots", 64), ("boolean_terms", 512)],
            ),
            (
                &[("boolean_terms", 512)],
                &[("boolean_terms", 256)],
                &[("boolean_terms", 256)],
            ),
            (
                &[("boolean_terms", 512)],
                &[("boolean_terms", 1024)],
                &[("boolean_terms", 512)],
            ),
            (
                &[("boolean_terms", 8)],
                &[("selected_slots", 64)],
                &[("boolean_terms", 8), ("selected_slots", 64)],
            ),
        ] {
            let (plan, connection) = (named(plan), named(connection));
            assert_eq!(plan.resolved_with(&connection), expected(merged));
            assert_eq!(connection.resolved_with(&plan), expected(merged));
        }
    }

    #[test]
    fn lowered_step_boolean_limit_refuses_what_the_default_accepts() {
        let p = package("booleanlimits");
        let id = TypeId::new(TypeKind::Entity, "person").unwrap();
        let index = p.state()._projection.models()[&id]
            .query_tokens()
            .fields()
            .keys()
            .position(|key| key.attribute().label().as_str() == "identifier")
            .unwrap();
        let token = model_token(&p, id);
        for tight in [false, true] {
            let limits = [limit("boolean_terms", 1)];
            let mut b = builder(&p, Some(if tight { &limits } else { &[] }), Status::Ok);
            let (mut model, mut thing, mut step) = (0, 0, TypeBridgePlanStep::default());
            let (mut bytes, mut d) = (ptr::null_mut(), ptr::null_mut());
            // SAFETY: live builder, descriptors and literal storage through recording.
            unsafe {
                assert_eq!(
                    type_bridge_plan_builder_type_token(b, &token, byte_view(b"open"), &mut model),
                    Status::Ok
                );
                let field = type_bridge_plan_builder_model_field(b, token.ordinal, index as u32);
                assert_eq!(
                    type_bridge_plan_step_thing(b, TYPE_BRIDGE_PLAN_STEP_EXACT, model, &mut thing),
                    Status::Ok
                );
                for text in [b"Ada", b"Bob"] {
                    let condition = type_bridge_plan_string_eq(
                        type_bridge_plan_string_step_field(b, thing, field),
                        type_bridge_plan_string_literal(byte_view(text)),
                    );
                    assert_eq!(
                        type_bridge_plan_step_thing_and(b, thing, condition, &mut thing),
                        Status::Ok
                    );
                }
                assert_eq!(type_bridge_plan_step_of(b, thing, &mut step), Status::Ok);
                let status = type_bridge_plan_step_plan_bytes(
                    b,
                    &step,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut bytes,
                    &mut d,
                );
                if tight {
                    assert_eq!(status, Status::ResourceLimit);
                    assert!(bytes.is_null());
                    // The refusal says which limit it hit, how high it is and who set it.
                    let text = String::from_utf8(mock::diagnostic_visible_text(d)).unwrap();
                    for part in ["limitboolean_terms", "maximum", "sourceconfigured"] {
                        assert!(text.contains(part), "{part}: {text}");
                    }
                    assert_eq!(code(d), "query_plan_write_term_limit");
                } else {
                    assert_eq!(status, Status::Ok);
                    assert!(!bytes.is_null());
                    crate::canonical_archive::type_bridge_canonical_bytes_close(&mut bytes);
                }
                type_bridge_plan_builder_free(&mut b);
            }
        }
    }
}
