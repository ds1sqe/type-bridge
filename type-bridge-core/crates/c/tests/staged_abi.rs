use std::fs;
use std::path::Path;
use std::process::Command;

#[path = "support/temp.rs"]
mod temp;
use temp::TempDirectory;

/// A strict C17 and C++17 consumer of the staged surface: exact prototypes
/// through typed function pointers, and the call sequences of a reusable
/// transaction staging step statements (stage, commit and read; rollback
/// then commit; commit then stage again). The fake-provider unit tests in
/// `src/staged.rs` and `src/plan_builder/steps.rs` run them.
const STAGED_CONSUMER: &str = r#"#include <stddef.h>
#include <stdint.h>

#include <typebridge/type_bridge.h>

#ifdef __cplusplus
#define STAGED_STATIC_ASSERT(value, message) static_assert(value, message)
#else
#define STAGED_STATIC_ASSERT(value, message) _Static_assert(value, message)
#endif

STAGED_STATIC_ASSERT(TYPE_BRIDGE_C_ABI_MAJOR == 3u, "staged ABI major drifted");
STAGED_STATIC_ASSERT(TYPE_BRIDGE_C_ABI_MINOR == 0u, "staged ABI minor drifted");
STAGED_STATIC_ASSERT(TYPE_BRIDGE_TRANSACTION_READ == 1u, "read kind drifted");
STAGED_STATIC_ASSERT(TYPE_BRIDGE_TRANSACTION_WRITE == 2u, "write kind drifted");
/* The typed failure view matches the Rust layout on 64-bit targets. */
STAGED_STATIC_ASSERT(sizeof(void *) != 8 ||
                         sizeof(type_bridge_execution_failure_v1_t) == 80,
                     "failure view size drifted");
STAGED_STATIC_ASSERT(offsetof(type_bridge_execution_failure_v1_t, retry_safe) == 24,
                     "failure retry_safe offset drifted");
STAGED_STATIC_ASSERT(offsetof(type_bridge_execution_failure_v1_t, op_index) == 28,
                     "failure op_index offset drifted");
STAGED_STATIC_ASSERT(offsetof(type_bridge_execution_failure_v1_t, code) == 32,
                     "failure code offset drifted");
STAGED_STATIC_ASSERT(sizeof(void *) != 8 ||
                         offsetof(type_bridge_execution_failure_v1_t, reserved) == 48,
                     "failure reserved offset drifted");
STAGED_STATIC_ASSERT(TYPE_BRIDGE_FAILURE_OUTCOME_REJECTED == 1u &&
                         TYPE_BRIDGE_FAILURE_OUTCOME_INDETERMINATE == 2u,
                     "failure outcomes drifted");
STAGED_STATIC_ASSERT(TYPE_BRIDGE_FAILURE_REASON_CONFLICT == 1u &&
                         TYPE_BRIDGE_FAILURE_REASON_OTHER == 5u,
                     "failure reasons drifted");
STAGED_STATIC_ASSERT(TYPE_BRIDGE_FAILURE_LOCK_EXCLUSIVE == 1u &&
                         TYPE_BRIDGE_FAILURE_LOCK_UNKNOWN == 4u,
                     "failure lock kinds drifted");
STAGED_STATIC_ASSERT(TYPE_BRIDGE_FAILURE_ANNOTATION_DISTINCT == 5u &&
                         TYPE_BRIDGE_FAILURE_ANNOTATION_UNKNOWN == 6u,
                     "failure annotations drifted");

typedef type_bridge_status_t (TYPE_BRIDGE_CALL *transaction_fn)(
    const type_bridge_database_t *, uint32_t,
    type_bridge_staged_transaction_t **,
    type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *proxy_transaction_fn)(
    const type_bridge_proxy_connection_t *, uint32_t,
    type_bridge_staged_transaction_t **,
    type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *stage_step_fn)(
    type_bridge_staged_transaction_t *, type_bridge_plan_builder_t *,
    const tb_step_t *, size_t, uint32_t, type_bridge_staged_step_t **,
    type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *commit_fn)(
    type_bridge_staged_transaction_t *, type_bridge_execution_diagnostics_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *rollback_fn)(
    type_bridge_staged_transaction_t *);
