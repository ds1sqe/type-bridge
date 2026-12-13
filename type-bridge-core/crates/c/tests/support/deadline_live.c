/* The generated purchase staged as steps under a deadline, live.
 *   deadline_live direct|proxy ADDRESS HTTP_PORT DATABASE ENDPOINT ARM
 * The fixture's relay holds the commit for the milliseconds written to ARM,
 * then removes it. The connection has no deadline. On a handle derived from
 * it with a 1000 ms deadline, a commit held 2 s answers
 * transaction_deadline_exceeded with its phase timeline (over the proxy the
 * client may give up first: commit_outcome_unknown) and its count is not
 * readable. On the connection, a commit held 61 s waits and buys once. */
#define _POSIX_C_SOURCE 200809L
#include <time.h>
#include <unistd.h>
#include <fixture/models.h>
#include "step_checks.h"

static double now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

static int same(type_bridge_byte_view_t value, const char *text) {
  return value.length == strlen(text) && memcmp(value.data, text, value.length) == 0;
}

/* Item I1 loses one stock, account A1 pays its price, purchase O1 links them. */
static type_bridge_status_t purchase(type_bridge_plan_builder_t *p, tb_step_t steps[3]) {
  type_bridge_status_t status;
  fixture_item_handle_t item;
  fixture_account_handle_t buyer;
#define TRY(call) if ((status = (call)) != TYPE_BRIDGE_STATUS_OK) return status
  TRY(fixture_item_get(p, "I1", &item));
  TRY(fixture_item_where(p, &item, tb_integer_64_gt(fixture_item_plan_stock(p, item), tb_integer_64(0))));
  TRY(fixture_account_get(p, "A1", &buyer));
  TRY(fixture_account_where(p, &buyer, tb_integer_64_ge(fixture_account_plan_balance(p, buyer),
                                                        fixture_item_plan_price(p, item))));
  TRY(fixture_item_set(p, item, &(fixture_item_set_t){
      .stock = tb_integer_64_sub(fixture_item_plan_stock(p, item), tb_integer_64(1))}, &steps[0]));
  TRY(fixture_account_set(p, buyer, &(fixture_account_set_t){
      .balance = tb_integer_64_sub(fixture_account_plan_balance(p, buyer),
                                   fixture_item_plan_price(p, item))}, &steps[1]));
  TRY(fixture_purchase_insert(p, &(fixture_purchase_values_t){
      .order_id = "O1", .has_order_id = true, .buyer = buyer, .item = item}, &steps[2], NULL));
#undef TRY
  return TYPE_BRIDGE_STATUS_OK;
}

/* The first refusal's timeline has `stamps` stamps, from fired to failed in
 * the `failing` phase. */
static int timeline_fails_in(type_bridge_execution_diagnostics_t *diagnostics, size_t stamps,
                             const char *failing) {
  type_bridge_execution_diagnostic_view_v1_t diagnostic = {0};
  size_t i;
  diagnostic.struct_size = sizeof(diagnostic);
  if (type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &diagnostic) != TYPE_BRIDGE_STATUS_OK)
    return 0;
  for (i = 0; i < diagnostic.detail_count; ++i) {
    type_bridge_execution_diagnostic_detail_view_v1_t detail = {0};
    type_bridge_execution_timeline_view_v1_t timeline = {0};
    type_bridge_execution_phase_view_v1_t first = {0}, last = {0};
    detail.struct_size = sizeof(detail);
    timeline.struct_size = sizeof(timeline);
    first.struct_size = last.struct_size = sizeof(first);
    if (type_bridge_execution_diagnostics_detail_get_v1(diagnostics, 0, i, &detail) != TYPE_BRIDGE_STATUS_OK)
      return 0;
    if (!same(detail.key, "execution_timeline")) continue;
    return type_bridge_execution_diagnostics_timeline_get_v1(diagnostics, 0, i, &timeline) == TYPE_BRIDGE_STATUS_OK &&
           timeline.stamp_count == stamps &&
           type_bridge_execution_diagnostics_phase_get_v1(diagnostics, 0, i, 0, &first) == TYPE_BRIDGE_STATUS_OK &&
           type_bridge_execution_diagnostics_phase_get_v1(diagnostics, 0, i, stamps - 1, &last) == TYPE_BRIDGE_STATUS_OK &&
           same(first.phase, "fired") && same(last.phase, "failed") && same(last.failing_phase, failing);
  }
  return 0;
}

