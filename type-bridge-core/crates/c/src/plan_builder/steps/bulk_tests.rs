use super::*;
use crate::plan_builder::idioms::*;
use crate::plan_results::rows::{type_bridge_rows_result_free, type_bridge_rows_result_integer_64};
use crate::staged::*;
use crate::test_support::{
    COMMIT_SUCCESS, Response, byte_view, close_diagnostics, fixture, package,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, TransactionOps};
use type_bridge_orm::{OrmError, TxType};

fn string(builder: &mut TypeBridgePlanBuilder, text: &str) -> u32 {
    let mut value = u32::MAX;
    let literal = type_bridge_plan_string_literal(byte_view(text.as_bytes()));
    // SAFETY: the text and builder live through conversion.
    assert_eq!(
        unsafe { type_bridge_plan_string_step_value(builder, literal, &mut value) },
        TypeBridgeStatus::Ok
    );
    value
}

fn insert_rows(
    builder: &mut TypeBridgePlanBuilder,
    model: u32,
    fields: &[u32],
    values: &[u32],
) -> TypeBridgePlanStep {
    assert_eq!(values.len() % fields.len(), 0);
    let mut step = TypeBridgePlanStep::default();
    // SAFETY: the value matrix has one cell per field in every row.
    assert_eq!(
        unsafe {
            type_bridge_plan_step_insert_rows(
                builder,
                model,
                0,
                fields.as_ptr(),
                fields.len(),
                values.as_ptr(),
                ptr::null(),
                0,
                ptr::null(),
                values.len() / fields.len(),
                &mut step,
            )
        },
        TypeBridgeStatus::Ok
    );
    step
}

pub(crate) fn insert_people(
    package: &TypeBridgeSchemaPackage,
    empty: bool,
) -> (Box<TypeBridgePlanBuilder>, TypeBridgePlanStep) {
    let mut b = Box::new(TypeBridgePlanBuilder::new());
    b.package = Some(Arc::clone(package.state()));
    let model = b.register_type(TYPE_BRIDGE_PLAN_THING_ENTITY, Some("person".into()));
    let fields =
        ["identifier", "department"].map(|name| b.register_field(model, Some(name.into())));
    let values = if empty {
        vec![]
    } else {
        vec![
            string(&mut b, "a"),
            TYPE_BRIDGE_PLAN_STEP_NO_VALUE,
            string(&mut b, "b"),
            string(&mut b, "x"),
        ]
    };
    let step = insert_rows(&mut b, model, &fields, &values);
    (b, step)
}

