/* The design's purchase through the generated step layer, live.
 *   step_purchase direct|proxy ADDRESS HTTP_PORT DATABASE ENDPOINT
 * The database holds item I1 (stock 2, price 40) and account A1 (balance
 * 100). The program explains the purchase offline, writes it once (FIRST,
 * one row: order O1 with buyer balance 60 and item stock 1), stages two
 * counted purchases in one transaction (1, then 0 for lack of stock),
 * counts the purchases with a read (2), unlinks the item from both lines
 * and links it back, reads the buyer once with both lines collected,
 * refuses reading both lines through handles derived with one item, and
 * checks that a read refuses a write. Directly, every statement sent appears in the explanation. Every
 * owner is released on every path, so the sanitizers see no leak. */
#include <shop/models.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <typebridge/type_bridge.h>

#define CHECK(call)                                                        \
  do {                                                                     \
    type_bridge_status_t status_ = (call);                                 \
    if (status_ != TYPE_BRIDGE_STATUS_OK) {                                \
      fprintf(stderr, "line %d: %s returned %d\n", __LINE__, #call,        \
              (int)status_);                                               \
      report(diagnostics);                                                 \
      goto cleanup;                                                        \
    }                                                                      \
  } while (0)
#define EXPECT(condition)                                                  \
  do {                                                                     \
    if (!(condition)) {                                                    \
      fprintf(stderr, "line %d: expected %s\n", __LINE__, #condition);    \
      goto cleanup;                                                        \
    }                                                                      \
  } while (0)

static type_bridge_byte_view_t view(const char *text) {
  type_bridge_byte_view_t value = {(const uint8_t *)text, strlen(text)};
  return value;
}

static void report(type_bridge_execution_diagnostics_t *diagnostics) {
  type_bridge_execution_diagnostic_view_v1_t item;
  if (diagnostics != NULL &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &item) ==
          TYPE_BRIDGE_STATUS_OK)
    fprintf(stderr, "%.*s: %.*s\n", (int)item.code.length,
            (const char *)item.code.data, (int)item.message.length,
            (const char *)item.message.data);
}

static int has_code(type_bridge_execution_diagnostics_t *diagnostics, const char *code) {
  type_bridge_execution_diagnostic_view_v1_t item;
  return diagnostics != NULL &&
         type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &item) == TYPE_BRIDGE_STATUS_OK &&
         item.code.length == strlen(code) && memcmp(item.code.data, code, item.code.length) == 0;
}

/* Provider statements the direct database sent, as raw JSON strings. */
static char *statements[16];
static size_t statement_count;
static void TYPE_BRIDGE_CALL listen(type_bridge_byte_view_t json, void *context) {
  const char *name = "\"type_bridge.io.provider.statement\"";
  const char *key = "\"statement\":";
  char *text, *start, *end;
  (void)context;
  text = malloc(json.length + 1);
  if (text == NULL) return;
  memcpy(text, json.data, json.length);
  text[json.length] = 0;
  start = strstr(text, key);
  if (strstr(text, name) == NULL || start == NULL || statement_count == 16) {
    free(text);
    return;
  }
  start += strlen(key);
  for (end = start + 1; *end && *end != '"'; ++end)
    if (*end == '\\' && end[1]) ++end;
  if (*end == '"') end[1] = 0;
  memmove(text, start, strlen(start) + 1);
  statements[statement_count++] = text;
}