int main(int argc, char **argv) {
  int ok = 0, direct, attempt;
  int64_t number = 0;
  type_bridge_status_t status;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_database_t *database = NULL, *bounded_database = NULL;
  type_bridge_proxy_connection_t *proxy = NULL, *bounded_proxy = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_staged_transaction_t *tx = NULL;
  type_bridge_staged_step_t *staged = NULL;
  type_bridge_rows_result_t *rows = NULL;
  tb_step_t steps[3];
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t config;
  type_bridge_proxy_connection_options_v1_t options;
  type_bridge_query_execution_limits_v1_t unbounded = TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
  type_bridge_query_execution_limits_v1_t bounded = TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
  if (argc != 7) return 2;
  direct = strcmp(argv[1], "direct") == 0;
  /* A derived handle only tightens its parent: no deadline is the connection's. */
  unbounded.timeout_milliseconds = 0;
  unbounded.collect_phase_timestamps = 1;
  bounded.timeout_milliseconds = 1000;
  bounded.collect_phase_timestamps = 1;

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = TYPE_BRIDGE_RUNTIME_CONFIG_VERSION;
  runtime_config.worker_threads = TYPE_BRIDGE_RUNTIME_WORKER_THREADS_MIN;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  CHECK(fixture_schema_package_open(&package, &diagnostics));
  if (direct) {
    memset(&config, 0, sizeof(config));
    config.struct_size = sizeof(config);
    config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
    config.address = view(argv[2]);
    config.database = view(argv[4]);
    config.username = view("admin");
    config.password = view("password");
    config.http_port = (uint32_t)strtoul(argv[3], NULL, 10);
    config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    config.answer_limits = unbounded;
    CHECK(type_bridge_database_open(runtime, package, &config, NULL, &database, &diagnostics));
    CHECK(type_bridge_database_with_limits(database, &bounded, &bounded_database, &diagnostics));
  } else {
    memset(&options, 0, sizeof(options));
    options.struct_size = (uint32_t)sizeof(options);
    options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
    options.endpoint = view(argv[5]);
    options.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    options.answer_limits = &unbounded;
    CHECK(type_bridge_proxy_connection_open_v1(package, &options, NULL, &proxy, &diagnostics));
    CHECK(type_bridge_proxy_connection_with_limits(proxy, &bounded, &bounded_proxy, &diagnostics));
  }
  CHECK(fixture_plan_open(NULL, &p, &diagnostics));
  CHECK(purchase(p, steps));

  for (attempt = 0; attempt < 2; ++attempt) {
    FILE *arm;
    double started, elapsed;
    if (direct)
      CHECK(type_bridge_database_transaction(attempt == 0 ? bounded_database : database,
                                             TYPE_BRIDGE_TRANSACTION_WRITE, &tx, &diagnostics));
    else
      CHECK(type_bridge_proxy_connection_transaction(attempt == 0 ? bounded_proxy : proxy,
                                                     TYPE_BRIDGE_TRANSACTION_WRITE, &tx, &diagnostics));
    CHECK(type_bridge_staged_transaction_stage_step(tx, p, steps, 3, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                                    &staged, &diagnostics));
    arm = fopen(argv[6], "w");
    EXPECT(arm != NULL);
    fprintf(arm, "%d", attempt == 0 ? 2000 : 61000);
    EXPECT(fclose(arm) == 0);
    started = now();
    status = type_bridge_staged_transaction_commit(tx, &diagnostics);
    elapsed = now() - started;
    fprintf(stderr, "%s %s commit: status %d after %.3f s\n", argv[1],
            attempt == 0 ? "1000 ms" : "no-deadline", (int)status, elapsed);
    report(diagnostics);
    if (attempt == 0) {
      if (!direct && status == TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN) {
        EXPECT(has_code(diagnostics, "commit_outcome_unknown"));
      } else {
        EXPECT(status != TYPE_BRIDGE_STATUS_OK &&
               has_code(diagnostics, "transaction_deadline_exceeded"));
        EXPECT(timeline_fails_in(diagnostics, direct ? 2u : 3u, direct ? "fired" : "accepted"));
      }
      type_bridge_execution_diagnostics_close(&diagnostics);
      EXPECT(type_bridge_staged_step_rows(staged, &rows, &diagnostics) != TYPE_BRIDGE_STATUS_OK &&
             rows == NULL);
      type_bridge_execution_diagnostics_close(&diagnostics);
      /* Let the held send settle before the next commit. */
      {
        struct timespec wait = {2, 100000000};
        nanosleep(&wait, NULL);
      }
    } else {
      CHECK(status);
      EXPECT(elapsed > 60.0);
      /* The timed-out purchase changed nothing: this one buys. */
      CHECK(type_bridge_staged_step_rows(staged, &rows, &diagnostics));
      CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
      EXPECT(number == 1);
      type_bridge_rows_result_free(&rows);
    }
    EXPECT(access(argv[6], F_OK) != 0); /* the relay held the commit */
    type_bridge_staged_step_free(&staged);
    type_bridge_staged_transaction_close(&tx);
  }
  ok = 1;

cleanup:
  type_bridge_rows_result_free(&rows);
  type_bridge_staged_step_free(&staged);
  type_bridge_staged_transaction_close(&tx);
  type_bridge_plan_builder_free(&p);
  type_bridge_execution_diagnostics_close(&diagnostics);
  if (bounded_database) ok &= type_bridge_database_close(&bounded_database, &diagnostics) == TYPE_BRIDGE_STATUS_OK;
  if (database) ok &= type_bridge_database_close(&database, &diagnostics) == TYPE_BRIDGE_STATUS_OK;
  if (bounded_proxy) ok &= type_bridge_proxy_connection_close(&bounded_proxy) == TYPE_BRIDGE_STATUS_OK;
  if (proxy) ok &= type_bridge_proxy_connection_close(&proxy) == TYPE_BRIDGE_STATUS_OK;
  type_bridge_execution_diagnostics_close(&diagnostics);
  if (package) ok &= type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK;
  if (runtime) ok &= type_bridge_runtime_close(&runtime, &diagnostics) == TYPE_BRIDGE_STATUS_OK;
  type_bridge_execution_diagnostics_close(&diagnostics);
  return ok ? 0 : 1;
}
