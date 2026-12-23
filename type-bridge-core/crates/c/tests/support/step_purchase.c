/* The design's purchase through the generated step layer, live.
 *   step_purchase offline | direct|proxy ADDRESS HTTP_PORT DATABASE ENDPOINT
 * The database holds item I1 (stock 2, price 40) and account A1 (balance
 * 100). The program explains the purchase offline, writes it once (FIRST,
 * one row: order O1 with buyer balance 60 and item stock 1), stages two
 * counted purchases in one transaction (1, then 0 for lack of stock),
 * tries again after a restock with too little credit, checks the remaining
 * stock, counts the purchases with a read (2), unlinks the item from both lines
 * and links it back, reads the buyer once with both lines collected,
 * refuses reading both lines through handles derived with one item,
 * reads item I1 and a missing key by key (rows, ONE, FIRST), inserts
 * literal accounts (rows, ONE, and behind a match of account A1), and
 * checks that a read refuses a write. Directly, every statement sent appears in the explanation. Every
 * owner is released on every path, so the sanitizers see no leak. */
#include <shop/models.h>
#include "step_checks.h"

/* The Rust harness decodes the direct write's JSON trace and compares its
 * provider statements with the explanation that follows it on stdout. */
static void TYPE_BRIDGE_CALL listen(type_bridge_byte_view_t json, void *context) {
  (void)context;
  fwrite(json.data, 1, json.length, stdout);
  putchar('\n');
}

/* Match the buyer and item before the first write, even when the buyer cannot pay. */
static type_bridge_status_t purchase(type_bridge_plan_builder_t *p, const char *order,
                                     tb_step_t steps[4]) {
  type_bridge_status_t status;
  shop_item_handle_t item;
  shop_account_handle_t buyer;
#define TRY(call) if ((status = (call)) != TYPE_BRIDGE_STATUS_OK) return status
  TRY(shop_item_get(p, "I1", &item));
  TRY(shop_item_where(p, &item, tb_integer_64_gt(shop_item_plan_stock(p, item), tb_integer_64(0))));
  TRY(shop_account_get(p, "A1", &buyer));
  TRY(shop_account_where(p, &buyer, tb_integer_64_ge(shop_account_plan_balance(p, buyer),
                                                     shop_item_plan_price(p, item))));
  TRY(shop_account_rows(p, buyer, &steps[0]));
  TRY(shop_item_set(p, item, &(shop_item_set_t){
      .stock = tb_integer_64_sub(shop_item_plan_stock(p, item), tb_integer_64(1))}, &steps[1]));
  TRY(shop_account_set(p, buyer, &(shop_account_set_t){
      .balance = tb_integer_64_sub(shop_account_plan_balance(p, buyer),
                                   shop_item_plan_price(p, item))}, &steps[2]));
  TRY(shop_order_line_insert(p, &(shop_order_line_values_t){
      .order_id = order, .has_order_id = true, .quantity = 1,
      .buyer = buyer, .item = item}, &steps[3], NULL));
#undef TRY
  return TYPE_BRIDGE_STATUS_OK;
}

/* Rows returned by writes use the same typed readers on either connection. */
static type_bridge_status_t write_rows(type_bridge_database_t *db, type_bridge_proxy_connection_t *proxy,
                                       type_bridge_plan_builder_t *p, const tb_step_t *steps, size_t n,
                                       type_bridge_rows_result_t **rows, type_bridge_execution_diagnostics_t **diag) {
  return db ? type_bridge_database_write(db, p, steps, n, TYPE_BRIDGE_PLAN_STEP_ROWS, rows, diag)
            : type_bridge_proxy_connection_write(proxy, p, steps, n, TYPE_BRIDGE_PLAN_STEP_ROWS, rows, diag);
}

/* A connection and a plan each name query limits. Where both name one, the
 * stricter value holds; where one does, its value; else the default. A
 * request over a proxy is also held to the server's own limits: this test's
 * server allows 384 Boolean terms. Returns 0 when all hold. */