#[test]
fn empty_insert_rows_count_is_a_commit_barrier_and_obeys_write_admission() {
    for outcome in ["read", "commit", "failure", "rollback", "close"] {
        let f = fixture(
            if outcome == "failure" {
                vec![Response::Error]
            } else {
                vec![]
            },
            COMMIT_SUCCESS,
        );
        let (mut b, step) = insert_people(&f.package, true);
        let (mut tx, mut d, mut staged, mut rows) = (
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        // SAFETY: the handles remain live, each owner slot is distinct.
        unsafe {
            let kind = if outcome == "read" {
                TYPE_BRIDGE_TRANSACTION_READ
            } else {
                TYPE_BRIDGE_TRANSACTION_WRITE
            };
            assert_eq!(
                type_bridge_database_transaction(&*f.database, kind, &mut tx, &mut d),
                TypeBridgeStatus::Ok
            );
            let status = type_bridge_staged_transaction_stage_step(
                tx,
                &mut *b,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut staged,
                &mut d,
            );
            if outcome == "read" {
                assert_eq!(status, TypeBridgeStatus::InvalidArgument);
                assert!(staged.is_null());
                assert_eq!(tests::code(d), "staged_read_only");
            } else {
                assert_eq!(status, TypeBridgeStatus::Ok);
                assert_eq!(
                    type_bridge_staged_step_rows(staged, &mut rows, &mut d),
                    TypeBridgeStatus::InUse
                );
                assert!(rows.is_null());
                close_diagnostics(&mut d);
                match outcome {
                    "commit" => assert_eq!(
                        type_bridge_staged_transaction_commit(tx, &mut d),
                        TypeBridgeStatus::Ok
                    ),
                    "failure" => {
                        let (mut other, read) = tests::people(&f.package);
                        let mut failed = ptr::null_mut();
                        assert_eq!(
                            type_bridge_staged_transaction_stage_step(
                                tx,
                                &mut *other,
                                &read,
                                1,
                                TYPE_BRIDGE_PLAN_STEP_COUNT,
                                &mut failed,
                                &mut d
                            ),
                            TypeBridgeStatus::Ok
                        );
                        assert_ne!(
                            type_bridge_staged_transaction_commit(tx, &mut d),
                            TypeBridgeStatus::Ok
                        );
                        close_diagnostics(&mut d);
                        type_bridge_staged_step_free(&mut failed);
                    }
                    "rollback" => assert_eq!(
                        type_bridge_staged_transaction_rollback(tx),
                        TypeBridgeStatus::Ok
                    ),
                    "close" => type_bridge_staged_transaction_close(&mut tx),
                    _ => unreachable!(),
                }
                let status = type_bridge_staged_step_rows(staged, &mut rows, &mut d);
                if outcome == "commit" {
                    assert_eq!(status, TypeBridgeStatus::Ok);
                    let mut count = -1;
                    assert_eq!(
                        type_bridge_rows_result_integer_64(rows, 0, 0, &mut count, &mut d),
                        TypeBridgeStatus::Ok
                    );
                    assert_eq!(count, 0);
                    type_bridge_rows_result_free(&mut rows);
                } else {
                    assert_eq!(status, TypeBridgeStatus::ExecutionFailed);
                    assert!(rows.is_null());
                    close_diagnostics(&mut d);
                }
                type_bridge_staged_step_free(&mut staged);
            }
            type_bridge_staged_transaction_close(&mut tx);
        }
        assert_eq!(f.state.query_count(), usize::from(outcome == "failure"));
        assert_eq!(f.state.commits.load(Ordering::Acquire), 0);
        if outcome != "failure" {
            assert!(f.state.opened_transactions().is_empty());
        }
    }
}
struct RefuseSecondChunk {
    admissions: Arc<AtomicUsize>,
    opens: Arc<AtomicUsize>,
}
impl DriverBackend for RefuseSecondChunk {
    fn open_transaction(
        &self,
        _: &str,
        _: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        self.opens.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Err(OrmError::QueryExecution("unexpected backend open".into())) })
    }
    fn is_open(&self) -> bool {
        true
    }
    fn supports_given_rows(&self) -> bool {
        self.admissions.fetch_add(1, Ordering::Relaxed) == 0
    }
    fn server_version(&self) -> Option<type_bridge_core_lib::version::Version> {
        "3.13.6".parse().ok()
    }
}

