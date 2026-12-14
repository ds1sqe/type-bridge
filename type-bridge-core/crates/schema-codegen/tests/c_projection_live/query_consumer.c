/* The ABI 1.6 lanes still use the legacy authoring layers; the Models
 * runtime lanes are step statements in query_steps.c. */
#define TYPE_BRIDGE_C_LEGACY_V2 1
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <fixture/models.h>

/* These fixtures expect one root. Exercise the result owner, then its item. */
#define TEST_SINGLE_WRITE(MODEL, OP, CALL, OUT, DIAG)                           \
  ((write_status = (CALL)) != TYPE_BRIDGE_STATUS_OK ? write_status :            \
   ((write_status = MODEL##_##OP##_batch_result_item(                           \
         MODEL##_##OP##_result, (OUT), (DIAG))) != TYPE_BRIDGE_STATUS_OK ?       \
    ((void)MODEL##_##OP##_batch_result_close(&MODEL##_##OP##_result),            \
     write_status) :                                                          \
    (MODEL##_##OP##_batch_result_close(&MODEL##_##OP##_result) !=               \
         TYPE_BRIDGE_STATUS_OK ? TYPE_BRIDGE_STATUS_INVALID_ARGUMENT :         \
     (*(OUT) != NULL ? TYPE_BRIDGE_STATUS_OK : TYPE_BRIDGE_STATUS_INVALID_ARGUMENT))))


#ifdef __cplusplus
extern "C" {
#endif
type_bridge_status_t TYPE_BRIDGE_CALL query_schema_package_open_flat(
    type_bridge_schema_package_t **out_package,
    type_bridge_execution_diagnostics_t **out_diagnostics);
#ifdef __cplusplus
}
#endif

/* query_steps.c, compiled in the same language as this unit. */
int sdk_models_step_lanes(const type_bridge_database_t *database);

#define CHECK(condition)                                                       \
  do {                                                                         \
    if (!(condition)) {                                                        \
      fprintf(stderr, "ABI 1.6 successor check failed at line %d\n",           \
              __LINE__);                                                       \
      return __LINE__;                                                         \
    }                                                                          \
  } while (0)

/* Reuse one caller-owned validated argument between synchronous calls. */
static const type_bridge_iid_t *checked_iid(type_bridge_byte_view_t text,
                                          type_bridge_iid_t **owner) {
  if (type_bridge_iid_close(owner) != TYPE_BRIDGE_STATUS_OK ||
      type_bridge_iid_open(text, owner) != TYPE_BRIDGE_STATUS_OK) {
    fputs("invalid test IID argument\n", stderr);
    abort();
  }
  return *owner;
}

static type_bridge_byte_view_t view_of(const char *text) {
  type_bridge_byte_view_t view;
  view.data = (const uint8_t *)text;
  view.length = strlen(text);
  return view;
}

static int same_text(type_bridge_byte_view_t value, const char *text) {
  const size_t length = strlen(text);
  return value.length == length && value.data != NULL &&
         memcmp(value.data, text, length) == 0;
}

static int check_exact_provider_write_failure(
    const type_bridge_execution_diagnostics_t *diagnostics) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic;
  type_bridge_execution_diagnostic_path_view_v1_t path;
  type_bridge_execution_diagnostic_detail_view_v1_t detail;
  size_t count = 0u;

  memset(&diagnostic, 0, sizeof(diagnostic));
  memset(&path, 0, sizeof(path));
  memset(&detail, 0, sizeof(detail));
  CHECK(diagnostics != NULL);
  CHECK(type_bridge_execution_diagnostics_count(diagnostics, &count) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 1u);
  CHECK(type_bridge_execution_diagnostics_get_v1(
            diagnostics, 0u, &diagnostic) == TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostic.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PROVIDER);
  CHECK(same_text(diagnostic.code, "provider_operation_failed"));
  CHECK(same_text(
      diagnostic.message,
      "The database provider could not complete the requested operation"));
  CHECK(diagnostic.path_count == 1u && diagnostic.detail_count == 1u);
  CHECK(type_bridge_execution_diagnostics_path_get_v1(
            diagnostics, 0u, 0u, &path) == TYPE_BRIDGE_STATUS_OK);
  CHECK(path.kind == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_PATH_TYPE);
  CHECK(path.index == 0u && same_text(path.primary, "entity") &&
        same_text(path.secondary, "robot") && path.tertiary.length == 0u);
  CHECK(type_bridge_execution_diagnostics_detail_get_v1(
            diagnostics, 0u, 0u, &detail) == TYPE_BRIDGE_STATUS_OK);
  CHECK(detail.kind ==
        TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_PROVIDER_OPERATION);
  CHECK(same_text(detail.key, "operation") &&
        same_text(detail.primary, "write") && detail.secondary.length == 0u &&
        detail.tertiary.length == 0u && detail.quaternary.length == 0u);
  return 0;
}

