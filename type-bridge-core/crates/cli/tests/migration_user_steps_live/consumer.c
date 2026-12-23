/* The callback fires step statements on the migration's transaction. */
#include <assert.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <tb_users/models.h>
#include <threads.h>
#define CHECK(call)                                                            \
  do {                                                                         \
    type_bridge_status_t s_ = (call);                                          \
    if (s_ != TYPE_BRIDGE_STATUS_OK) {                                         \
      fprintf(stderr, "%s: %d\n", #call, (int)s_);                             \
      exit(2);                                                                 \
    }                                                                          \
  } while (0)
static type_bridge_migration_cancellation_t *cancellation = NULL;
static atomic_bool callback_returned = false;
static const char *const ssns[2] = {"1231", "1232"};
static type_bridge_byte_view_t view(const char *s) {
  return (type_bridge_byte_view_t){(const uint8_t *)s, strlen(s)};
}
/* A refused call leaves its result NULL and names the refusal. */
static void refused_with(type_bridge_status_t status, const void *result,
                         const char *code, type_bridge_execution_diagnostics_t **errors) {
  type_bridge_execution_diagnostic_view_v1_t error;
  assert(status != TYPE_BRIDGE_STATUS_OK && result == NULL);
  CHECK(type_bridge_execution_diagnostics_get_v1(*errors, 0, &error));
  assert(error.code.length == strlen(code) &&
         memcmp(error.code.data, code, error.code.length) == 0);
  if (strcmp(code, "provider_operation_failed") == 0) {
    type_bridge_execution_failure_v1_t failure;
    CHECK(type_bridge_execution_diagnostics_failure_get_v1(*errors, 0, &failure));
    assert(status == TYPE_BRIDGE_STATUS_EXECUTION_FAILED);
    assert(failure.outcome == TYPE_BRIDGE_FAILURE_OUTCOME_REJECTED);
    assert(failure.phase == TYPE_BRIDGE_FAILURE_PHASE_QUERY);
    assert(failure.retry_safe && failure.code.length > 0);
  } else if (strcmp(code, "query_model_exactly_one") == 0) {
    assert(status == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
  }
  CHECK(type_bridge_execution_diagnostics_close(errors));
}
typedef struct context {
  type_bridge_schema_package_t *package;
  bool fail;
  const char *caught_code;
  type_bridge_write_transaction_t *escaped;
} context;
static type_bridge_status_t
derive(type_bridge_write_transaction_t *tx, void *data,
       type_bridge_execution_diagnostics_t **errors) {
  context *ctx = data;
  ctx->escaped = tx;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  tb_users_person_handle_t people;
  tb_step_t all, step;
  size_t count = 0;
  int64_t number = 0;
  CHECK(tb_users_plan_open(NULL, &p, errors));
  CHECK(tb_users_person_all(p, &people));
  CHECK(tb_users_person_rows(p, people, &all));
  CHECK(type_bridge_migration_transaction_read(tx, p, &all, 1, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                               &rows, errors));
  CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, errors));
  assert(number == 2);
  type_bridge_rows_result_free(&rows);
  /* A read runs no write; rows of insert_many need a staged transaction. */
  CHECK(tb_users_person_set(p, people,
                            &(tb_users_person_set_t){.gender = tb_string(view("other"))},
                            &step));
  refused_with(type_bridge_migration_transaction_read(tx, p, &step, 1,
                                                      TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, errors),
               rows, "query_plan_read_only", errors);
  CHECK(tb_users_person_insert_many(p, &(tb_users_person_values_t){.ssn = "bulk"}, 1, &step));
  refused_with(type_bridge_migration_transaction_write(tx, p, &step, 1,
                                                       TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, errors),
               rows, "plan_batch_requires_staging", errors);
  for (size_t i = 0; i < 2; i++) {
    tb_users_person_handle_t person;
    const tb_users_person_plan_view_t *updated = NULL;
    const char *gender = ssns[i][3] % 2 ? "male" : "female";
    CHECK(tb_users_person_get(p, ssns[i], &person));
    CHECK(tb_users_person_set(p, person,
                              &(tb_users_person_set_t){.gender = tb_string(view(gender))},
                              &step));
    CHECK(type_bridge_migration_transaction_write(tx, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ONE,
                                                  &rows, errors));
    CHECK(tb_users_person_at(rows, 0, 0, &updated, errors));
    assert(strcmp(updated->ssn, ssns[i]) == 0 && updated->has_gender &&
           strcmp(updated->gender, gender) == 0);
    type_bridge_rows_result_free(&rows);
  }
  /* A read sees the callback's earlier writes. */
  CHECK(type_bridge_migration_transaction_read(tx, p, &all, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                               &rows, errors));
  CHECK(type_bridge_rows_result_count(rows, &count, errors));
  assert(count == 2);
  for (size_t i = 0; i < count; i++) {
    const tb_users_person_plan_view_t *person = NULL;
    CHECK(tb_users_person_at(rows, i, 0, &person, errors));
    assert(person->has_gender);
  }
  type_bridge_rows_result_free(&rows);
  if (ctx->caught_code) {
    const char *code = ctx->caught_code;
    if (strcmp(code, "query_model_exactly_one") == 0) {
      CHECK(tb_users_person_set(p, people,
                                &(tb_users_person_set_t){.gender = tb_string(view("other"))},
                                &step));
    } else {
      CHECK(tb_users_person_insert(p, &(tb_users_person_values_t){.ssn = ssns[0]}, &step,
                                   NULL));
    }
    type_bridge_status_t status = type_bridge_migration_transaction_write(
        tx, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ONE, &rows, errors);
    refused_with(status, rows, code, errors);
    status = type_bridge_migration_transaction_read(
        tx, p, &all, 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows, errors);
    refused_with(status, rows, code, errors);
    status = type_bridge_migration_transaction_write(
        tx, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, errors);
    refused_with(status, rows, code, errors);
    type_bridge_raw_result_t *raw = NULL;
    status = type_bridge_migration_transaction_execute_query(
        tx, view("match $p isa person; reduce $n = count;"), &raw, errors);
    refused_with(status, raw, code, errors);
    type_bridge_plan_builder_free(&p);
    return TYPE_BRIDGE_STATUS_OK;
  }
  type_bridge_plan_builder_free(&p);
  if (ctx->fail) {
    type_bridge_raw_result_t *failed_result = NULL;
    return type_bridge_migration_transaction_execute_query(
        tx, view("match $p isa callback_missing_type; fetch {\"p\":$p};"), &failed_result, errors);
  }
  if (cancellation) {
    CHECK(type_bridge_migration_cancellation_cancel(cancellation));
    thrd_sleep(&(struct timespec){.tv_nsec = 100000000}, NULL);
    atomic_store(&callback_returned, true);
    return TYPE_BRIDGE_STATUS_OK;
  }
  type_bridge_raw_result_t *raw = NULL;
  type_bridge_execution_diagnostics_t *raw_errors = NULL;
  CHECK(type_bridge_migration_transaction_execute_query(
      tx,
      view("match $p isa person; fetch {\"ssn\":$p.ssn,\"gender\":$p.gender};"),
      &raw, &raw_errors));
  CHECK(type_bridge_raw_result_close(&raw));
  return TYPE_BRIDGE_STATUS_OK;
}
static type_bridge_status_t
reverse(type_bridge_write_transaction_t *tx, void *data,
        type_bridge_execution_diagnostics_t **errors) {
  (void)data;
  (void)errors;
  type_bridge_raw_result_t *raw = NULL;
  type_bridge_execution_diagnostics_t *raw_errors = NULL;
  CHECK(type_bridge_migration_transaction_execute_query(
      tx, view("match $p isa person, has gender $g; delete has $g of $p;"),
      &raw, &raw_errors));
  CHECK(type_bridge_raw_result_close(&raw));
  return TYPE_BRIDGE_STATUS_OK;
}
static void assert_no_gender(type_bridge_database_t *db,
                             type_bridge_execution_diagnostics_t **errors) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  tb_users_person_handle_t people;
  tb_step_t step;
  size_t count = 0;
  CHECK(tb_users_plan_open(NULL, &p, errors));
  CHECK(tb_users_person_all(p, &people));
  CHECK(tb_users_person_rows(p, people, &step));
  CHECK(type_bridge_database_read(db, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, errors));
  CHECK(type_bridge_rows_result_count(rows, &count, errors));
  assert(count == 2);
  for (size_t i = 0; i < count; i++) {
    const tb_users_person_plan_view_t *person = NULL;
    CHECK(tb_users_person_at(rows, i, 0, &person, errors));
    assert(!person->has_gender);
  }
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
}
static type_bridge_migration_plan_t *
plan(type_bridge_migration_catalog_t *catalog,
     type_bridge_migration_identity_t **ids, int data, int rollback) {
  type_bridge_migration_plan_t *preview = NULL, *result = NULL;
  type_bridge_diagnostics_t *errors = NULL;
  const type_bridge_migration_identity_t *target = ids[data];
  if (rollback)
    CHECK(type_bridge_migration_catalog_preview_rollback(
        catalog, (const type_bridge_migration_identity_t *const *)ids, 2,
        &target, 1, &preview, &errors));
  else
    CHECK(type_bridge_migration_catalog_preview_apply(
        catalog,
        data ? (const type_bridge_migration_identity_t *const *)ids : NULL,
        (size_t)data, &target, 1, 0, &preview, &errors));
  type_bridge_migration_approval_builder_t *builder = NULL;
  type_bridge_migration_approval_set_t *approvals = NULL;
  CHECK(type_bridge_migration_plan_approval_builder(preview, &builder));
  if (data)
    CHECK(type_bridge_migration_approval_builder_approve(builder, 0, &errors));
  CHECK(type_bridge_migration_approval_builder_finish(builder, &approvals,
                                                      &errors));
  CHECK(type_bridge_migration_plan_authorize(preview, approvals, &result,
                                             &errors));
  CHECK(type_bridge_migration_approval_set_close(&approvals));
  CHECK(type_bridge_migration_approval_builder_close(&builder));
  CHECK(type_bridge_migration_plan_close(&preview));
  return result;
}
static type_bridge_status_t execute(type_bridge_migration_plan_t *plan,
                                    type_bridge_database_t *db, const char *expected) {
  type_bridge_migration_execution_outcome_t *out = NULL;
  type_bridge_diagnostics_t *errors = NULL;
  type_bridge_migration_execution_options_v1_t options = {
      sizeof(options),
      TYPE_BRIDGE_MIGRATION_EXECUTION_OPTIONS_V1,
      0,
      0,
      UINT64_MAX,
      UINT64_MAX,
      cancellation};
  type_bridge_status_t status = type_bridge_migration_plan_execute_with_options(
      plan, db, view("c-callback"), &options, &out, &errors);
  CHECK(type_bridge_migration_execution_outcome_close(&out));
  assert((errors != NULL) == (expected != NULL));
  if (errors) {
    type_bridge_byte_view_t json = {0};
    CHECK(type_bridge_diagnostics_json(errors, &json));
    char *text = malloc(json.length + 1);
    assert(text);
    memcpy(text, json.data, json.length);
    text[json.length] = '\0';
    char field[96];
    int size = snprintf(field, sizeof(field), "\"code\":\"%s\"", expected);
    assert(size > 0 && (size_t)size < sizeof(field));
    assert(strstr(text, field));
    assert(!strstr(text, "1231"));
    if (strcmp(expected, "provider_operation_failed") == 0)
      assert(strstr(text, "\"provider_code\""));
    if (strcmp(expected, "migration_user_step_failed") == 0) {
      assert(strstr(text, "cause"));
      assert(strstr(text, "callback_missing_type"));
    }
    free(text);
  }
  CHECK(type_bridge_diagnostics_close(&errors));
  return status;
}
int main(int argc, char **argv) {
  assert(argc == 2);
  FILE *file = fopen(argv[1], "rb");
  assert(file);
  assert(!fseek(file, 0, SEEK_END));
  long length = ftell(file);
  rewind(file);
  char *bundle = malloc((size_t)length);
  assert(bundle);
  assert(fread(bundle, 1, (size_t)length, file) == (size_t)length);
  fclose(file);
  type_bridge_runtime_config_v1_t rc = {
      sizeof(rc), TYPE_BRIDGE_RUNTIME_CONFIG_VERSION, 2, 0, {0}};
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_database_t *db = NULL;
  context ctx = {0};
  ctx.fail = true;
  type_bridge_execution_diagnostics_t *errors = NULL;
  type_bridge_diagnostics_t *diagnostics = NULL;
  CHECK(type_bridge_runtime_open_v1(&rc, &runtime, &errors));
  CHECK(tb_users_schema_package_open(&ctx.package, &errors));
  type_bridge_database_config_t dc = {0};
  dc.struct_size = sizeof(dc);
  dc.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  dc.address = view(getenv("TYPEDB_ADDRESS"));
  dc.database = view(getenv("TYPE_BRIDGE_CALLBACK_DATABASE"));
  dc.username =
      view(getenv("TYPEDB_USERNAME") ? getenv("TYPEDB_USERNAME") : "admin");
  dc.password =
      view(getenv("TYPEDB_PASSWORD") ? getenv("TYPEDB_PASSWORD") : "password");
  dc.http_port = (uint32_t)strtoul(getenv("TYPEDB_HTTP_PORT"), NULL, 10);
  dc.connection_limits = (type_bridge_query_execution_limits_v1_t)
      TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
  dc.answer_limits = dc.connection_limits;
  CHECK(
      type_bridge_database_open(runtime, ctx.package, &dc, NULL, &db, &errors));
  type_bridge_database_administration_t *admin = NULL;
  uint32_t outcome = 0;
  CHECK(type_bridge_database_administration_open(db, &admin, &diagnostics));
  CHECK(type_bridge_database_administration_create(admin, &outcome,
                                                   &diagnostics));
  type_bridge_migration_catalog_t *catalog = NULL;
  CHECK(type_bridge_migration_catalog_open(
      ctx.package, (type_bridge_byte_view_t){(uint8_t *)bundle, (size_t)length},
      &catalog, &errors));
  free(bundle);
  type_bridge_migration_identity_t *ids[2] = {0};
  for (size_t i = 0; i < 2; i++) {
    type_bridge_migration_history_entry_t *entry = NULL;
    CHECK(type_bridge_migration_catalog_entry_at(catalog, i, &entry));
    CHECK(type_bridge_migration_history_entry_identity(entry, &ids[i]));
    CHECK(type_bridge_migration_history_entry_close(&entry));
  }
  type_bridge_migration_plan_t *p = plan(catalog, ids, 0, 0);
  CHECK(execute(p, db, NULL));
  CHECK(type_bridge_migration_plan_close(&p));
  {
    type_bridge_plan_builder_t *p = NULL;
    type_bridge_rows_result_t *rows = NULL;
    tb_step_t step;
    CHECK(tb_users_plan_open(NULL, &p, &errors));
    for (size_t i = 0; i < 2; i++) {
      CHECK(tb_users_person_insert(p, &(tb_users_person_values_t){.ssn = ssns[i]}, &step,
                                   NULL));
      CHECK(type_bridge_database_write(db, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ONE, &rows,
                                       &errors));
      type_bridge_rows_result_free(&rows);
    }
    type_bridge_plan_builder_free(&p);
  }
  CHECK(type_bridge_migration_catalog_register(catalog, view("derive-gender"),
                                               derive, reverse, &ctx, &errors));
  p = plan(catalog, ids, 1, 0);
  assert(execute(p, db, "migration_user_step_failed") != TYPE_BRIDGE_STATUS_OK);
  assert_no_gender(db, &errors);
  ctx.fail = false;
  const char *causes[] = {"query_model_exactly_one", "provider_operation_failed"};
  for (size_t i = 0; i < 2; ++i) {
    ctx.caught_code = causes[i];
    assert(execute(p, db, causes[i]) != TYPE_BRIDGE_STATUS_OK);
    assert_no_gender(db, &errors);
  }
  ctx.caught_code = NULL;
  CHECK(type_bridge_migration_cancellation_new(&cancellation));
  assert(execute(p, db, "migration_execution_cancelled") != TYPE_BRIDGE_STATUS_OK);
  assert(atomic_load(&callback_returned));
  assert_no_gender(db, &errors);
  CHECK(type_bridge_migration_cancellation_close(&cancellation));
  CHECK(execute(p, db, NULL));
  CHECK(type_bridge_migration_plan_close(&p));
  type_bridge_raw_result_t *raw = NULL;
  type_bridge_status_t expired = type_bridge_migration_transaction_execute_query(
      ctx.escaped, view("match $p isa person; fetch {\"ssn\":$p.ssn};"), &raw, &errors);
  refused_with(expired, raw, "raw_transaction_closed", &errors);
  {
    /* Steps on an escaped callback transaction are refused too. */
    type_bridge_plan_builder_t *p = NULL;
    type_bridge_rows_result_t *rows = NULL;
    tb_users_person_handle_t people;
    tb_step_t step;
    CHECK(tb_users_plan_open(NULL, &p, &errors));
    CHECK(tb_users_person_all(p, &people));
    CHECK(tb_users_person_rows(p, people, &step));
    refused_with(type_bridge_migration_transaction_read(ctx.escaped, p, &step, 1,
                                                        TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, &errors),
                 rows, "transaction_state_invalid", &errors);
    type_bridge_plan_builder_free(&p);
  }
  p = plan(catalog, ids, 1, 1);
  CHECK(execute(p, db, NULL));
  CHECK(type_bridge_migration_plan_close(&p));
  p = plan(catalog, ids, 1, 0);
  CHECK(execute(p, db, NULL));
  CHECK(type_bridge_migration_plan_close(&p));
  for (size_t i = 0; i < 2; i++)
    CHECK(type_bridge_migration_identity_close(&ids[i]));
  CHECK(type_bridge_migration_catalog_close(&catalog));
  CHECK(type_bridge_database_administration_close(&admin));
  CHECK(type_bridge_database_close(&db, &errors));
  CHECK(type_bridge_schema_package_close(&ctx.package));
  CHECK(type_bridge_runtime_close(&runtime, &errors));
  puts("PASS C callback steps + raw + failure retry + "
       "reverse + escaped handle + owner cleanup");
  return 0;
}