static int query_limits(type_bridge_runtime_t *runtime, type_bridge_schema_package_t *package,
                        const type_bridge_database_config_t *config,
                        const type_bridge_proxy_connection_options_v1_t *options) {
  /* 130 conditions need more than the default 256 Boolean terms, 10 more
   * than eight, 200 more than the 384 of the proxy server. The last two
   * fields are the selected slots each side names; zero names nothing. */
  const int direct = config != NULL;
  const struct { uint64_t connection, plan; int few, many, most; uint64_t slots, plan_slots; } cases[] = {
      {0, 0, 1, 0, 0, 0, 0},          {512, 0, 1, 1, direct, 0, 0},
      {8, 0, 0, 0, 0, 0, 0},          {0, 512, 1, 1, direct, 0, 0},
      {8, 512, 0, 0, 0, 0, 0},        {512, 8, 0, 0, 0, 0, 0},
      {512, 512, 1, 1, direct, 0, 0}, {512, 256, 1, 0, 0, 0, 0},
      {256, 512, 1, 0, 0, 0, 0},      {512, 0, 1, 1, direct, 0, 65},
      {0, 512, 1, 1, direct, 64, 0},  {8, 0, 0, 0, 0, 0, 65},
      {0, 8, 0, 0, 0, 64, 0},         {0, 0, 1, 0, 0, 64, 65},
  };
  int failed = 1;
  size_t index, count, n;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_proxy_connection_t *proxy = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  for (index = 0; index < sizeof(cases) / sizeof(cases[0]); ++index) {
    type_bridge_query_limit_override_v1_t limits[2], own[2];
    size_t limit_count = 0, own_count = 0;
    type_bridge_plan_options_t plan_options = TYPE_BRIDGE_PLAN_OPTIONS_VERSION_INIT;
#define NAMED(array, used, name, amount) \
  if ((amount) != 0)                     \
  array[used++] = (type_bridge_query_limit_override_v1_t){(const uint8_t *)name, sizeof(name) - 1, amount}
    NAMED(limits, limit_count, "boolean_terms", cases[index].connection);
    NAMED(limits, limit_count, "selected_slots", cases[index].slots);
    NAMED(own, own_count, "boolean_terms", cases[index].plan);
    NAMED(own, own_count, "selected_slots", cases[index].plan_slots);
#undef NAMED
    plan_options.query_limits = own;
    plan_options.query_limit_count = own_count;
    if (config != NULL)
      CHECK(type_bridge_database_open_with_query_limits(runtime, package, config, limits,
                                                        limit_count, NULL,
                                                        &database, &diagnostics));
    else
      CHECK(type_bridge_proxy_connection_open_with_query_limits_v1(
          package, options, limits, limit_count, NULL, &proxy, &diagnostics));
    CHECK(shop_plan_open(own_count != 0 ? &plan_options : NULL, &p, &diagnostics));
    for (size_t size = 0; size < 3; ++size) {
      const int runs = size == 0 ? cases[index].few : size == 1 ? cases[index].many : cases[index].most;
      type_bridge_status_t status;
      shop_item_handle_t item;
      tb_step_t step;
      char sku[8];
      count = size == 0 ? 10 : size == 1 ? 130 : 200;
      CHECK(shop_item_all(p, &item));
      for (n = 0; n < count; ++n) {
        snprintf(sku, sizeof(sku), "S%u", (unsigned)n);
        CHECK(shop_item_where(p, &item, tb_string_ne(shop_item_plan_sku(p, item), tb_string(view(sku)))));
      }
      CHECK(shop_item_rows(p, item, &step));
      status = database != NULL
                   ? type_bridge_database_read(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                               &rows, &diagnostics)
                   : type_bridge_proxy_connection_read(proxy, p, &step, 1,
                                                       TYPE_BRIDGE_PLAN_STEP_ROWS, &rows,
                                                       &diagnostics);
      if (runs) {
        CHECK(status);
        type_bridge_rows_result_free(&rows);
      } else {
        EXPECT(status != TYPE_BRIDGE_STATUS_OK &&
               has_code(diagnostics, "query_plan_write_term_limit"));
        type_bridge_execution_diagnostics_close(&diagnostics);
      }
    }
    type_bridge_plan_builder_free(&p);
    if (database != NULL) CHECK(type_bridge_database_close(&database, &diagnostics));
    if (proxy != NULL) CHECK(type_bridge_proxy_connection_close(&proxy));
  }
  failed = 0;
cleanup:
  if (failed) fprintf(stderr, "query limits case %u\n", (unsigned)index);
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  type_bridge_execution_diagnostics_close(&diagnostics);
  if (database != NULL) (void)type_bridge_database_close(&database, &diagnostics);
  if (proxy != NULL) (void)type_bridge_proxy_connection_close(&proxy);
  return failed;
}