static int check_exact_rollback_only(
    const type_bridge_execution_diagnostics_t *diagnostics) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic;
  size_t count = 0u;

  memset(&diagnostic, 0, sizeof(diagnostic));
  CHECK(diagnostics != NULL);
  CHECK(type_bridge_execution_diagnostics_count(diagnostics, &count) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 1u);
  CHECK(type_bridge_execution_diagnostics_get_v1(
            diagnostics, 0u, &diagnostic) == TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostic.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_TRANSACTION);
  CHECK(same_text(diagnostic.code, "transaction_rollback_only"));
  CHECK(same_text(diagnostic.message,
                  "The transaction is rollback-only and cannot be committed"));
  CHECK(diagnostic.path_count == 0u && diagnostic.detail_count == 0u);
  return 0;
}

static int copy_iid(type_bridge_byte_view_t iid, uint8_t *storage,
                    size_t capacity, size_t *out_length) {
  if (iid.data == NULL || iid.length == 0u || iid.length > capacity ||
      out_length == NULL) {
    return 0;
  }
  memcpy(storage, iid.data, iid.length);
  *out_length = iid.length;
  return 1;
}

static int
open_robot_create(const type_bridge_schema_package_t *package,
                  int64_t identifier_value, int64_t constrained_value,
                  fixture_robot_create **out_create,
                  type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_robot_id *identifier = NULL;
  fixture_val_constrained *constrained = NULL;
  fixture_robot_create_args_v1_t args;

  memset(&args, 0, sizeof(args));
  CHECK(fixture_robot_id_open(package, identifier_value, &identifier,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_open(package, constrained_value, &constrained,
                                      out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.field_robot_id = identifier;
  args.field_val_constrained = constrained;
  CHECK(fixture_robot_create_open(package, &args, out_create,
                                  out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_close(&constrained) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_id_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int
open_person_create(const type_bridge_schema_package_t *package, const char *key,
                   int nonempty, fixture_person_create **out_create,
                   type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_aliases *alias = NULL;
  const fixture_aliases *aliases[1];
  fixture_person_create_field_aliases_chunks_v1_t aliases_chunk;
  fixture_identifier *identifier = NULL;
  fixture_score *score = NULL;
  fixture_val_bool *boolean_value = NULL;
  fixture_val_constrained *constrained = NULL;
  fixture_val_date *date = NULL;
  fixture_val_datetime *datetime = NULL;
  fixture_val_datetime_tz *datetime_tz = NULL;
  fixture_val_decimal *decimal = NULL;
  fixture_val_double *double_value = NULL;
  fixture_val_duration *duration = NULL;
  fixture_person_create_args_v1_t args;

  memset(&args, 0, sizeof(args));
  memset(&aliases_chunk, 0, sizeof(aliases_chunk));
  CHECK(fixture_identifier_open(package, view_of(key), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_open(package, 30, &score, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_bool_open(package, 1u, &boolean_value, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_open(package, 30, &constrained,
                                      out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_date_open(package, view_of("2026-08-14"), &date,
                               out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_open(package, view_of("2026-08-14T09:30:00"),
                                   &datetime,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_open(
            package, view_of("2026-08-14T09:30:00Z"), &datetime_tz,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_decimal_open(package, view_of("30.5"), &decimal,
                                  out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_double_open(package, UINT64_C(0x403e800000000000),
                                 &double_value,
                                 out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_open(package, view_of("PT30S"), &duration,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  if (nonempty) {
    CHECK(fixture_aliases_open(package, view_of("unsupported"), &alias, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
    aliases[0] = alias;
    aliases_chunk.struct_size = sizeof(aliases_chunk);
    aliases_chunk.version = FIXTURE_CREATE_ARGS_VERSION;
    aliases_chunk.values = aliases;
    aliases_chunk.count = 1u;
    args.field_aliases_chunks = &aliases_chunk;
  }
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.field_identifier = identifier;
  args.field_score = score;
  args.field_val_bool = boolean_value;
  args.field_val_constrained = constrained;
  args.field_val_date = date;
  args.field_val_datetime = datetime;
  args.field_val_datetime_tz = datetime_tz;
  args.field_val_decimal = decimal;
  args.field_val_double = double_value;
  args.field_val_duration = duration;
  CHECK(fixture_person_create_open(package, &args, out_create,
                                   out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_duration_close(&duration) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_double_close(&double_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_decimal_close(&decimal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_tz_close(&datetime_tz) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_datetime_close(&datetime) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_date_close(&date) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_constrained_close(&constrained) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_val_bool_close(&boolean_value) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_score_close(&score) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  if (alias != NULL) CHECK(fixture_aliases_close(&alias) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int
open_interaction_create(const type_bridge_schema_package_t *package,
                        const char *key, type_bridge_byte_view_t target_iid,
                        fixture_interaction_create **out_create,
                        type_bridge_execution_diagnostics_t **out_diagnostics) {
  fixture_identifier *identifier = NULL;
  fixture_person_ref *reference = NULL;
  fixture_interaction_target_player *target = NULL;
  fixture_interaction_create_args_v1_t args;

  memset(&args, 0, sizeof(args));
  CHECK(fixture_identifier_open(package, view_of(key), &identifier,
                                out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_from_iid(package, target_iid, &reference,
                                    out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_target_player_from_person(
            reference, &target, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  args.struct_size = sizeof(args);
  args.version = FIXTURE_CREATE_ARGS_VERSION;
  args.field_identifier = identifier;
  args.role_target = target;
  CHECK(fixture_interaction_create_open(package, &args, out_create,
                                        out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_target_player_close(&target) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_ref_close(&reference) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_identifier_close(&identifier) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int
run_robot_batches(const type_bridge_schema_package_t *package,
                  const type_bridge_database_t *database,
                  const type_bridge_query_execution_limits_v1_t *limits,
                  type_bridge_execution_diagnostics_t **out_diagnostics) {
  type_bridge_iid_t *iid_argument = NULL;
  uint8_t insert_iid_storage[256];
  uint8_t put_iid_storage[256];
  size_t insert_iid_length = 0u;
  size_t put_iid_length = 0u;
  type_bridge_byte_view_t insert_iid;
  type_bridge_byte_view_t put_iid;
  type_bridge_byte_view_t borrowed;
  uint64_t count = 0u;
  size_t result_count = 0u;
  fixture_robot_create *create = NULL;
  fixture_robot *robot = NULL;
  fixture_robot_insert_batch_builder *insert_builder = NULL;
  fixture_robot_insert_batch *insert_batch = NULL;
  fixture_robot_insert_batch_result *insert_result = NULL;
  fixture_robot_put_batch_builder *put_builder = NULL;
  fixture_robot_put_batch *put_batch = NULL;
  fixture_robot_put_batch_result *put_result = NULL;
  fixture_robot_update_batch_builder *update_builder = NULL;
  fixture_robot_update_batch *update_batch = NULL;
  fixture_robot_update_batch_result *update_result = NULL;
  fixture_robot_delete_batch_builder *delete_builder = NULL;
  fixture_robot_delete_batch *delete_batch = NULL;
  fixture_robot_delete_batch_result *delete_result = NULL;
  type_bridge_write_transaction_t *write_transaction = NULL;

  CHECK(open_robot_create(package, 100, 10, &create, out_diagnostics) == 0);
  CHECK(fixture_robot_insert_batch_builder_open(
            package, limits, NULL, &insert_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_insert_batch_builder_add(
            insert_builder, create, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_insert_batch_builder_finish(
            &insert_builder, &insert_batch, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(insert_builder == NULL);
  CHECK(fixture_robot_database_insert_batch_execute(
            database, insert_batch, limits, NULL, &insert_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_insert_batch_result_count(insert_result, &result_count,
                                                out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_robot_insert_batch_result_thing_at(insert_result, 0u, &robot,
                                                   out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_iid(robot, &borrowed, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_iid(borrowed, insert_iid_storage, sizeof(insert_iid_storage),
                 &insert_iid_length));
  insert_iid.data = insert_iid_storage;
  insert_iid.length = insert_iid_length;
  CHECK(fixture_robot_close(&robot) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_insert_batch_result_close(&insert_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_insert_batch_close(&insert_batch) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_create_close(&create) == TYPE_BRIDGE_STATUS_OK);

  CHECK(open_robot_create(package, 101, 11, &create, out_diagnostics) == 0);
  CHECK(fixture_robot_put_batch_builder_open(package, limits, NULL,
                                             &put_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_put_batch_builder_add(
            put_builder, create, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_put_batch_builder_finish(&put_builder, &put_batch,
                                               out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_database_put_batch_execute(
            database, put_batch, limits, NULL, &put_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_put_batch_result_count(put_result, &result_count,
                                             out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_robot_put_batch_result_thing_at(
            put_result, 0u, &robot, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_iid(robot, &borrowed, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_iid(borrowed, put_iid_storage, sizeof(put_iid_storage),
                 &put_iid_length));
  put_iid.data = put_iid_storage;
  put_iid.length = put_iid_length;
  CHECK(fixture_robot_close(&robot) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_put_batch_result_close(&put_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_put_batch_close(&put_batch) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_create_close(&create) == TYPE_BRIDGE_STATUS_OK);

  CHECK(open_robot_create(package, 100, 12, &create, out_diagnostics) == 0);
  CHECK(fixture_robot_update_batch_builder_open(
            package, limits, NULL, &update_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_update_batch_builder_add(update_builder, checked_iid(insert_iid, &iid_argument),
                                               create, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_update_batch_builder_finish(
            &update_builder, &update_batch, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_database_update_batch_execute(
            database, update_batch, limits, NULL, &update_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_update_batch_result_count(update_result, &result_count,
                                                out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_robot_update_batch_result_thing_at(update_result, 0u, &robot,
                                                   out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_close(&robot) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_update_batch_result_close(&update_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_update_batch_close(&update_batch) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_create_close(&create) == TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_robot_delete_batch_builder_open(
            package, limits, NULL, &delete_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_delete_batch_builder_add(delete_builder, checked_iid(insert_iid, &iid_argument),
                                               out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_delete_batch_builder_finish(
            &delete_builder, &delete_batch, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_database_delete_batch_execute(
            database, delete_batch, limits, NULL, &delete_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_delete_batch_result_count(delete_result, &result_count,
                                                out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_robot_delete_batch_result_close(&delete_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_delete_batch_close(&delete_batch) ==
        TYPE_BRIDGE_STATUS_OK);

  /* Row 0 is new; row 1 collides with the still-live put row. The provider
   * failure must roll back row 0 as part of the batch transaction. */
  CHECK(fixture_robot_database_count(database, limits, NULL, &count,
                                        out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 1u);
  CHECK(open_robot_create(package, 102, 12, &create, out_diagnostics) == 0);
  {
    fixture_robot_create *conflict = NULL;
    CHECK(open_robot_create(package, 101, 13, &conflict, out_diagnostics) == 0);
    CHECK(fixture_robot_insert_batch_builder_open(
              package, limits, NULL, &insert_builder, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_insert_batch_builder_add(insert_builder, create,
                                                 out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_insert_batch_builder_add(insert_builder, conflict,
                                                 out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_insert_batch_builder_finish(
              &insert_builder, &insert_batch, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_database_insert_batch_execute(
              database, insert_batch, limits, NULL, &insert_result,
              out_diagnostics) != TYPE_BRIDGE_STATUS_OK);
    CHECK(insert_result == NULL && *out_diagnostics != NULL);
    CHECK(check_exact_provider_write_failure(*out_diagnostics) == 0);
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_insert_batch_close(&insert_batch) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_create_close(&conflict) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_robot_create_close(&create) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_database_count(database, limits, NULL, &count,
                                        out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 1u);

  /* Repeat the later-row collision through a borrowed write owner. The
   * failure latches the provider transaction rollback-only. Commit must reject
   * before provider dispatch and retain the owner for explicit rollback. */
  CHECK(open_robot_create(package, 103, 14, &create, out_diagnostics) == 0);
  {
    fixture_robot_create *conflict = NULL;
    type_bridge_status_t rollback_status;
    CHECK(open_robot_create(package, 101, 15, &conflict, out_diagnostics) == 0);
    CHECK(fixture_robot_insert_batch_builder_open(
              package, limits, NULL, &insert_builder, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_insert_batch_builder_add(insert_builder, create,
                                                 out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_insert_batch_builder_add(insert_builder, conflict,
                                                 out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_insert_batch_builder_finish(
              &insert_builder, &insert_batch, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(type_bridge_write_transaction_open(
              database, limits, NULL, &write_transaction, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_write_transaction_insert_batch_execute(
              write_transaction, insert_batch, limits, NULL, &insert_result,
              out_diagnostics) == TYPE_BRIDGE_STATUS_EXECUTION_FAILED);
    CHECK(insert_result == NULL && *out_diagnostics != NULL);
    CHECK(check_exact_provider_write_failure(*out_diagnostics) == 0);
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(type_bridge_write_transaction_commit(&write_transaction, limits,
                                                  NULL, out_diagnostics) ==
          TYPE_BRIDGE_STATUS_EXECUTION_FAILED);
    CHECK(write_transaction != NULL && *out_diagnostics != NULL);
    CHECK(check_exact_rollback_only(*out_diagnostics) == 0);
    CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
    rollback_status = type_bridge_write_transaction_rollback(&write_transaction,
                                                             out_diagnostics);
    CHECK(write_transaction == NULL);
    if (rollback_status == TYPE_BRIDGE_STATUS_EXECUTION_FAILED) {
      /* TypeDB may already have terminally aborted its provider transaction
       * after the duplicate-key statement. The public owner is still consumed
       * by rollback, and the state proof below remains authoritative. */
      CHECK(*out_diagnostics != NULL);
      CHECK(type_bridge_execution_diagnostics_close(out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK);
    } else {
      CHECK(rollback_status == TYPE_BRIDGE_STATUS_OK &&
            *out_diagnostics == NULL);
    }
    CHECK(fixture_robot_insert_batch_close(&insert_batch) ==
          TYPE_BRIDGE_STATUS_OK);
    CHECK(fixture_robot_create_close(&conflict) == TYPE_BRIDGE_STATUS_OK);
  }
  CHECK(fixture_robot_create_close(&create) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_database_count(database, limits, NULL, &count,
                                        out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 1u);
  CHECK(fixture_robot_database_delete_by_iid(database, checked_iid(put_iid, &iid_argument), limits, NULL,
                                                out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_robot_database_count(database, limits, NULL, &count,
                                        out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 0u);
  puts("ABI 1.6 entity insert/put/update/delete batches: passed");
  puts("ABI 1.6 later-row failure has zero committed prefix: passed");
  puts("ABI 1.6 borrowed failure is rollback-only before commit: passed");
  CHECK(type_bridge_iid_close(&iid_argument) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

static int
run_interaction_batches(const type_bridge_schema_package_t *package,
                        const type_bridge_database_t *database,
                        type_bridge_byte_view_t person_iid,
                        const type_bridge_query_execution_limits_v1_t *limits,
                        type_bridge_execution_diagnostics_t **out_diagnostics) {
  type_bridge_iid_t *iid_argument = NULL;
  uint8_t insert_iid_storage[256];
  uint8_t put_iid_storage[256];
  size_t insert_iid_length = 0u;
  size_t put_iid_length = 0u;
  type_bridge_byte_view_t insert_iid;
  type_bridge_byte_view_t put_iid;
  type_bridge_byte_view_t borrowed;
  size_t result_count = 0u;
  uint64_t count = 0u;
  fixture_interaction_create *create = NULL;
  fixture_interaction *interaction = NULL;
  fixture_interaction_insert_batch_builder *insert_builder = NULL;
  fixture_interaction_insert_batch *insert_batch = NULL;
  fixture_interaction_insert_batch_result *insert_result = NULL;
  fixture_interaction_put_batch_builder *put_builder = NULL;
  fixture_interaction_put_batch *put_batch = NULL;
  fixture_interaction_put_batch_result *put_result = NULL;
  fixture_interaction_update_batch_builder *update_builder = NULL;
  fixture_interaction_update_batch *update_batch = NULL;
  fixture_interaction_update_batch_result *update_result = NULL;
  fixture_interaction_delete_batch_builder *delete_builder = NULL;
  fixture_interaction_delete_batch *delete_batch = NULL;
  fixture_interaction_delete_batch_result *delete_result = NULL;

  CHECK(open_interaction_create(package, "query-interaction-insert",
                                person_iid, &create, out_diagnostics) == 0);
  CHECK(fixture_interaction_insert_batch_builder_open(
            package, limits, NULL, &insert_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_insert_batch_builder_add(
            insert_builder, create, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_insert_batch_builder_finish(
            &insert_builder, &insert_batch, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_database_insert_batch_execute(
            database, insert_batch, limits, NULL, &insert_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_insert_batch_result_count(
            insert_result, &result_count, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_interaction_insert_batch_result_thing_at(
            insert_result, 0u, &interaction, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_iid(interaction, &borrowed, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_iid(borrowed, insert_iid_storage, sizeof(insert_iid_storage),
                 &insert_iid_length));
  insert_iid.data = insert_iid_storage;
  insert_iid.length = insert_iid_length;
  CHECK(fixture_interaction_close(&interaction) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_insert_batch_result_close(&insert_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_insert_batch_close(&insert_batch) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_create_close(&create) == TYPE_BRIDGE_STATUS_OK);

  CHECK(open_interaction_create(package, "query-interaction-put", person_iid,
                                &create, out_diagnostics) == 0);
  CHECK(fixture_interaction_put_batch_builder_open(
            package, limits, NULL, &put_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_put_batch_builder_add(
            put_builder, create, out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_put_batch_builder_finish(&put_builder, &put_batch,
                                                     out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_database_put_batch_execute(
            database, put_batch, limits, NULL, &put_result, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_put_batch_result_count(put_result, &result_count,
                                                   out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_interaction_put_batch_result_thing_at(
            put_result, 0u, &interaction, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_iid(interaction, &borrowed, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_iid(borrowed, put_iid_storage, sizeof(put_iid_storage),
                 &put_iid_length));
  put_iid.data = put_iid_storage;
  put_iid.length = put_iid_length;
  CHECK(fixture_interaction_close(&interaction) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_put_batch_result_close(&put_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_put_batch_close(&put_batch) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_create_close(&create) == TYPE_BRIDGE_STATUS_OK);

  CHECK(open_interaction_create(package, "query-interaction-insert",
                                person_iid, &create, out_diagnostics) == 0);
  CHECK(fixture_interaction_update_batch_builder_open(
            package, limits, NULL, &update_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_update_batch_builder_add(update_builder, checked_iid(insert_iid, &iid_argument),
                                                     create, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_update_batch_builder_finish(
            &update_builder, &update_batch, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_database_update_batch_execute(
            database, update_batch, limits, NULL, &update_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_update_batch_result_count(
            update_result, &result_count, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_interaction_update_batch_result_thing_at(
            update_result, 0u, &interaction, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_close(&interaction) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_update_batch_result_close(&update_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_update_batch_close(&update_batch) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_create_close(&create) == TYPE_BRIDGE_STATUS_OK);

  CHECK(fixture_interaction_delete_batch_builder_open(
            package, limits, NULL, &delete_builder, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_delete_batch_builder_add(delete_builder, checked_iid(insert_iid, &iid_argument),
                                                     out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_delete_batch_builder_finish(
            &delete_builder, &delete_batch, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_database_delete_batch_execute(
            database, delete_batch, limits, NULL, &delete_result,
            out_diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_delete_batch_result_count(
            delete_result, &result_count, out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        result_count == 1u);
  CHECK(fixture_interaction_delete_batch_result_close(&delete_result) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_delete_batch_close(&delete_batch) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_database_delete_by_iid(database, checked_iid(put_iid, &iid_argument), limits,
                                                      NULL, out_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_interaction_database_count(database, limits, NULL, &count,
                                              out_diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 0u);
  puts("ABI 1.6 relation insert/put/update/delete batches: passed");
  CHECK(type_bridge_iid_close(&iid_argument) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}

/* A database's answer ceiling binds every call on it: a default-limit
 * count on a zero-timeout ceiling refuses before provider work, with the
 * same refusal a zero-timeout call limit yields on an unbounded database. */
static int check_answer_ceiling_binds_calls(
    type_bridge_runtime_t *runtime, const type_bridge_schema_package_t *package,
    const type_bridge_database_t *database,
    const type_bridge_database_config_t *base_config,
    const type_bridge_query_execution_limits_v1_t *limits) {
  type_bridge_database_config_t config = *base_config;
  type_bridge_query_execution_limits_v1_t bounded_limits = *limits;
  type_bridge_database_t *bounded = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_execution_diagnostic_view_v1_t ceiling_refusal;
  type_bridge_execution_diagnostic_view_v1_t call_refusal;
  type_bridge_execution_diagnostics_t *call_diagnostics = NULL;
  uint64_t count = 0u;

  memset(&ceiling_refusal, 0, sizeof(ceiling_refusal));
  memset(&call_refusal, 0, sizeof(call_refusal));
  bounded_limits.timeout_milliseconds = 0;
  bounded_limits.bytes = 1u;
  config.answer_limits = bounded_limits;
  CHECK(type_bridge_database_open(runtime, package, &config, NULL, &bounded,
                                     &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_database_count(bounded, limits, NULL, &count,
                                         &diagnostics) ==
        TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
  CHECK(type_bridge_execution_diagnostics_get_v1(
            diagnostics, 0u, &ceiling_refusal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_database_count(database, &bounded_limits, NULL, &count,
                                         &call_diagnostics) ==
        TYPE_BRIDGE_STATUS_RESOURCE_LIMIT);
  CHECK(type_bridge_execution_diagnostics_get_v1(
            call_diagnostics, 0u, &call_refusal) == TYPE_BRIDGE_STATUS_OK);
  CHECK(ceiling_refusal.category == call_refusal.category &&
        ceiling_refusal.code.length == call_refusal.code.length &&
        memcmp(ceiling_refusal.code.data, call_refusal.code.data,
               call_refusal.code.length) == 0 &&
        ceiling_refusal.detail_count == call_refusal.detail_count);
  CHECK(type_bridge_execution_diagnostics_close(&call_diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_execution_diagnostics_close(&diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_close(&bounded, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(bounded == NULL && diagnostics == NULL);
  return 0;
}

int main(void) {
  type_bridge_status_t write_status;
  fixture_person_insert_batch_result *fixture_person_insert_result = NULL;
  type_bridge_iid_t *iid_argument = NULL;
  const char *address = getenv("TYPEDB_ADDRESS");
  const char *database_name = getenv("TYPE_BRIDGE_C_PROJECTION_INTG_DATABASE");
  const char *username = getenv("TYPEDB_USERNAME");
  const char *password = getenv("TYPEDB_PASSWORD");
  /* The harness selects the server from the SDK profile matrix. */
  const char *expected_server_version =
      getenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION");
  const char *http_port_text = getenv("TYPEDB_HTTP_PORT");
  char *http_end = NULL;
  unsigned long http_port = 0ul;
  type_bridge_schema_package_t *chunked_package = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_read_transaction_t *read_transaction = NULL;
  type_bridge_write_transaction_t *write_transaction = NULL;
  fixture_person_create *person_create = NULL;
  fixture_person *person = NULL;
  uint8_t person_iid_storage[256];
  size_t person_iid_length = 0u;
  type_bridge_byte_view_t person_iid;
  type_bridge_byte_view_t borrowed;
  type_bridge_byte_view_t version;
  uint64_t count = 0u;
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t database_config;
  type_bridge_query_execution_limits_v1_t limits =
      TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;

  CHECK(address != NULL && address[0] != '\0');
  CHECK(expected_server_version != NULL &&
        expected_server_version[0] != '\0');
  CHECK(database_name != NULL && database_name[0] != '\0');
  CHECK(username != NULL && username[0] != '\0');
  CHECK(password != NULL);
  CHECK(http_port_text != NULL && http_port_text[0] != '\0');
  http_port = strtoul(http_port_text, &http_end, 10);
  CHECK(http_end != NULL && *http_end == '\0' && http_port > 0ul &&
        http_port <= 65535ul);

  CHECK(fixture_schema_package_open(&chunked_package, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(chunked_package != NULL && diagnostics == NULL);
  CHECK(query_schema_package_open_flat(&package, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(package != NULL && diagnostics == NULL);
  CHECK(type_bridge_schema_package_close(&chunked_package) ==
        TYPE_BRIDGE_STATUS_OK);
  puts("ABI 1.6 flat and chunked V2 package opens: passed");

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = TYPE_BRIDGE_RUNTIME_CONFIG_VERSION;
  runtime_config.worker_threads = TYPE_BRIDGE_RUNTIME_WORKER_THREADS_MIN;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);

  memset(&database_config, 0, sizeof(database_config));
  database_config.struct_size = sizeof(database_config);
  database_config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  database_config.address = view_of(address);
  database_config.database = view_of(database_name);
  database_config.username = view_of(username);
  database_config.password = view_of(password);
  database_config.http_port = (uint32_t)http_port;
  database_config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  database_config.connection_limits = limits;
  database_config.answer_limits = limits;
  CHECK(type_bridge_database_config_validate(
            &database_config, &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_open(runtime, package, &database_config, NULL,
                                     &database,
                                     &diagnostics) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_server_version(database, &version) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(same_text(version, expected_server_version));

  CHECK(type_bridge_read_transaction_open(database, &limits, NULL,
                                             &read_transaction, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_counter_read_transaction_count(read_transaction, &limits,
                                                  NULL, &count, &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 0u);
  CHECK(type_bridge_read_transaction_close(&read_transaction, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_write_transaction_open(
            database, &limits, NULL, &write_transaction, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_counter_write_transaction_count(
            write_transaction, &limits, NULL, &count, &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 0u);
  CHECK(type_bridge_write_transaction_commit(&write_transaction, &limits,
                                                NULL, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(write_transaction == NULL && diagnostics == NULL);
  CHECK(check_answer_ceiling_binds_calls(runtime, package, database,
                                         &database_config, &limits) == 0);
  puts("ABI 1.6 database and transaction policy entries: passed");
  /* The Models lanes run on step statements (query_steps.c), before the
   * query-target person exists, on a handle without an answer ceiling, as
   * the other C step consumers open theirs: a read of a link with its two
   * players sends four statements, past this handle's ceiling of three. */
  {
    type_bridge_database_config_t steps_config = database_config;
    type_bridge_database_t *steps_database = NULL;
    memset(&steps_config.answer_limits, 0, sizeof(steps_config.answer_limits));
    CHECK(type_bridge_database_open(runtime, package, &steps_config, NULL,
                                       &steps_database,
                                       &diagnostics) == TYPE_BRIDGE_STATUS_OK);
    CHECK(sdk_models_step_lanes(steps_database) == 0);
    CHECK(type_bridge_database_close(&steps_database, &diagnostics) ==
          TYPE_BRIDGE_STATUS_OK);
  }
  puts("Models runtime lanes on step statements: passed");

  CHECK(open_person_create(package, "query-target", 0, &person_create,
                           &diagnostics) == 0);
  CHECK(TEST_SINGLE_WRITE(fixture_person, insert, fixture_person_database_insert(database, person_create, &limits,
                                          NULL,&fixture_person_insert_result, &diagnostics), &person, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_iid(person, &borrowed, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(copy_iid(borrowed, person_iid_storage, sizeof(person_iid_storage),
                 &person_iid_length));
  person_iid.data = person_iid_storage;
  person_iid.length = person_iid_length;
  CHECK(fixture_person_close(&person) == TYPE_BRIDGE_STATUS_OK);

  CHECK(run_robot_batches(package, database, &limits, &diagnostics) == 0);
  CHECK(run_interaction_batches(package, database, person_iid, &limits,
                                &diagnostics) == 0);

  CHECK(fixture_person_database_delete_by_iid(database, checked_iid(person_iid, &iid_argument), &limits,
                                                 NULL, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(fixture_person_database_count(database, &limits, NULL, &count,
                                         &diagnostics) ==
            TYPE_BRIDGE_STATUS_OK &&
        count == 0u);
  CHECK(fixture_person_create_close(&person_create) == TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_database_close(&database, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_runtime_close(&runtime, &diagnostics) ==
        TYPE_BRIDGE_STATUS_OK);
  CHECK(type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK);
  CHECK(diagnostics == NULL);
  puts("ABI 1.6 successor generated consumer: passed");
  CHECK(type_bridge_iid_close(&iid_argument) == TYPE_BRIDGE_STATUS_OK);
  return 0;
}