/* The purchase's three steps on plan `p`, for order `order`. */
static type_bridge_status_t purchase(type_bridge_plan_builder_t *p, const char *order,
                                     uint32_t steps[3]) {
  type_bridge_status_t status;
  shop_item_handle_t item;
  shop_account_handle_t buyer;
#define TRY(call) if ((status = (call)) != TYPE_BRIDGE_STATUS_OK) return status
  TRY(shop_item_get(p, "I1", &item));
  TRY(shop_item_where(p, &item, tb_integer_64_gt(shop_item_plan_stock(p, item), tb_integer_64(0))));
  TRY(shop_account_get(p, "A1", &buyer));
  TRY(shop_account_where(p, &buyer, tb_integer_64_ge(shop_account_plan_balance(p, buyer),
                                                     shop_item_plan_price(p, item))));
  TRY(shop_item_set(p, item, &(shop_item_set_t){
      .stock = tb_integer_64_sub(shop_item_plan_stock(p, item), tb_integer_64(1))}, &steps[0]));
  TRY(shop_account_set(p, buyer, &(shop_account_set_t){
      .balance = tb_integer_64_sub(shop_account_plan_balance(p, buyer),
                                   shop_item_plan_price(p, item))}, &steps[1]));
  TRY(shop_order_line_insert(p, &(shop_order_line_values_t){
      .order_id = order, .has_order_id = true, .quantity = 1, .has_quantity = true,
      .buyer = buyer, .item = item}, &steps[2], NULL));
#undef TRY
  return TYPE_BRIDGE_STATUS_OK;
}