static int bulk_and_clear(type_bridge_database_t *db, type_bridge_proxy_connection_t *proxy) {
  int failed = 1;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_canonical_bytes_t *explanation = NULL;
  type_bridge_byte_view_t text;
  const shop_item_plan_view_t *item = NULL;
  const shop_account_plan_view_t *account = NULL;
  const shop_order_line_plan_view_t *line = NULL;
  shop_item_handle_t h;
  shop_account_handle_t buyer;
  shop_order_line_handle_t lines;
  tb_step_t steps[3];
  size_t count = 0;
  enum { batch = 10000 };
  int64_t total = 0;
  tb_step_t counted;
  shop_item_values_t *values = NULL;
  char (*keys)[16] = NULL;
  shop_item_handle_t from_item;
  shop_account_handle_t from_buyer;
  type_bridge_canonical_bytes_t *printed = NULL;
  CHECK(shop_plan_open(NULL, &p, &diagnostics));
  /* Explain two input shapes without using either connection. */
  shop_item_values_t pair[2] = {{.sku = "B0", .price = 3, .has_price = true},
                                {.sku = "new", .price = 3, .has_price = true}};
  pair[0].has_stock = true;
  pair[0].stock = 10;
  if (db == NULL && proxy == NULL) {
    CHECK(shop_item_insert_many(p, pair, 2, steps));
    CHECK(type_bridge_plan_step_explain(p, steps, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &explanation, &diagnostics));
    CHECK(type_bridge_canonical_bytes_view(explanation, &text));
    size_t separators = 0;
    for (size_t i = 1; i < text.length; ++i)
      if (text.data[i - 1] == '\n' && text.data[i] == '\n') ++separators;
    EXPECT(separators == 1);
    type_bridge_canonical_bytes_close(&explanation);

    tb_step_t recorded;
    shop_item_handle_t created;
    CHECK(shop_item_insert(p, &pair[0], &recorded, &created));
    CHECK(type_bridge_plan_step_explain(p, &recorded, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                        &explanation, &diagnostics));
    type_bridge_canonical_bytes_close(&explanation);
    /* Reuse the successful write's output slot for each refused call. */
#define REFUSES_STEP(call) do {                                          \
      steps[0] = recorded;                                               \
      EXPECT((call) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);             \
      EXPECT(steps[0]._recording == NULL && steps[0]._id == 0u);         \
    } while (0)
    pair[1].sku = NULL;
    REFUSES_STEP(shop_item_insert(p, &pair[1], steps, &created));
    EXPECT(created.recording == NULL && created.model_ordinal == 0u && created.binding == 0u);
    EXPECT(type_bridge_plan_step_explain(p, steps, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                         &explanation, &diagnostics) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(explanation == NULL);
    type_bridge_execution_diagnostics_close(&diagnostics);
    CHECK(shop_item_all(p, &created));
    REFUSES_STEP(shop_item_put(p, NULL, steps, &created));
    EXPECT(created.recording == NULL && created.model_ordinal == 0u && created.binding == 0u);
    REFUSES_STEP(shop_item_insert_many(p, pair, 2, steps));
    REFUSES_STEP(shop_item_put_many(p, NULL, 1, steps));
    REFUSES_STEP(shop_item_set(p, created, NULL, steps));
    REFUSES_STEP(shop_item_delete(p, created, steps));
    REFUSES_STEP(shop_item_rows(p, created, steps));
    CHECK(shop_order_line_all(p, &lines));
    REFUSES_STEP(shop_order_line_link_item(p, lines, created, steps));
    REFUSES_STEP(shop_order_line_unlink_item(p, lines, created, steps));
#undef REFUSES_STEP
    /* A borrowed string in a later row is fenced before any output write. */
    union { tb_step_t step; char key[sizeof(tb_step_t)]; } overlap = {.key = "retained"};
    pair[1].sku = overlap.key;
    EXPECT(shop_item_put_many(p, pair, 2, &overlap.step) == TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(strcmp(overlap.key, "retained") == 0);
    EXPECT(shop_order_line_insert_json(p, view(overlap.key), &overlap.step, NULL) ==
           TYPE_BRIDGE_STATUS_INVALID_ARGUMENT);
    EXPECT(strcmp(overlap.key, "retained") == 0);
    /* An invalid second record prevents the entire list from building. */
    CHECK(shop_order_line_insert_many_json(
        p, view("[{\"buyer\":{\"account-id\":\"A1\"},\"item\":{\"sku\":\"B0\"},\"quantity\":1},"
                "{\"buyer\":{\"account-id\":\"A1\"},\"item\":{\"sku\":1},\"quantity\":1}]"), steps));
    EXPECT(type_bridge_plan_step_explain(p, steps, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                         &explanation, &diagnostics) != TYPE_BRIDGE_STATUS_OK);
    EXPECT(explanation == NULL && has_code(diagnostics, "json_value_invalid"));
    failed = 0;
    goto cleanup;
  }

  values = calloc(batch, sizeof(*values));
  keys = calloc(batch, sizeof(*keys));
  EXPECT(values && keys);
  for (size_t i = 0; i < batch; ++i) {
    snprintf(keys[i], sizeof(*keys), "B%zu", i);
    values[i] = (shop_item_values_t){.sku = keys[i], .price = 3, .has_price = true,
                                    .stock = 10, .has_stock = true};
  }
  CHECK(shop_item_insert_many(p, values, batch, steps));
  /* Counted, the first half of the batch again under new keys runs as two
   * statements (4096 and 904 rows), each ending in `reduce $n = count;`;
   * their counts add up to the rows written. */
  for (size_t i = 0; i < batch / 2; ++i) snprintf(keys[i], sizeof(*keys), "C%zu", i);
  CHECK(shop_item_insert_many(p, values, batch / 2, &counted));
  free(keys); keys = NULL;
  free(values); values = NULL;
  CHECK(db ? type_bridge_database_write(db, p, &counted, 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows, &diagnostics)
           : type_bridge_proxy_connection_write(proxy, p, &counted, 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows,
                                                &diagnostics));
  CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &total, &diagnostics));
  EXPECT(total == batch / 2);
  type_bridge_rows_result_free(&rows);
  CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == batch);
  for (size_t i = 0; i < count; ++i) {
    char sku[32];
    snprintf(sku, sizeof(sku), "B%zu", i);
    CHECK(shop_item_at(rows, i, 0, &item, &diagnostics));
    EXPECT(strcmp(item->sku, sku) == 0 && item->has_price && item->price == 3 &&
           item->has_stock && item->stock == 10);
  }
  type_bridge_rows_result_free(&rows);
  /* The first put finds B0 and creates new; repeating it finds both. */
  CHECK(shop_item_put_many(p, pair, 2, steps));
  for (size_t i = 0; i < 2; ++i) {
    CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 2);
    bool found_b0 = false, found_new = false;
    for (size_t j = 0; j < count; ++j) {
      CHECK(shop_item_at(rows, j, 0, &item, &diagnostics));
      found_b0 |= strcmp(item->sku, "B0") == 0 && item->has_stock;
      found_new |= strcmp(item->sku, "new") == 0 && !item->has_stock;
    }
    EXPECT(found_b0 && found_new);
    type_bridge_rows_result_free(&rows);
  }
  CHECK(shop_item_all(p, &h));
  CHECK(shop_item_rows(p, h, steps));
  CHECK(db ? type_bridge_database_read(db, p, steps, 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows, &diagnostics)
           : type_bridge_proxy_connection_read(proxy, p, steps, 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows, &diagnostics));
  CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &total, &diagnostics));
  EXPECT(total == batch + batch / 2 + 2); /* the counted half, I1 and new */
  type_bridge_rows_result_free(&rows);

  CHECK(shop_item_get(p, "B0", &h));
  CHECK(shop_account_get(p, "A1", &buyer));
  CHECK(shop_account_where(p, &buyer, tb_integer_64_ge(shop_account_plan_balance(p, buyer),
                                                       shop_item_plan_price(p, h))));
  CHECK(shop_account_set(p, buyer, &(shop_account_set_t){.balance = tb_integer_64(15)}, &steps[0]));
  CHECK(shop_item_set(p, h, &(shop_item_set_t){.stock = tb_integer_64_none(),
                                              .price = tb_integer_64(7)}, &steps[1]));
  uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL};
  uint32_t ids[] = {h.binding, buyer.binding};
  CHECK(type_bridge_plan_step_select(p, kinds, ids, 2, &steps[2]));
  CHECK(write_rows(db, proxy, p, steps, 3, &rows, &diagnostics));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 1);
  CHECK(shop_item_at(rows, 0, 0, &item, &diagnostics));
  CHECK(shop_account_at(rows, 0, 1, &account, &diagnostics));
  EXPECT(strcmp(item->sku, "B0") == 0 && !item->has_stock && item->has_price && item->price == 7);
  EXPECT(strcmp(account->account_id, "A1") == 0 && account->has_balance && account->balance == 15);
  CHECK(shop_item_get_from_view(p, item, &from_item));
  CHECK(shop_account_get_from_view(p, account, &from_buyer));
  type_bridge_rows_result_free(&rows);
  CHECK(shop_item_set(p, h, &(shop_item_set_t){.price = tb_integer_64_none()}, steps));
  CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
  type_bridge_rows_result_free(&rows);
  CHECK(shop_item_rows(p, h, steps));
  CHECK(db ? type_bridge_database_read(db, p, steps, 1, TYPE_BRIDGE_PLAN_STEP_ONE, &rows, &diagnostics)
           : type_bridge_proxy_connection_read(proxy, p, steps, 1, TYPE_BRIDGE_PLAN_STEP_ONE, &rows, &diagnostics));
  CHECK(shop_item_at(rows, 0, 0, &item, &diagnostics));
  EXPECT(!item->has_stock && !item->has_price);
  type_bridge_rows_result_free(&rows);

  CHECK(shop_order_line_all(p, &lines));
  CHECK(shop_order_line_set(p, lines, &(shop_order_line_set_t){.order_id = tb_string(view("changed")),
                                                             .quantity = tb_integer_64_none()}, steps));
  EXPECT(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics) != TYPE_BRIDGE_STATUS_OK);
  EXPECT(rows == NULL && has_code(diagnostics, "query_plan_required_field_delete"));
  type_bridge_execution_diagnostics_close(&diagnostics);
  CHECK(shop_order_line_rows(p, lines, steps));
  CHECK(db ? type_bridge_database_read(db, p, steps, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, &diagnostics)
           : type_bridge_proxy_connection_read(proxy, p, steps, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, &diagnostics));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 2);
  for (size_t i = 0; i < count; ++i) {
    CHECK(shop_order_line_at(rows, i, 0, &line, &diagnostics));
    EXPECT(line->quantity == 1 && line->has_order_id &&
           (strcmp(line->order_id, "O1") == 0 || strcmp(line->order_id, "O2") == 0));
  }
  type_bridge_rows_result_free(&rows);
  /* Lines of items B1, nobody and B2, bought by A1, each row naming its
   * players by key: one statement, and TypeDB writes a line for each item
   * its match finds, two of three. */
  {
    shop_item_handle_t wanted[3];
    shop_account_handle_t payer;
    shop_order_line_values_t bought[3];
    CHECK(shop_account_get(p, "A1", &payer));
    CHECK(shop_item_get(p, "B1", &wanted[0]));
    CHECK(shop_item_get(p, "nobody", &wanted[1]));
    CHECK(shop_item_get(p, "B2", &wanted[2]));
    for (size_t i = 0; i < 3; ++i)
      bought[i] = (shop_order_line_values_t){.quantity = 1, .buyer = payer, .item = wanted[i]};
    CHECK(shop_order_line_insert_many(p, bought, 3, &counted));
    CHECK(db ? type_bridge_database_write(db, p, &counted, 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows, &diagnostics)
             : type_bridge_proxy_connection_write(proxy, p, &counted, 1, TYPE_BRIDGE_PLAN_STEP_COUNT, &rows,
                                                  &diagnostics));
    CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &total, &diagnostics));
    EXPECT(total == 2);
    type_bridge_rows_result_free(&rows);
  }
  /* The key matches outlive the result. Replace B0 before using the
   * original view's handle. Its new holder has a different price. */
  {
    const shop_item_values_t replacement = {.sku = "B0", .price = 99, .has_price = true};
    CHECK(shop_item_delete(p, from_item, steps));
    CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
    type_bridge_rows_result_free(&rows);
    CHECK(shop_item_insert(p, &replacement, steps, NULL));
    CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
    type_bridge_rows_result_free(&rows);
    shop_order_line_values_t bought = {.quantity = 1, .buyer = from_buyer, .item = from_item,
                                        .has_order_id = true, .order_id = "O3"};
    CHECK(shop_order_line_insert(p, &bought, steps, NULL));
    CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
    CHECK(shop_order_line_at(rows, 0, 0, &line, &diagnostics));
    EXPECT(line->item_count == 1 && line->item[0].has_price && line->item[0].price == 99);
    CHECK(shop_order_line_view_to_json(rows, line, &printed, &diagnostics));
    type_bridge_rows_result_free(&rows);
    CHECK(type_bridge_canonical_bytes_view(printed, &text));
    const char wanted[] = "{\"buyer\":{\"account-id\":\"A1\"},\"item\":{\"sku\":\"B0\"},"
                          "\"order-id\":\"O3\",\"quantity\":1}";
    EXPECT(text.length == sizeof(wanted) - 1 && memcmp(text.data, wanted, text.length) == 0);
    CHECK(shop_order_line_put_json(p, text, steps, NULL));
    type_bridge_canonical_bytes_close(&printed);
    CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 1);
    CHECK(shop_order_line_at(rows, 0, 0, &line, &diagnostics));
    EXPECT(line->item_count == 1 && strcmp(line->item[0].sku, "B0") == 0);
    type_bridge_rows_result_free(&rows);
    CHECK(shop_order_line_insert_many_json(
        p, view("[{\"buyer\":{\"account-id\":\"A1\"},\"item\":{\"sku\":\"B3\"},\"quantity\":2},"
                "{\"buyer\":{\"account-id\":\"A1\"},\"item\":{\"sku\":\"gone\"},\"quantity\":2}]"), steps));
    CHECK(write_rows(db, proxy, p, steps, 1, &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 1);
    CHECK(shop_order_line_at(rows, 0, 0, &line, &diagnostics));
    EXPECT(line->item_count == 1 && strcmp(line->item[0].sku, "B3") == 0);
    type_bridge_rows_result_free(&rows);
  }
  failed = 0;