typedef void (TYPE_BRIDGE_CALL *close_fn)(type_bridge_staged_transaction_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *step_rows_fn)(
    const type_bridge_staged_step_t *, type_bridge_rows_result_t **,
    type_bridge_execution_diagnostics_t **);
typedef void (TYPE_BRIDGE_CALL *step_free_fn)(type_bridge_staged_step_t **);
typedef type_bridge_status_t (TYPE_BRIDGE_CALL *failure_get_fn)(
    const type_bridge_execution_diagnostics_t *, size_t,
    type_bridge_execution_failure_v1_t *);

void staged_prototypes(void);
void staged_prototypes(void) {
  transaction_fn transaction = &type_bridge_database_transaction;
  proxy_transaction_fn proxy_transaction = &type_bridge_proxy_connection_transaction;
  stage_step_fn stage_step = &type_bridge_staged_transaction_stage_step;
  commit_fn commit = &type_bridge_staged_transaction_commit;
  rollback_fn rollback = &type_bridge_staged_transaction_rollback;
  close_fn close = &type_bridge_staged_transaction_close;
  step_rows_fn step_rows = &type_bridge_staged_step_rows;
  step_free_fn step_free = &type_bridge_staged_step_free;
  failure_get_fn failure_get = &type_bridge_execution_diagnostics_failure_get_v1;
  (void)transaction;
  (void)proxy_transaction;
  (void)stage_step;
  (void)commit;
  (void)rollback;
  (void)close;
  (void)step_rows;
  (void)step_free;
  (void)failure_get;
}

/* Stage a counted statement, commit and read its count. */
int staged_consume(const type_bridge_database_t *database,
                   type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                   size_t count, size_t *out_rows);
int staged_consume(const type_bridge_database_t *database,
                   type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                   size_t count, size_t *out_rows) {
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  int result = 1;

  if (type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE,
                                       &transaction, &diagnostics) !=
          TYPE_BRIDGE_STATUS_OK ||
      type_bridge_staged_transaction_stage_step(transaction, plan, steps, count,
                                                TYPE_BRIDGE_PLAN_STEP_COUNT, &staged,
                                                &diagnostics) != TYPE_BRIDGE_STATUS_OK ||
      type_bridge_staged_transaction_commit(transaction, &diagnostics) !=
          TYPE_BRIDGE_STATUS_OK ||
      type_bridge_staged_step_rows(staged, &rows, &diagnostics) !=
          TYPE_BRIDGE_STATUS_OK) {
    goto done;
  }
  if (type_bridge_rows_result_count(rows, out_rows, &diagnostics) == TYPE_BRIDGE_STATUS_OK) {
    result = 0;
  }

done:
  type_bridge_rows_result_free(&rows);
  type_bridge_staged_step_free(&staged);
  type_bridge_staged_transaction_close(&transaction);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return result;
}

/* One handle across a rollback: stage, roll back, stage again and commit.
 * The rolled-back statement answers no rows. */
int staged_rollback_then_commit(type_bridge_staged_transaction_t *transaction,
                                type_bridge_plan_builder_t *plan,
                                tb_step_t ghost, tb_step_t kept);
