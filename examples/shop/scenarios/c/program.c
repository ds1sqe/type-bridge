#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <typebridge/type_bridge.h>

#define TRY(call)                                                                                  \
  do {                                                                                             \
    type_bridge_status_t status = (call);                                                          \
    if (status != TYPE_BRIDGE_STATUS_OK)                                                           \
      return status;                                                                               \
  } while (0)
#include "statements.h"

// One loss per competing commit. With at most 20 open orders, a 21st conflict has no winner.
#define MAX_ATTEMPTS 21

static type_bridge_byte_view_t text(const char *value) {
  return (type_bridge_byte_view_t){(const uint8_t *)value, strlen(value)};
}

static void json_string(const char *value) {
  putchar('"');
  for (const unsigned char *ch = (const unsigned char *)value; *ch; ++ch) {
    if (*ch == '"' || *ch == '\\')
      putchar('\\');
    if (*ch < ' ')
      printf("\\u%04x", *ch);
    else
      putchar(*ch);
  }
  putchar('"');
}

static type_bridge_status_t print_models(const type_bridge_rows_result_t *rows,
                                        const type_bridge_projected_token_v1_t *model,
                                        type_bridge_execution_diagnostics_t **diagnostics) {
  if (model != &tb_writes_order_line_model)
    return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
  size_t count;
  TRY(type_bridge_rows_result_count(rows, &count, diagnostics));
  fputs("[\"models\",[", stdout);
  for (size_t index = 0; index < count; ++index) {
    const tb_writes_order_line_plan_view_t *order;
    TRY(tb_writes_order_line_at(rows, index, 0, &order, diagnostics));
    if (index)
      putchar(',');
    printf("{\"type\":\"order-line\",\"iid\":\"%s\",\"deleted\":%s,\"fields\":{\"order-id\":",
           order->iid, order->deleted ? "true" : "false");
    json_string(order->order_id);
    printf(",\"quantity\":%" PRId64 ",\"placed-at\":\"%s\"},", order->quantity, order->placed_at);
    const char *product_iid = order->product->kind == tb_writes_drink_model.ordinal
                                  ? order->product->value.drink.iid
                                  : order->product->value.book.iid;
    printf("\"roles\":{\"buyer\":\"%s\",\"product\":\"%s\",\"seller\":\"%s\"}}", order->buyer->iid,
           product_iid, order->seller->iid);
  }
  puts("]]");
  fflush(stdout);
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t race(type_bridge_database_t *db, type_bridge_proxy_connection_t *proxy,
                                 type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                                 size_t count, int checkout, int racing, int wait, type_bridge_rows_result_t **rows,
                                 type_bridge_execution_diagnostics_t **diagnostics) {
  for (unsigned attempt = 1;; ++attempt) {
    type_bridge_staged_transaction_t *tx = NULL;
    type_bridge_staged_step_t *bought = NULL;
    type_bridge_status_t status =
        db ? type_bridge_database_transaction(db, TYPE_BRIDGE_TRANSACTION_WRITE, &tx, diagnostics)
           : type_bridge_proxy_connection_transaction(proxy, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
                                                      diagnostics);
    size_t width = checkout ? 1 : count;
    for (size_t i = 0; status == TYPE_BRIDGE_STATUS_OK && i < count; i += width) {
      type_bridge_staged_step_free(&bought);
      uint32_t shape = i + width < count ? TYPE_BRIDGE_PLAN_STEP_ONE : TYPE_BRIDGE_PLAN_STEP_ROWS;
      status = type_bridge_staged_transaction_stage_step(tx, plan, &steps[i], width, shape,
                                                         &bought, diagnostics);
    }
    if (status == TYPE_BRIDGE_STATUS_OK && wait && attempt == 1) {
      puts("ready");
      fflush(stdout);
      if (getchar() != '\n')
        status = TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
    }
    int retry = 0;
    if (status == TYPE_BRIDGE_STATUS_OK) {
      status = type_bridge_staged_transaction_commit(tx, diagnostics);
      type_bridge_execution_failure_v1_t failure;
      retry = status != TYPE_BRIDGE_STATUS_OK && *diagnostics &&
              type_bridge_execution_diagnostics_failure_get_v1(*diagnostics, 0, &failure) ==
                  TYPE_BRIDGE_STATUS_OK &&
              failure.retry_safe && failure.reason == TYPE_BRIDGE_FAILURE_REASON_CONFLICT;
      if (retry && racing && attempt < MAX_ATTEMPTS)
        fprintf(stderr, "conflict %.*s %u\n", (int)failure.code.length, failure.code.data, attempt);
    }
    if (status == TYPE_BRIDGE_STATUS_OK) {
      status = type_bridge_staged_step_rows(bought, rows, diagnostics);
    } else if (racing && checkout && *diagnostics) {
      type_bridge_execution_diagnostic_view_v1_t error;
      const char refusal[] = "query_model_exactly_one";
      if (type_bridge_execution_diagnostics_get_v1(*diagnostics, 0, &error) ==
              TYPE_BRIDGE_STATUS_OK && error.code.length == sizeof(refusal) - 1 &&
          !memcmp(error.code.data, refusal, error.code.length)) {
        printf("[\"failure\",{\"code\":\"%s\"}]\n", refusal);
        type_bridge_execution_diagnostics_close(diagnostics);
        status = TYPE_BRIDGE_STATUS_OK;
      }
    }
    type_bridge_staged_step_free(&bought);
    type_bridge_staged_transaction_close(&tx);
    if (!racing || !retry || attempt == MAX_ATTEMPTS)
      return status;
    type_bridge_execution_diagnostics_close(diagnostics);
  }
}

static type_bridge_status_t pack(type_bridge_database_t *db, type_bridge_proxy_connection_t *proxy,
                                 type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                                 size_t count, type_bridge_execution_diagnostics_t **diagnostics) {
  size_t claimed = 0;
  do {
    type_bridge_rows_result_t *rows = NULL;
    type_bridge_status_t status = race(db, proxy, plan, steps, count, 0, 1, !claimed, &rows, diagnostics);
    if (status != TYPE_BRIDGE_STATUS_OK) {
      type_bridge_execution_diagnostic_view_v1_t error;
      if (*diagnostics && type_bridge_execution_diagnostics_get_v1(*diagnostics, 0, &error) ==
              TYPE_BRIDGE_STATUS_OK && error.code.length == strlen("internal_failure") &&
          !memcmp(error.code.data, "internal_failure", error.code.length)) {
        puts("{\"error\":\"internal_failure\"}");
        type_bridge_execution_diagnostics_close(diagnostics);
        return TYPE_BRIDGE_STATUS_OK;
      }
      return status;
    }
    TRY(type_bridge_rows_result_count(rows, &claimed, diagnostics));
    TRY(print_models(rows, &tb_writes_order_line_model, diagnostics));
    type_bridge_rows_result_free(&rows);
  } while (claimed);
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t run(const char *statement, const char *buyer, const char *route, int racing,
                                type_bridge_execution_diagnostics_t **diagnostics) {
  type_bridge_plan_builder_t *plan = NULL;
  TRY(tb_writes_plan_open(NULL, &plan, diagnostics));
  tb_step_t steps[3];
  size_t count;
  int checkout = !strcmp(statement, "checks_out_a_coke");
  int packing = !strcmp(statement, "takes_the_oldest_open_order");
  if (packing) {
    TRY(takes_the_oldest_open_order(plan, steps, &count));
  } else if (checkout) {
    TRY(checks_out_a_coke(plan, buyer, steps, &count));
  } else if (!strcmp(statement, "buys_a_coke")) {
    TRY(buys_a_coke(plan, buyer, steps, &count));
  } else if (!strcmp(statement, "cancels_an_order")) {
    TRY(cancels_an_order(plan, buyer, steps, &count));
  } else {
    fprintf(stderr, "Missing statement %s\n", statement);
    return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
  }
  const uint32_t answer = TYPE_BRIDGE_PLAN_STEP_ROWS;
  if (!strcmp(route, "plans")) {
    type_bridge_canonical_bytes_t *explanation = NULL;
    for (size_t i = 0; i < count; i += checkout ? 1 : count) {
      uint32_t shape = checkout && i + 1 < count ? TYPE_BRIDGE_PLAN_STEP_ONE : answer;
      TRY(type_bridge_plan_step_explain(plan, &steps[i], checkout ? 1 : count, shape, &explanation,
                                        diagnostics));
      type_bridge_canonical_bytes_close(&explanation);
    }
    type_bridge_plan_builder_free(&plan);
    puts("null");
    return TYPE_BRIDGE_STATUS_OK;
  }

  type_bridge_schema_package_t *package = NULL;
  type_bridge_rows_result_t *rows = NULL;
  TRY(tb_writes_schema_package_open(&package, diagnostics));
  if (!strcmp(route, "direct")) {
    type_bridge_runtime_config_v1_t runtime_config = {
        .struct_size = sizeof(runtime_config), .version = 1, .worker_threads = 1};
    type_bridge_runtime_t *runtime = NULL;
    type_bridge_database_t *database = NULL;
    type_bridge_database_config_t config = {
        .struct_size = sizeof(config),
        .version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION,
        .address = text(getenv("TYPEDB_ADDRESS")),
        .database = text(getenv("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE")),
        .username = text(getenv("TYPEDB_USERNAME")),
        .password = text(getenv("TYPEDB_PASSWORD")),
        .http_port = (uint32_t)strtoul(getenv("TYPEDB_HTTP_PORT"), NULL, 10),
        .tls_mode = TYPE_BRIDGE_TLS_DISABLED};
    TRY(type_bridge_runtime_open_v1(&runtime_config, &runtime, diagnostics));
    TRY(type_bridge_database_open(runtime, package, &config, NULL, &database, diagnostics));
    if (packing && racing)
      TRY(pack(database, NULL, plan, steps, count, diagnostics));
    else
      TRY(racing || checkout ? race(database, NULL, plan, steps, count, checkout, racing, racing, &rows, diagnostics)
               : type_bridge_database_write(database, plan, steps, count, answer, &rows, diagnostics));
    TRY(type_bridge_database_close(&database, diagnostics));
    TRY(type_bridge_runtime_close(&runtime, diagnostics));
  } else {
    type_bridge_proxy_connection_t *proxy = NULL;
    type_bridge_proxy_connection_options_v1_t options = {
        .struct_size = sizeof(options),
        .version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION,
        .endpoint = text(getenv("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT")),
        .tls_mode = TYPE_BRIDGE_TLS_DISABLED};
    TRY(type_bridge_proxy_connection_open_v1(package, &options, NULL, &proxy, diagnostics));
    if (packing && racing)
      TRY(pack(NULL, proxy, plan, steps, count, diagnostics));
    else
      TRY(racing || checkout ? race(NULL, proxy, plan, steps, count, checkout, racing, racing, &rows, diagnostics)
               : type_bridge_proxy_connection_write(proxy, plan, steps, count, answer, &rows, diagnostics));
    TRY(type_bridge_proxy_connection_close(&proxy));
  }
  if (rows)
    TRY(print_models(rows, &tb_writes_order_line_model, diagnostics));
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&plan);
  type_bridge_schema_package_close(&package);
  return TYPE_BRIDGE_STATUS_OK;
}

int main(int argc, char **argv) {
  if (argc != 4 && !(argc == 5 && !strcmp(argv[4], "race")))
    return EXIT_FAILURE;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_status_t status = run(argv[1], argv[2], argv[3], argc == 5, &diagnostics);
  if (status != TYPE_BRIDGE_STATUS_OK && diagnostics) {
    type_bridge_execution_diagnostic_view_v1_t first;
    if (type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &first) == TYPE_BRIDGE_STATUS_OK)
      fprintf(stderr, "%.*s: %.*s\n", (int)first.code.length, first.code.data,
              (int)first.message.length, first.message.data);
  }
  type_bridge_execution_diagnostics_close(&diagnostics);
  return status == TYPE_BRIDGE_STATUS_OK ? EXIT_SUCCESS : EXIT_FAILURE;
}