cleanup:
  type_bridge_canonical_bytes_close(&printed);
  free(keys);
  free(values);
  type_bridge_canonical_bytes_close(&explanation);
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  type_bridge_execution_diagnostics_close(&diagnostics);
  return failed;
}

int main(int argc, char **argv) {
  int failed = 1, direct;
  size_t count = 0, index;
  int64_t number = -1;
  tb_step_t first[4], second[4], third[4], rows_step;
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
  if (argc == 2 && strcmp(argv[1], "offline") == 0) return bulk_and_clear(NULL, NULL);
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
  /* The provider trace must contain only the purchase that follows. */
  for (index = 0; index < 2; ++index) {
    CHECK((index == 0 ? shop_item_insert_many : shop_item_put_many)(p, NULL, 0, &rows_step));
    CHECK(write_rows(database, proxy, p, &rows_step, 1, &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 0);
    CHECK(type_bridge_rows_result_column_count(rows, &count, &diagnostics));
    EXPECT(count == 1);
    type_bridge_rows_result_free(&rows);
  }
  CHECK(purchase(p, "O1", first));

  /* Explain needs no connection; then write the purchase once. */
  CHECK(type_bridge_plan_step_explain(p, first, 4, TYPE_BRIDGE_PLAN_STEP_FIRST, &explanation,
                                      &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(explanation, &explained));
  if (direct)
    CHECK(type_bridge_database_write(database, p, first, 4, TYPE_BRIDGE_PLAN_STEP_FIRST, &rows,
                                     &diagnostics));
  else
    CHECK(type_bridge_proxy_connection_write(proxy, p, first, 4, TYPE_BRIDGE_PLAN_STEP_FIRST,
                                             &rows, &diagnostics));
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  EXPECT(count == 1);
  CHECK(shop_order_line_at(rows, 0, 0, &line, &diagnostics));
  EXPECT(line->has_order_id && strcmp(line->order_id, "O1") == 0);
  EXPECT(line->buyer_count == 1 && line->buyer[0].has_balance && line->buyer[0].balance == 60);
  EXPECT(line->item_count == 1 && line->item[0].has_stock && line->item[0].stock == 1);
  if (direct) {
    CHECK(type_bridge_debug_listener_set(database, NULL, NULL));
    putchar('\n');
    EXPECT(fwrite(explained.data, 1, explained.length, stdout) == explained.length);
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
  CHECK(type_bridge_staged_transaction_stage_step(tx, p, second, 4, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                                  &staged[0], &diagnostics));
  CHECK(type_bridge_staged_transaction_stage_step(tx, p, third, 4, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                                  &staged[1], &diagnostics));
  CHECK(type_bridge_staged_transaction_commit(tx, &diagnostics));
  for (index = 0; index < 2; ++index) {
    CHECK(type_bridge_staged_step_rows(staged[index], &counted[index], &diagnostics));
    CHECK(type_bridge_rows_result_integer_64(counted[index], 0, 0, &number, &diagnostics));
    EXPECT(number == (index == 0 ? 1 : 0));
  }

  /* A1 has 20 left. The price is 40. A zero answer alone would miss a
   * stock update that ran before the balance check. */
  {
    shop_item_handle_t item;
    CHECK(shop_item_get(p, "I1", &item));
    CHECK(shop_item_set(p, item, &(shop_item_set_t){.stock = tb_integer_64(1)}, &rows_step));
    CHECK(write_rows(database, proxy, p, &rows_step, 1, &rows, &diagnostics));
    type_bridge_rows_result_free(&rows);
    CHECK(write_rows(database, proxy, p, third, 4, &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 0);
    type_bridge_rows_result_free(&rows);
  }

  /* A handle derived with one item refuses reading both lines, and one
   * derived from it with looser limits is clamped to it. Closing the first
   * leaves the shared connection open: the parent reads. */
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
      CHECK(type_bridge_database_close(&derived_database[0], &diagnostics));
    else
      CHECK(type_bridge_proxy_connection_close(&derived_proxy[0]));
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

  /* A collection is present both for the buyer with two lines and the account with none. */
  for (size_t buyer_index = 0; buyer_index < 2; ++buyer_index) {
    shop_account_handle_t buyer;
    const shop_account_plan_view_t *account = NULL;
    const shop_order_line_plan_view_t *member = NULL;
    uint32_t kinds[2] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT};
    uint32_t ids[2];
    CHECK(shop_account_get(p, buyer_index == 0 ? "A1" : "A2", &buyer));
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
    EXPECT(buyer_index == 0 ? (account->has_balance && account->balance == 20) : !account->has_balance);
    bool absent = true;
    CHECK(type_bridge_rows_result_absent(rows, 0, 0, &absent, &diagnostics));
    EXPECT(!absent);
    CHECK(type_bridge_rows_result_absent(rows, 0, 1, &absent, &diagnostics));
    EXPECT(!absent);
    CHECK(type_bridge_rows_result_collect_count(rows, 0, 1, &count, &diagnostics));
    EXPECT(count == (buyer_index == 0 ? 2u : 0u));
    for (index = 0; index < count; ++index) {
      CHECK(shop_order_line_collect_at(rows, 0, 1, index, &member, &diagnostics));
      EXPECT(member->has_order_id && (strcmp(member->order_id, "O1") == 0 ||
                                      strcmp(member->order_id, "O2") == 0));
    }
    type_bridge_rows_result_free(&rows);
    if (buyer_index == 0) {
      /* Charge once and return both order lines with the new balance. */
      tb_step_t charge[2];
      CHECK(shop_account_set(p, buyer, &(shop_account_set_t){
          .balance = tb_integer_64_sub(shop_account_plan_balance(p, buyer), tb_integer_64(1))},
          &charge[0]));
      charge[1] = rows_step;
      CHECK(write_rows(database, proxy, p, charge, 2, &rows, &diagnostics));
      CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
      EXPECT(count == 1);
      CHECK(shop_account_at(rows, 0, 0, &account, &diagnostics));
      EXPECT(account->has_balance && account->balance == 19);
      CHECK(type_bridge_rows_result_collect_count(rows, 0, 1, &count, &diagnostics));
      EXPECT(count == 2);
      unsigned orders = 0;
      for (index = 0; index < count; ++index) {
        CHECK(shop_order_line_collect_at(rows, 0, 1, index, &member, &diagnostics));
        EXPECT(member->has_order_id);
        if (strcmp(member->order_id, "O1") == 0) orders |= 1u;
        if (strcmp(member->order_id, "O2") == 0) orders |= 2u;
      }
      EXPECT(orders == 3u);
      type_bridge_rows_result_free(&rows);
    }
  }
  /* Each account with its optional order line and that line's quantity. */
  {
    shop_account_handle_t buyer;
    uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_OPTIONAL,
                        TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE};
    uint32_t ids[3];
    const shop_account_plan_view_t *account = NULL;
    size_t missing = 0;
    CHECK(shop_account_all(p, &buyer));
    CHECK(shop_order_line_all(p, &lines));
    CHECK(shop_order_line_where(p, &lines, shop_order_line_links_buyer(p, lines, buyer)));
    ids[0] = buyer.binding;
    ids[1] = lines.binding;
    CHECK(type_bridge_plan_integer_64_step_value(p, shop_order_line_plan_quantity(p, lines), &ids[2]));
    CHECK(type_bridge_plan_step_select(p, kinds, ids, 3, &rows_step));
    CHECK(direct ? type_bridge_database_read(database, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                             &rows, &diagnostics)
                 : type_bridge_proxy_connection_read(proxy, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                                     &rows, &diagnostics));
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 3);
    for (index = 0; index < count; ++index) {
      bool absent = false;
      CHECK(shop_account_at(rows, index, 0, &account, &diagnostics));
      CHECK(shop_order_line_at(rows, index, 1, &line, &diagnostics));
      CHECK(type_bridge_rows_result_absent(rows, index, 1, &absent, &diagnostics));
      EXPECT(absent == (line == NULL));
      CHECK(type_bridge_rows_result_absent(rows, index, 2, &absent, &diagnostics));
      EXPECT(absent == (strcmp(account->account_id, "A2") == 0));
      EXPECT(absent == (line == NULL));
      if (absent) {
        ++missing;
        EXPECT(type_bridge_rows_result_integer_64(rows, index, 2, &number, &diagnostics) !=
               TYPE_BRIDGE_STATUS_OK);
        EXPECT(has_code(diagnostics, "plan_cell_kind_mismatch"));
        type_bridge_execution_diagnostics_close(&diagnostics);
      } else {
        CHECK(type_bridge_rows_result_integer_64(rows, index, 2, &number, &diagnostics));
        EXPECT(number == 1);
      }
    }
    EXPECT(missing == 1);
    type_bridge_rows_result_free(&rows);
  }
  /* A key lookup answers TypeDB's rows: none for "missing", one for I1.
   * Only the caller's FIRST (on "missing") and ONE (on I1) narrow. */
  for (index = 0; index < 2; ++index) {
    const uint32_t answers[2] = {TYPE_BRIDGE_PLAN_STEP_ROWS,
                                 index == 0 ? TYPE_BRIDGE_PLAN_STEP_FIRST : TYPE_BRIDGE_PLAN_STEP_ONE};
    for (size_t answer = 0; answer < 2; ++answer) {
      shop_item_handle_t item;
      const shop_item_plan_view_t *found = NULL;
      CHECK(shop_item_get(p, index == 0 ? "missing" : "I1", &item));
      CHECK(shop_item_rows(p, item, &rows_step));
      CHECK(direct ? type_bridge_database_read(database, p, &rows_step, 1, answers[answer], &rows,
                                               &diagnostics)
                   : type_bridge_proxy_connection_read(proxy, p, &rows_step, 1, answers[answer],
                                                       &rows, &diagnostics));
      CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
      EXPECT(count == index);
      if (count == 1) {
        CHECK(shop_item_at(rows, 0, 0, &found, &diagnostics));
        EXPECT(strcmp(found->sku, "I1") == 0);
        EXPECT(found->has_stock && found->stock == 1);
      }
      type_bridge_rows_result_free(&rows);
    }
  }
  /* A literal insert answers TypeDB's rows: ROWS a list of one account,
   * ONE the account. A write runs once per row of its match: behind a
   * match of account A1 it runs once, a list of one account, and one
   * stored. */
  {
    static const char *const keys[3] = {"A3", "A4", "A5"};
    const uint32_t answers[3] = {TYPE_BRIDGE_PLAN_STEP_ROWS, TYPE_BRIDGE_PLAN_STEP_ONE,
                                 TYPE_BRIDGE_PLAN_STEP_ROWS};
    for (index = 0; index < 3; ++index) {
      shop_account_handle_t buyer_a1, created;
      const shop_account_plan_view_t *account = NULL;
      tb_step_t steps[2];
      size_t n = 0;
      if (index == 2) {
        CHECK(shop_account_get(p, "A1", &buyer_a1));
        CHECK(shop_account_rows(p, buyer_a1, &steps[n++]));
      }
      CHECK(shop_account_insert(p, &(shop_account_values_t){.account_id = keys[index]},
                                &steps[n++], &created));
      CHECK(direct ? type_bridge_database_write(database, p, steps, n, answers[index], &rows,
                                                &diagnostics)
                   : type_bridge_proxy_connection_write(proxy, p, steps, n, answers[index], &rows,
                                                        &diagnostics));
      CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
      EXPECT(count == 1);
      CHECK(shop_account_at(rows, 0, 0, &account, &diagnostics));
      EXPECT(strcmp(account->account_id, keys[index]) == 0);
      type_bridge_rows_result_free(&rows);
    }
    shop_account_handle_t stored;
    CHECK(shop_account_get(p, "A5", &stored));
    CHECK(shop_account_rows(p, stored, &rows_step));
    CHECK(direct ? type_bridge_database_read(database, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                             &rows, &diagnostics)
                 : type_bridge_proxy_connection_read(proxy, p, &rows_step, 1,
                                                     TYPE_BRIDGE_PLAN_STEP_COUNT, &rows,
                                                     &diagnostics));
    CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
    EXPECT(number == 1);
    type_bridge_rows_result_free(&rows);
  }
  /* MAX is absent over no items; COUNT is present even when it is zero. */
  for (index = 0; index < 2; ++index) {
    shop_item_handle_t item;
    tb_step_t base;
    uint32_t values[] = {0, TYPE_BRIDGE_PLAN_STEP_NO_VALUE};
    const uint32_t reducers[] = {TYPE_BRIDGE_PLAN_STEP_REDUCE_MAX, TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT};
    CHECK(shop_item_get(p, index == 0 ? "missing" : "I1", &item));
    CHECK(shop_item_rows(p, item, &base));
    CHECK(type_bridge_plan_integer_64_step_value(p, shop_item_plan_price(p, item), &values[0]));
    CHECK(type_bridge_plan_step_reduce(p, base, NULL, 0, reducers, values, 2, &rows_step));
    CHECK(direct ? type_bridge_database_read(database, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                             &rows, &diagnostics)
                 : type_bridge_proxy_connection_read(proxy, p, &rows_step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                                     &rows, &diagnostics));
    bool absent = false;
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    EXPECT(count == 1);
    CHECK(type_bridge_rows_result_absent(rows, 0, 0, &absent, &diagnostics));
    EXPECT(absent == (index == 0));
    if (absent) {
      EXPECT(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics) !=
             TYPE_BRIDGE_STATUS_OK);
      EXPECT(has_code(diagnostics, "plan_cell_kind_mismatch"));
      type_bridge_execution_diagnostics_close(&diagnostics);
    } else {
      CHECK(type_bridge_rows_result_integer_64(rows, 0, 0, &number, &diagnostics));
      EXPECT(number == 40);
    }
    CHECK(type_bridge_rows_result_absent(rows, 0, 1, &absent, &diagnostics));
    EXPECT(!absent);
    CHECK(type_bridge_rows_result_integer_64(rows, 0, 1, &number, &diagnostics));
    EXPECT(number == (int64_t)index);
    type_bridge_rows_result_free(&rows);
  }
  EXPECT(query_limits(runtime, package, direct ? &config : NULL, &options) == 0);
  EXPECT(bulk_and_clear(database, proxy) == 0);
  EXPECT((direct ? type_bridge_database_read(database, p, first, 4, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                              &rows, &diagnostics)
                 : type_bridge_proxy_connection_read(proxy, p, first, 4,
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
  return failed;
}