int staged_rollback_then_commit(type_bridge_staged_transaction_t *transaction,
                                type_bridge_plan_builder_t *plan,
                                tb_step_t ghost, tb_step_t kept) {
  type_bridge_staged_step_t *discarded = NULL;
  type_bridge_staged_step_t *staged = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  int result = 1;

  if (type_bridge_staged_transaction_stage_step(transaction, plan, &ghost, 1u,
                                                TYPE_BRIDGE_PLAN_STEP_ROWS, &discarded,
                                                &diagnostics) != TYPE_BRIDGE_STATUS_OK ||
      type_bridge_staged_transaction_rollback(transaction) != TYPE_BRIDGE_STATUS_OK ||
      type_bridge_staged_step_rows(discarded, &rows, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK) {
    goto done;
  }
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  if (type_bridge_staged_transaction_stage_step(transaction, plan, &kept, 1u,
                                                TYPE_BRIDGE_PLAN_STEP_ROWS, &staged,
                                                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
      type_bridge_staged_transaction_commit(transaction, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK &&
      type_bridge_staged_step_rows(staged, &rows, &diagnostics) == TYPE_BRIDGE_STATUS_OK) {
    result = 0;
  }

done:
  type_bridge_rows_result_free(&rows);
  type_bridge_staged_step_free(&discarded);
  type_bridge_staged_step_free(&staged);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return result;
}

/* One handle across two commits: the second stages after the first commits. */
int staged_commit_then_stage_again(type_bridge_staged_transaction_t *transaction,
                                   type_bridge_plan_builder_t *plan, tb_step_t step);
int staged_commit_then_stage_again(type_bridge_staged_transaction_t *transaction,
                                   type_bridge_plan_builder_t *plan, tb_step_t step) {
  type_bridge_staged_step_t *first = NULL;
  type_bridge_staged_step_t *second = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  int result = 1;

  if (type_bridge_staged_transaction_stage_step(transaction, plan, &step, 1u,
                                                TYPE_BRIDGE_PLAN_STEP_ROWS, &first,
                                                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
      type_bridge_staged_transaction_commit(transaction, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK &&
      type_bridge_staged_transaction_stage_step(transaction, plan, &step, 1u,
                                                TYPE_BRIDGE_PLAN_STEP_ROWS, &second,
                                                &diagnostics) == TYPE_BRIDGE_STATUS_OK &&
      type_bridge_staged_transaction_commit(transaction, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK) {
    result = 0;
  }
  type_bridge_staged_step_free(&first);
  type_bridge_staged_step_free(&second);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return result;
}
"#;

#[test]
fn staged_abi_compiles_under_strict_c17_and_cpp17() {
    let stage = TempDirectory::new("staged_abi");
    let include = Path::new(env!("CARGO_MANIFEST_DIR")).join("include");
    let source = stage.path().join("staged-abi.c");
    fs::write(&source, STAGED_CONSUMER).expect("staged ABI probe is written");

    #[cfg(not(windows))]
    let compilers: &[(&str, &str, &str, &str)] = if cfg!(target_os = "macos") {
        &[
            ("clang", "c17", "c", "clang C17"),
            ("clang++", "c++17", "c++", "clang++ C++17"),
        ]
    } else {
        &[
            ("gcc", "c17", "c", "gcc C17"),
            ("clang", "c17", "c", "clang C17"),
            ("g++", "c++17", "c++", "g++ C++17"),
            ("clang++", "c++17", "c++", "clang++ C++17"),
        ]
    };

    #[cfg(not(windows))]
    for &(compiler, standard, language, label) in compilers {
        let object = stage
            .path()
            .join(format!("staged-abi-{compiler}-{standard}.o"));
        let output = Command::new(compiler)
            .arg(format!("-std={standard}"))
            .args(["-Wall", "-Wextra", "-Werror", "-pedantic-errors", "-c"])
            .args(["-x", language])
            .arg("-I")
            .arg(&include)
            .arg(&source)
            .arg("-o")
            .arg(&object)
            .output()
            .unwrap_or_else(|error| {
                panic!("required {label} compiler is unavailable or failed to launch: {error}")
            });
        assert!(
            output.status.success(),
            "{label} rejected the staged ABI probe:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }

    #[cfg(windows)]
    for (index, (compiler, standard, language, label)) in [
        ("cl", "/std:c17", "/TC", "MSVC C17"),
        ("cl", "/std:c++17", "/TP", "MSVC C++17"),
        ("clang-cl", "/std:c17", "/TC", "clang-cl C17"),
        ("clang-cl", "/std:c++17", "/TP", "clang-cl C++17"),
    ]
    .into_iter()
    .enumerate()
    {
        let object = stage.path().join(format!("staged-abi-{index}.obj"));
        let output = Command::new(compiler)
            .args(["/nologo", standard, language, "/W4", "/WX", "/c"])
            .arg(format!("/I{}", include.display()))
            .arg(&source)
            .arg(format!("/Fo{}", object.display()))
            .current_dir(stage.path())
            .output()
            .unwrap_or_else(|error| {
                panic!("required {label} compiler is unavailable or failed to launch: {error}")
            });
        assert!(
            output.status.success(),
            "{label} rejected the staged ABI probe:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}