#[test]
fn later_insert_rows_chunk_refusal_leaves_no_staged_write() {
    let package = package("atomic_chunks");
    let (mut builder, step) = insert_people(&package, false);
    assert_eq!(
        builder
            .build_statement(&[step.id], TYPE_BRIDGE_PLAN_STEP_COUNT, package.state())
            .unwrap()
            .program
            .plans()
            .len(),
        2
    );
    let admissions = Arc::new(AtomicUsize::new(0));
    let opens = Arc::new(AtomicUsize::new(0));
    let db = crate::runtime::test_orm_database(
        Box::new(RefuseSecondChunk {
            admissions: Arc::clone(&admissions),
            opens: Arc::clone(&opens),
        }),
        "atomic",
        None,
    );
    let db =
        crate::runtime::TypeBridgeDatabase::from_test_database(Arc::clone(package.state()), db);
    let (mut tx, mut diagnostics, mut pending) =
        (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    // SAFETY: all input owners remain live and every output slot is distinct.
    unsafe {
        assert_eq!(
            type_bridge_database_transaction(
                &db,
                TYPE_BRIDGE_TRANSACTION_WRITE,
                &mut tx,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        assert_ne!(
            type_bridge_staged_transaction_stage_step(
                tx,
                &mut *builder,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut pending,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        assert!(pending.is_null());
        crate::test_support::close_diagnostics(&mut diagnostics);
        assert_eq!(admissions.load(Ordering::Relaxed), 2);
        assert_eq!(
            type_bridge_staged_transaction_commit(tx, &mut diagnostics),
            TypeBridgeStatus::Ok
        );
        assert_eq!(opens.load(Ordering::Relaxed), 0);
        type_bridge_staged_transaction_close(&mut tx);
    }
}

#[test]
fn ten_thousand_step_rows_reuse_three_fields_and_literal_ids() {
    let mut b = TypeBridgePlanBuilder::new();
    let model = b.register_type(TYPE_BRIDGE_PLAN_THING_ENTITY, Some("item".into()));
    let fields =
        ["item-id", "price", "stock"].map(|name| b.register_field(model, Some(name.into())));
    let [price, stock] = [3, 10].map(|n| {
        let mut id = u32::MAX;
        // SAFETY: the literal is owned and the slots are disjoint.
        assert_eq!(
            unsafe {
                type_bridge_plan_integer_64_step_value(
                    &mut b,
                    type_bridge_plan_integer_64_literal(n),
                    &mut id,
                )
            },
            TypeBridgeStatus::Ok
        );
        id
    });
    let cells = (0..10_000)
        .flat_map(|i| [string(&mut b, &format!("I{i}")), price, stock])
        .collect::<Vec<_>>();
    let step = insert_rows(&mut b, model, &fields, &cells);
    drop(cells);
    assert!(b.error.is_none());
    assert_eq!(b.fields.len(), 3);
    assert_eq!(b.steps.values.len(), 10_002);
    assert!(b.step_of(step).unwrap().is_some());
}

#[test]
fn step_rows_distinguish_absent_empty_and_invalid_text() {
    for length in [None, Some(0), Some(1)] {
        let mut b = TypeBridgePlanBuilder::new();
        let model = b.register_type(TYPE_BRIDGE_PLAN_THING_ENTITY, Some("person".into()));
        let field = b.register_field(model, Some("department".into()));
        let mut id = TYPE_BRIDGE_PLAN_STEP_NO_VALUE;
        if let Some(length) = length {
            let literal = type_bridge_plan_string_literal(TypeBridgeByteView {
                data: ptr::null(),
                length,
            });
            // SAFETY: the parser checks null before reading the view.
            assert_eq!(
                unsafe { type_bridge_plan_string_step_value(&mut b, literal, &mut id) },
                TypeBridgeStatus::Ok
            );
        }
        let step = insert_rows(&mut b, model, &[field], &[id]);
        if length == Some(1) {
            string(&mut b, "valid");
            assert_eq!(
                b.error.unwrap().code().as_str(),
                "c_plan_builder_value_invalid"
            );
        } else {
            assert!(b.error.is_none());
            assert_eq!(b.steps.values.len(), usize::from(length.is_some()));
            assert!(b.step_of(step).unwrap().is_some());
        }
    }
}

#[test]
fn insert_rows_rejects_overflow_and_null_arrays_before_recording() {
    let mut b = TypeBridgePlanBuilder::new();
    let mut step = TypeBridgePlanStep::default();
    let fields = [0, 1];
    let values = [0, 1];
    for (fields, values, rows) in [
        (fields.as_ptr(), values.as_ptr(), usize::MAX),
        (ptr::null(), values.as_ptr(), 1),
        (fields.as_ptr(), ptr::null(), 1),
    ] {
        // SAFETY: overflowing or absent ranges are rejected before access.
        assert_eq!(
            unsafe {
                type_bridge_plan_step_insert_rows(
                    &mut b,
                    0,
                    0,
                    fields,
                    2,
                    values,
                    ptr::null(),
                    0,
                    ptr::null(),
                    rows,
                    &mut step,
                )
            },
            TypeBridgeStatus::InvalidArgument
        );
        assert!(b.error.is_none());
        assert!(b.steps.values.is_empty() && b.steps.steps.is_empty());
    }
}

fn insert_person(
    package: &TypeBridgeSchemaPackage,
) -> (Box<TypeBridgePlanBuilder>, TypeBridgePlanStep) {
    let mut b = Box::new(TypeBridgePlanBuilder::new());
    b.package = Some(Arc::clone(package.state()));
    let model = b.register_type(TYPE_BRIDGE_PLAN_THING_ENTITY, Some("person".into()));
    let field = b.register_field(model, Some("identifier".into()));
    let value = string(&mut b, "Ada");
    let mut step = TypeBridgePlanStep::default();
    let mut owner = u32::MAX;
    // SAFETY: one live field/value pair, no players, independent outputs.
    assert_eq!(
        unsafe {
            type_bridge_plan_step_insert(
                &mut *b,
                model,
                0,
                &field,
                &value,
                1,
                ptr::null(),
                ptr::null(),
                0,
                &mut step,
                &mut owner,
            )
        },
        TypeBridgeStatus::Ok
    );
    (b, step)
}

#[test]
fn step_write_errors_are_redacted_and_preserve_commit_certainty() {
    use crate::execution_diagnostic::TypeBridgeExecutionDiagnosticCategory as Category;
    use crate::test_support::{
        COMMIT_ABORTED, COMMIT_PANIC, COMMIT_UNKNOWN, diagnostic, documents,
    };
    for (commit, status, code) in [
        (
            COMMIT_SUCCESS,
            TypeBridgeStatus::ExecutionFailed,
            "provider_operation_failed",
        ),
        (
            COMMIT_ABORTED,
            TypeBridgeStatus::CommitRejected,
            "commit_definitely_aborted",
        ),
        (
            COMMIT_UNKNOWN,
            TypeBridgeStatus::CommitOutcomeUnknown,
            "commit_outcome_unknown",
        ),
        (COMMIT_PANIC, TypeBridgeStatus::Panic, ""),
    ] {
        let answers = if commit == COMMIT_SUCCESS {
            vec![Response::Error]
        } else {
            vec![documents(vec![serde_json::json!({})])]
        };
        let f = fixture(answers, commit);
        let (mut b, step) = insert_person(&f.package);
        let (mut rows, mut d) = (ptr::dangling_mut(), ptr::dangling_mut());
        // SAFETY: live handles, disjoint writable outputs, one owned diagnostic.
        unsafe {
            let actual = type_bridge_database_write(
                &*f.database,
                &mut *b,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut rows,
                &mut d,
            );
            assert_eq!(actual, status);
            assert!(rows.is_null());
            if commit == COMMIT_PANIC {
                assert!(d.is_null());
            } else {
                let (category, actual, message) = diagnostic(d);
                assert_eq!(actual, code);
                if commit != COMMIT_SUCCESS {
                    assert_eq!(category, Category::Transaction);
                }
                assert!(!message.contains("provider-secret"));
                assert!(
                    !String::from_utf8_lossy(&crate::test_support::query::diagnostic_visible_text(
                        d
                    ))
                    .contains("provider-secret")
                );
                assert!(!(*d).callback_cause().contains("provider-secret"));
                close_diagnostics(&mut d);
            }
        }
        assert_eq!(
            f.state.commits.load(Ordering::Acquire),
            usize::from(commit != COMMIT_SUCCESS)
        );
        if commit == COMMIT_SUCCESS {
            assert_eq!(f.state.rollbacks.load(Ordering::Acquire), 1);
        }
    }
}

#[test]
fn cancelling_an_in_flight_step_write_returns_no_rows_or_commit() {
    use crate::runtime::*;
    let f = fixture(vec![Response::Pending], COMMIT_SUCCESS);
    let (mut b, step) = insert_person(&f.package);
    let (mut token, mut db, mut rows, mut d) = (
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::dangling_mut(),
        ptr::null_mut(),
    );
    // SAFETY: the token stays live until the request completes.
    unsafe {
        assert_eq!(
            type_bridge_cancellation_open(&mut token),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_database_with_cancellation(&*f.database, token, &mut db, &mut d),
            TypeBridgeStatus::Ok
        );
        let state = f.state.clone();
        let signal = (*token).answer_cancellation();
        let requester = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            while state.query_count() == 0 {
                assert!(start.elapsed().as_secs() < 10);
                std::thread::yield_now();
            }
            signal.cancel();
        });
        let status = type_bridge_database_write(
            db,
            &mut *b,
            &step,
            1,
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            &mut rows,
            &mut d,
        );
        requester.join().unwrap();
        assert!(rows.is_null());
        assert_eq!(f.state.commits.load(Ordering::Acquire), 0);
        assert_eq!(f.state.query_count(), 1);
        assert_eq!(
            (status, super::tests::code(d)),
            (TypeBridgeStatus::Cancelled, "provider_cancelled".into())
        );
        assert_eq!(
            type_bridge_database_close(&mut db, &mut d),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_cancellation_close(&mut token),
            TypeBridgeStatus::Ok
        );
    }
}