int main(int argc, char **argv) {
  int failed = 1, direct;
  size_t count = 0, index;
  int64_t number = -1;
  uint32_t first[3], second[3], third[3], rows_step = 0;
  shop_order_line_handle_t lines;
  const shop_order_line_plan_view_t *line = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_proxy_connection_t *proxy = NULL;
  /* Handles derived with tighter limits, then with looser ones. */
  type_bridge_database_t *derived_database[2] = {NULL, NULL};
  type_bridge_proxy_connection_t *derived_proxy[2] = {NULL, NULL};
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_canonical_bytes_t *explanation = NULL;
  type_bridge_rows_result_t *rows = NULL, *counted[2] = {NULL, NULL};
  type_bridge_staged_transaction_t *tx = NULL;
  type_bridge_staged_step_t *staged[2] = {NULL, NULL};
  type_bridge_byte_view_t explained = {NULL, 0};
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t config;
  type_bridge_proxy_connection_options_v1_t options;
  if (argc != 6) return 2;
  direct = strcmp(argv[1], "direct") == 0;

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = 1u;
  runtime_config.worker_threads = 1u;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  CHECK(shop_schema_package_open(&package, &diagnostics));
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
    CHECK(type_bridge_database_open(runtime, package, &config, NULL, &database,
                                    &diagnostics));
    CHECK(type_bridge_debug_listener_set(database, listen, NULL));
  } else {
    memset(&options, 0, sizeof(options));
    options.struct_size = (uint32_t)sizeof(options);
    options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
    options.endpoint = view(argv[5]);
    options.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    CHECK(type_bridge_proxy_connection_open_v1(package, &options, NULL, &proxy,
                                               &diagnostics));
  }

  CHECK(shop_plan_open(NULL, &p, &diagnostics));
  CHECK(purchase(p, "O1", first));

  /* Explain needs no connection; then write the purchase once. */
  CHECK(type_bridge_plan_step_explain(p, first, 3, TYPE_BRIDGE_PLAN_STEP_FIRST, &explanation,
                                      &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(explanation, &explained));
  if (direct)
    CHECK(type_bridge_database_write(database, p, first, 3, TYPE_BRIDGE_PLAN_STEP_FIRST, &rows,
                                     &diagnostics));
  else
    CHECK(type_bridge_proxy_connection_write(proxy, p, first, 3, TYPE_BRIDGE_PLAN_STEP_FIRST,
                                             &rows, &diagnostics));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 1);
  CHECK(shop_order_line_at(rows, 0, 0, &line, &diagnostics));
  EXPECT(line->has_order_id && strcmp(line->order_id, "O1") == 0);
  EXPECT(line->buyer_count == 1 && line->buyer[0].has_balance && line->buyer[0].balance == 60);
  EXPECT(line->item_count == 1 && line->item[0].has_stock && line->item[0].stock == 1);
  if (direct) {
    EXPECT(statement_count > 0);
    for (index = 0; index < statement_count; ++index) {
      size_t length = strlen(statements[index]), at;
      int found = 0;
      for (at = 0; !found && at + length <= explained.length; ++at)
        found = memcmp(explained.data + at, statements[index], length) == 0;
      EXPECT(found);
    }
  }
  type_bridge_rows_result_free(&rows);
  EXPECT(rows == NULL && line != NULL);
  line = NULL;

  /* Two counted purchases staged in one transaction. */
  CHECK(purchase(p, "O2", second));
  CHECK(purchase(p, "O3", third));
  if (direct)
    CHECK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
                                           &diagnostics));
  else
    CHECK(type_bridge_proxy_connection_transaction(proxy, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
                                                   &diagnostics));
  CHECK(type_bridge_staged_transaction_stage_step(tx, p, second, 3, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                                  &staged[0], &diagnostics));
  CHECK(type_bridge_staged_transaction_stage_step(tx, p, third, 3, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                                  &staged[1], &diagnostics));
  CHECK(type_bridge_staged_transaction_commit(tx, &diagnostics));
  for (index = 0; index < 2; ++index) {
    CHECK(type_bridge_staged_step_rows(staged[index], &counted[index], &diagnostics));
    CHECK(type_bridge_rows_result_integer_64(counted[index], 0, 0, &number, &diagnostics));
    EXPECT(number == (index == 0 ? 1 : 0));
  }

  /* A handle derived with one item refuses reading both lines, and one
   * derived from it with looser limits is clamped to it; the parent reads. */
  {
    type_bridge_query_execution_limits_v1_t tight = TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
    type_bridge_query_execution_limits_v1_t loose = TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT;
    tight.items = 1;
    CHECK(shop_order_line_all(p, &lines));
    CHECK(shop_order_line_rows(p, lines, &rows_step));
    if (direct) {
      CHECK(type_bridge_database_with_limits(database, &tight, &derived_database[0], &diagnostics));
      CHECK(type_bridge_database_with_limits(derived_database[0], &loose, &derived_database[1],
                                             &diagnostics));
    } else {
      CHECK(type_bridge_proxy_connection_with_limits(proxy, &tight, &derived_proxy[0], &diagnostics));
      CHECK(type_bridge_proxy_connection_with_limits(derived_proxy[0], &loose, &derived_proxy[1],
                                                     &diagnostics));
    }
    for (index = 0; index < 2; ++index) {
      EXPECT((direct ? type_bridge_database_read(derived_database[index], p, &rows_step, 1,
                                                 TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, &diagnostics)
                     : type_bridge_proxy_connection_read(derived_proxy[index], p, &rows_step, 1,
                                                         TYPE_BRIDGE_PLAN_STEP_ROWS, &rows,
                                                         &diagnostics)) != TYPE_BRIDGE_STATUS_OK);
      EXPECT(rows == NULL && has_code(diagnostics, "processed_item_limit"));
      type_bridge_execution_diagnostics_close(&diagnostics);
    }
    if (direct)
      CHECK(type_bridge_database_read(database, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                      &rows, &diagnostics));
    else
      CHECK(type_bridge_proxy_connection_read(proxy, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                              &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 2);
    type_bridge_rows_result_free(&rows);
  }

  /* A read counts both purchases and refuses a write. */
  CHECK(shop_order_line_all(p, &lines));
  CHECK(shop_order_line_rows(p, lines, &rows_step));
  if (direct)
    CHECK(type_bridge_database_read(database, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                    &rows, &diagnostics));
  else
    CHECK(type_bridge_proxy_connection_read(proxy, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                            &rows, &diagnostics));
  CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
  EXPECT(number == 2);
  type_bridge_rows_result_free(&rows);

  /* Unlink the item from both lines, then link it back: two rows each. */
  for (index = 0; index < 2; ++index) {
    shop_item_handle_t item;
    CHECK(shop_order_line_all(p, &lines));
    CHECK(shop_item_get(p, "I1", &item));
    CHECK((index == 0 ? shop_order_line_unlink_item : shop_order_line_link_item)(
        p, lines, item, &rows_step));
    if (direct)
      CHECK(type_bridge_database_write(database, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                       &rows, &diagnostics));
    else
      CHECK(type_bridge_proxy_connection_write(proxy, p, &rows_step, 1,
                                               TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 2);
    type_bridge_rows_result_free(&rows);
  }

  /* The buyer once, with both lines collected: balance 20 after O1 and O2. */
  {
    shop_account_handle_t buyer;
    const shop_account_plan_view_t *account = NULL;
    const shop_order_line_plan_view_t *member = NULL;
    uint32_t kinds[2] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT};
    uint32_t ids[2];
    CHECK(shop_account_get(p, "A1", &buyer));
    CHECK(shop_order_line_all(p, &lines));
    CHECK(shop_order_line_where(p, &lines, shop_order_line_links_buyer(p, lines, buyer)));
    ids[0] = buyer.binding;
    ids[1] = lines.binding;
    CHECK(type_bridge_plan_step_select(p, kinds, ids, 2, &rows_step));
    if (direct)
      CHECK(type_bridge_database_read(database, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ONE,
                                      &rows, &diagnostics));
    else
      CHECK(type_bridge_proxy_connection_read(proxy, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ONE,
                                              &rows, &diagnostics));
    CHECK(shop_account_at(rows, 0, 0, &account, &diagnostics));
    EXPECT(account->has_balance && account->balance == 20);
    CHECK(type_bridge_rows_result_collect_count(rows, 0, 1, &count, &diagnostics));
    EXPECT(count == 2);
    for (index = 0; index < count; ++index) {
      CHECK(shop_order_line_collect_at(rows, 0, 1, index, &member, &diagnostics));
      EXPECT(member->has_order_id && (strcmp(member->order_id, "O1") == 0 ||
                                      strcmp(member->order_id, "O2") == 0));
    }
    type_bridge_rows_result_free(&rows);
  }
  EXPECT((direct ? type_bridge_database_read(database, p, first, 3, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                              &rows, &diagnostics)
                 : type_bridge_proxy_connection_read(proxy, p, first, 3,
                                                     TYPE_BRIDGE_PLAN_STEP_ROWS, &rows,
                                                     &diagnostics)) != TYPE_BRIDGE_STATUS_OK);
  EXPECT(rows == NULL && diagnostics != NULL);
  failed = 0;

cleanup:
  for (index = 0; index < 2; ++index) {
    type_bridge_rows_result_free(&counted[index]);
    type_bridge_staged_step_free(&staged[index]);
  }
  type_bridge_rows_result_free(&rows);
  type_bridge_staged_transaction_close(&tx);
  type_bridge_canonical_bytes_close(&explanation);
  type_bridge_plan_builder_free(&p);
  type_bridge_execution_diagnostics_close(&diagnostics);
  /* Parents close first: a derived handle outlives its parent. */
  if (proxy != NULL && type_bridge_proxy_connection_close(&proxy) != TYPE_BRIDGE_STATUS_OK)
    failed = 1;
  if (database != NULL &&
      type_bridge_database_close(&database, &diagnostics) != TYPE_BRIDGE_STATUS_OK)
    failed = 1;
  for (index = 0; index < 2; ++index) {
    if (derived_proxy[index] != NULL &&
        type_bridge_proxy_connection_close(&derived_proxy[index]) != TYPE_BRIDGE_STATUS_OK)
      failed = 1;
    if (derived_database[index] != NULL &&
        type_bridge_database_close(&derived_database[index], &diagnostics) !=
            TYPE_BRIDGE_STATUS_OK)
      failed = 1;
  }
  type_bridge_execution_diagnostics_close(&diagnostics);
  type_bridge_schema_package_close(&package);
  if (runtime != NULL &&
      type_bridge_runtime_close(&runtime, &diagnostics) != TYPE_BRIDGE_STATUS_OK)
    failed = 1;
  type_bridge_execution_diagnostics_close(&diagnostics);
  for (index = 0; index < statement_count; ++index) free(statements[index]);
  return failed;
}
