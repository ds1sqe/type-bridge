/* A typed shop walkthrough; the runner owns schema setup and database cleanup. */
#include "json.h"
#include <assert.h>
#include <inttypes.h>
#include <stdbool.h>
#include <tb_walkthrough/models.h>
#include <typebridge/type_bridge.h>

static type_bridge_execution_diagnostics_t *diagnostics;
static type_bridge_database_t *database;

static void checked(type_bridge_status_t status, const char *call, int line) {
  if (status == TYPE_BRIDGE_STATUS_OK)
    return;
  fprintf(stderr, "line %d: %s returned %d\n", line, call, (int)status);
  type_bridge_execution_diagnostic_view_v1_t first;
  if (diagnostics &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &first) == TYPE_BRIDGE_STATUS_OK)
    fprintf(stderr, "%.*s: %.*s\n", (int)first.code.length, first.code.data,
            (int)first.message.length, first.message.data);
  exit(1);
}
#define OK(call) checked((call), #call, __LINE__)

static type_bridge_byte_view_t text(const char *s) {
  return (type_bridge_byte_view_t){(const uint8_t *)s, strlen(s)};
}
static char *copy(type_bridge_byte_view_t v) {
  char *s = malloc(v.length + 1);
  assert(s);
  memcpy(s, v.data, v.length);
  s[v.length] = 0;
  return s;
}

/* The documented provider TRACE events, one statement each. */
static char *events[32];
static size_t event_count;
static void TYPE_BRIDGE_CALL listener(type_bridge_byte_view_t json, void *context) {
  (void)context;
  char *event = copy(json);
  const char *name = json_member(event, "name");
  if (name && strncmp(name, "\"type_bridge.io.provider.statement\"", 35) == 0) {
    assert(event_count < 32);
    events[event_count++] = json_decode(json_member(json_member(event, "fields"), "statement"));
  }
  free(event);
}
/* The captured statements joined by blank lines; clears the capture. */
static char *finish(size_t *count) {
  size_t length = 1;
  for (size_t i = 0; i < event_count; ++i)
    length += strlen(events[i]) + 2;
  char *joined = calloc(length, 1);
  assert(joined);
  for (size_t i = 0; i < event_count; ++i) {
    if (i)
      strcat(joined, "\n\n");
    strcat(joined, events[i]);
    free(events[i]);
  }
  *count = event_count;
  event_count = 0;
  return joined;
}

static void emit_text(const char *name, const char *step, const char *value) {
  begin(name, step);
  json_string(value);
  end();
}

/* A statement: its steps joined in order, answering every row. */
typedef struct {
  tb_step_t steps[4];
  size_t count;
} statement_t;

/* Print a case's plans and explanations, fire its statements in one
 * transaction and check the provider TRACE; rows[i] answers statement i. */
static void show(const char *name, const char *call, type_bridge_plan_builder_t *p,
                 const statement_t *statements, size_t n, bool read,
                 type_bridge_rows_result_t **rows) {
  emit_text(name, "call", call);
  begin(name, "plan");
  putchar('[');
  bool first = true;
  for (size_t i = 0; i < n; ++i) {
    type_bridge_canonical_bytes_t *bytes = NULL;
    type_bridge_byte_view_t lines;
    OK(type_bridge_plan_step_plan_bytes(p, statements[i].steps, statements[i].count,
                                        TYPE_BRIDGE_PLAN_STEP_ROWS, &bytes, &diagnostics));
    OK(type_bridge_canonical_bytes_view(bytes, &lines));
    char *all = copy(lines);
    for (char *line = strtok(all, "\n"); line; line = strtok(NULL, "\n")) {
      if (!first)
        putchar(',');
      first = false;
      json_without(line, "given_rows");
    }
    free(all);
    type_bridge_canonical_bytes_close(&bytes);
  }
  putchar(']');
  end();
  char *explained[3];
  size_t length = 1;
  begin(name, "explain");
  putchar('[');
  for (size_t i = 0; i < n; ++i) {
    type_bridge_canonical_bytes_t *bytes = NULL;
    type_bridge_byte_view_t view;
    OK(type_bridge_plan_step_explain(p, statements[i].steps, statements[i].count,
                                     TYPE_BRIDGE_PLAN_STEP_ROWS, &bytes, &diagnostics));
    OK(type_bridge_canonical_bytes_view(bytes, &view));
    explained[i] = copy(view);
    length += view.length + 2;
    type_bridge_canonical_bytes_close(&bytes);
    if (i)
      putchar(',');
    json_string(explained[i]);
  }
  putchar(']');
  end();

  type_bridge_staged_transaction_t *tx = NULL;
  type_bridge_staged_step_t *staged[3] = {NULL};
  OK(type_bridge_database_transaction(
      database, read ? TYPE_BRIDGE_TRANSACTION_READ : TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
      &diagnostics));
  for (size_t i = 0; i < n; ++i)
    OK(type_bridge_staged_transaction_stage_step(tx, p, statements[i].steps, statements[i].count,
                                                 TYPE_BRIDGE_PLAN_STEP_ROWS, &staged[i],
                                                 &diagnostics));
  OK(type_bridge_staged_transaction_commit(tx, &diagnostics));
  for (size_t i = 0; i < n; ++i) {
    OK(type_bridge_staged_step_rows(staged[i], &rows[i], &diagnostics));
    type_bridge_staged_step_free(&staged[i]);
  }
  type_bridge_staged_transaction_close(&tx);

  /* The TRACE statements are the explanations split on blank lines. */
  char *expected = calloc(length, 1);
  assert(expected);
  size_t pieces = 1;
  for (size_t i = 0; i < n; ++i) {
    if (i)
      strcat(expected, "\n\n");
    strcat(expected, explained[i]);
    free(explained[i]);
  }
  for (const char *at = expected; (at = strstr(at, "\n\n")) != NULL; at += 2)
    ++pieces;
  size_t count;
  char *traced = finish(&count);
  if (count != pieces || strcmp(traced, expected) != 0) {
    fprintf(stderr, "%s: TRACE differs from explain\n%s\n--\n%s\n", name, traced, expected);
    exit(1);
  }
  free(traced);
  free(expected);
}

/* Models, as Python's models() records them. */
enum model { ACCOUNT, ITEM, ORDER_LINE, DOCUMENT };
static void identity(const char *type, const char *iid, bool deleted) {
  fputs("{\"type\":", stdout);
  json_string(type);
  fputs(",\"iid\":", stdout);
  json_string(iid);
  printf(",\"deleted\":%s", deleted ? "true" : "false");
}
static void string_field(const char *name, const char *value) {
  printf(",\"%s\":", name);
  json_string(value);
}
static void long_field(const char *name, int64_t value, bool present) {
  printf(",\"%s\":", name);
  if (present)
    printf("%" PRId64, value);
  else
    fputs("null", stdout);
}
static void player(const char *name, const char *type, const char *iid) {
  printf(",\"%s\":", name);
  if (iid) {
    printf("{\"type\":\"%s\",\"iid\":", type);
    json_string(iid);
    putchar('}');
  } else
    fputs("null", stdout);
}
/* Print each row's model, comma-separated after `*any` printed ones. */
static void models(const type_bridge_rows_result_t *rows, enum model model, size_t *any) {
  size_t count;
  OK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  for (size_t i = 0; i < count; ++i, ++*any) {
    if (*any)
      putchar(',');
    if (model == ACCOUNT) {
      const tb_walkthrough_account_plan_view_t *v;
      OK(tb_walkthrough_account_at(rows, i, 0, &v, &diagnostics));
      identity("account", v->iid, v->deleted);
      string_field("account_id", v->account_id);
      long_field("balance", v->balance, v->has_balance);
    } else if (model == ITEM) {
      const tb_walkthrough_item_plan_view_t *v;
      OK(tb_walkthrough_item_at(rows, i, 0, &v, &diagnostics));
      identity("item", v->iid, v->deleted);
      string_field("sku", v->sku);
      long_field("price", v->price, v->has_price);
      long_field("stock", v->stock, v->has_stock);
    } else if (model == ORDER_LINE) {
      const tb_walkthrough_order_line_plan_view_t *v;
      OK(tb_walkthrough_order_line_at(rows, i, 0, &v, &diagnostics));
      identity("order-line", v->iid, v->deleted);
      string_field("order_id", v->has_order_id ? v->order_id : NULL);
      long_field("quantity", v->quantity, v->has_quantity);
      player("buyer", "account", v->buyer_count ? v->buyer[0].iid : NULL);
      player("item", "item", v->item_count ? v->item[0].iid : NULL);
    } else {
      const tb_walkthrough_document_plan_view_t *v;
      OK(tb_walkthrough_document_at(rows, i, 0, &v, &diagnostics));
      bool memo = v->kind == tb_walkthrough_memo_model.ordinal;
      assert(memo || v->kind == tb_walkthrough_report_model.ordinal);
      const tb_walkthrough_memo_plan_exact_view_t *m = &v->value.memo;
      const tb_walkthrough_report_plan_exact_view_t *r = &v->value.report;
      identity(memo ? "memo" : "report", memo ? m->iid : r->iid, memo ? m->deleted : r->deleted);
      string_field("doc_id", memo ? m->doc_id : r->doc_id);
      string_field("status", memo ? m->status : r->status);
    }
    putchar('}');
  }
}
static void emit_models(const char *name, type_bridge_rows_result_t *rows, enum model model) {
  size_t any = 0;
  begin(name, "models");
  putchar('[');
  models(rows, model, &any);
  putchar(']');
  end();
}

static type_bridge_plan_builder_t *plan(void) {
  type_bridge_plan_builder_t *p = NULL;
  OK(tb_walkthrough_plan_open(NULL, &p, &diagnostics));
  return p;
}
static tb_walkthrough_item_values_t item_values(const char *sku, int64_t price, int64_t stock) {
  return (tb_walkthrough_item_values_t){
      .sku = sku, .price = price, .has_price = true, .stock = stock, .has_stock = true};
}
static tb_walkthrough_order_line_values_t order_values(const char *order_id,
                                                       tb_walkthrough_account_handle_t buyer,
                                                       tb_walkthrough_item_handle_t item) {
  return (tb_walkthrough_order_line_values_t){.order_id = order_id,
                                              .has_order_id = true,
                                              .quantity = 1,
                                              .has_quantity = true,
                                              .buyer = buyer,
                                              .item = item};
}

static void seed(void) {
  type_bridge_plan_builder_t *p = plan();
  tb_walkthrough_account_values_t account = {.account_id = "A1", .balance = 10, .has_balance = true};
  tb_walkthrough_item_values_t item = item_values("I1", 3, 5);
  tb_walkthrough_report_values_t report = {.doc_id = "R1", .status = "archived"};
  tb_walkthrough_memo_values_t memo = {.doc_id = "M1", .status = "archived"};
  tb_step_t steps[4];
  OK(tb_walkthrough_account_insert(p, &account, &steps[0], NULL));
  OK(tb_walkthrough_item_insert(p, &item, &steps[1], NULL));
  OK(tb_walkthrough_report_insert(p, &report, &steps[2], NULL));
  OK(tb_walkthrough_memo_insert(p, &memo, &steps[3], NULL));
  type_bridge_staged_transaction_t *tx = NULL;
  type_bridge_staged_step_t *staged[4] = {NULL};
  OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &tx, &diagnostics));
  for (size_t i = 0; i < 4; ++i)
    OK(type_bridge_staged_transaction_stage_step(tx, p, &steps[i], 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                                 &staged[i], &diagnostics));
  OK(type_bridge_staged_transaction_commit(tx, &diagnostics));
  for (size_t i = 0; i < 4; ++i)
    type_bridge_staged_step_free(&staged[i]);
  type_bridge_staged_transaction_close(&tx);
  type_bridge_plan_builder_free(&p);
  size_t count;
  free(finish(&count));
}

static void purchase(void) {
  type_bridge_plan_builder_t *p = plan();
  tb_walkthrough_item_handle_t item;
  tb_walkthrough_account_handle_t buyer;
  statement_t bought = {.count = 4};
  OK(tb_walkthrough_item_get(p, "I1", &item));
  OK(tb_walkthrough_item_where(
      p, &item, tb_integer_64_gt(tb_walkthrough_item_plan_stock(p, item), tb_integer_64(0))));
  OK(tb_walkthrough_account_get(p, "A1", &buyer));
  OK(tb_walkthrough_account_where(p, &buyer,
                                  tb_integer_64_ge(tb_walkthrough_account_plan_balance(p, buyer),
                                                   tb_walkthrough_item_plan_price(p, item))));
  OK(tb_walkthrough_account_rows(p, buyer, &bought.steps[0]));
  tb_walkthrough_item_set_t take = {
      .stock = tb_integer_64_sub(tb_walkthrough_item_plan_stock(p, item), tb_integer_64(1))};
  OK(tb_walkthrough_item_set(p, item, &take, &bought.steps[1]));
  tb_walkthrough_account_set_t pay = {
      .balance = tb_integer_64_sub(tb_walkthrough_account_plan_balance(p, buyer),
                                   tb_walkthrough_item_plan_price(p, item))};
  OK(tb_walkthrough_account_set(p, buyer, &pay, &bought.steps[2]));
  tb_walkthrough_order_line_values_t order = order_values("O1", buyer, item);
  OK(tb_walkthrough_order_line_insert(p, &order, &bought.steps[3], NULL));
  type_bridge_rows_result_t *rows[1];
  show("purchase",
       "tb_walkthrough_item_handle_t item;\n"
       "tb_walkthrough_account_handle_t buyer;\n"
       "tb_step_t steps[4];\n"
       "OK(tb_walkthrough_item_get(p, \"I1\", &item));\n"
       "OK(tb_walkthrough_item_where(\n"
       "    p, &item, tb_integer_64_gt(tb_walkthrough_item_plan_stock(p, item), tb_integer_64(0))));\n"
       "OK(tb_walkthrough_account_get(p, \"A1\", &buyer));\n"
       "OK(tb_walkthrough_account_where(p, &buyer,\n"
       "                                tb_integer_64_ge(tb_walkthrough_account_plan_balance(p, buyer),\n"
       "                                                 tb_walkthrough_item_plan_price(p, item))));\n"
       "OK(tb_walkthrough_account_rows(p, buyer, &steps[0]));\n"
       "tb_walkthrough_item_set_t take = {\n"
       "    .stock = tb_integer_64_sub(tb_walkthrough_item_plan_stock(p, item), tb_integer_64(1))};\n"
       "OK(tb_walkthrough_item_set(p, item, &take, &steps[1]));\n"
       "tb_walkthrough_account_set_t pay = {\n"
       "    .balance = tb_integer_64_sub(tb_walkthrough_account_plan_balance(p, buyer),\n"
       "                                 tb_walkthrough_item_plan_price(p, item))};\n"
       "OK(tb_walkthrough_account_set(p, buyer, &pay, &steps[2]));\n"
       "tb_walkthrough_order_line_values_t order = {.order_id = \"O1\", .has_order_id = true,\n"
       "                                            .quantity = 1, .has_quantity = true,\n"
       "                                            .buyer = buyer, .item = item};\n"
       "OK(tb_walkthrough_order_line_insert(p, &order, &steps[3], NULL));\n"
       "OK(type_bridge_database_write(database, p, steps, 4, TYPE_BRIDGE_PLAN_STEP_ROWS, &bought,\n"
       "                              &diagnostics));",
       p, &bought, 1, false, rows);
  emit_models("purchase", rows[0], ORDER_LINE);
  const tb_walkthrough_order_line_plan_view_t *line;
  OK(tb_walkthrough_order_line_at(rows[0], 0, 0, &line, &diagnostics));
  assert(strcmp(line->order_id, "O1") == 0);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static void delete_subtypes(void) {
  type_bridge_plan_builder_t *p = plan();
  tb_walkthrough_document_handle_t document;
  statement_t removed = {.count = 1};
  OK(tb_walkthrough_document_all(p, &document));
  OK(tb_walkthrough_document_where(
      p, &document,
      tb_string_eq(tb_walkthrough_document_plan_status(p, document), tb_string(text("archived")))));
  OK(tb_walkthrough_document_delete(p, document, &removed.steps[0]));
  type_bridge_rows_result_t *rows[1];
  show("delete_subtypes",
       "tb_walkthrough_document_handle_t document;\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_document_all(p, &document));\n"
       "OK(tb_walkthrough_document_where(\n"
       "    p, &document,\n"
       "    tb_string_eq(tb_walkthrough_document_plan_status(p, document), tb_string(text(\"archived\")))));\n"
       "OK(tb_walkthrough_document_delete(p, document, &step));\n"
       "OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &removed,\n"
       "                              &diagnostics));",
       p, &removed, 1, false, rows);
  emit_models("delete_subtypes", rows[0], DOCUMENT);
  size_t count;
  OK(type_bridge_rows_result_count(rows[0], &count, &diagnostics));
  assert(count == 2);
  for (size_t i = 0; i < count; ++i) {
    const tb_walkthrough_document_plan_view_t *v;
    OK(tb_walkthrough_document_at(rows[0], i, 0, &v, &diagnostics));
    assert(v->kind == tb_walkthrough_memo_model.ordinal ? v->value.memo.deleted
                                                        : v->value.report.deleted);
  }
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static void bulk_insert(void) {
  type_bridge_plan_builder_t *p = plan();
  statement_t inserted = {.count = 1};
  tb_walkthrough_item_values_t *values = calloc(10000, sizeof(*values));
  char (*keys)[8] = calloc(10000, sizeof(*keys));
  assert(values && keys);
  for (size_t n = 0; n < 10000; ++n) {
    snprintf(keys[n], sizeof(*keys), "B%zu", n);
    values[n] = item_values(keys[n], 3, 10);
  }
  OK(tb_walkthrough_item_insert_many(p, values, 10000, &inserted.steps[0]));
  type_bridge_rows_result_t *rows[1];
  show("bulk_insert",
       "tb_walkthrough_item_values_t *values = calloc(10000, sizeof(*values));\n"
       "char (*keys)[8] = calloc(10000, sizeof(*keys));\n"
       "for (size_t n = 0; n < 10000; ++n) {\n"
       "  snprintf(keys[n], sizeof(*keys), \"B%zu\", n);\n"
       "  values[n] = (tb_walkthrough_item_values_t){\n"
       "      .sku = keys[n], .price = 3, .has_price = true, .stock = 10, .has_stock = true};\n"
       "}\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_item_insert_many(p, values, 10000, &step));\n"
       "OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &items,\n"
       "                              &diagnostics));",
       p, &inserted, 1, false, rows);
  emit_models("bulk_insert", rows[0], ITEM);
  for (size_t n = 0; n < 10000; ++n) {
    const tb_walkthrough_item_plan_view_t *v;
    OK(tb_walkthrough_item_at(rows[0], n, 0, &v, &diagnostics));
    assert(strcmp(v->sku, keys[n]) == 0);
  }
  free(values);
  free(keys);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static type_bridge_iid_t *insert(void) {
  type_bridge_plan_builder_t *p = plan();
  statement_t made = {.count = 1};
  tb_walkthrough_item_values_t values = item_values("M1", 3, 5);
  OK(tb_walkthrough_item_insert(p, &values, &made.steps[0], NULL));
  type_bridge_rows_result_t *rows[1];
  show("insert",
       "tb_walkthrough_item_values_t values = {\n"
       "    .sku = \"M1\", .price = 3, .has_price = true, .stock = 5, .has_stock = true};\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_item_insert(p, &values, &step, NULL));\n"
       "OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &made,\n"
       "                              &diagnostics));",
       p, &made, 1, false, rows);
  emit_models("insert", rows[0], ITEM);
  const tb_walkthrough_item_plan_view_t *v;
  type_bridge_iid_t *iid = NULL;
  OK(tb_walkthrough_item_at(rows[0], 0, 0, &v, &diagnostics));
  OK(type_bridge_iid_open(text(v->iid), &iid));
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
  return iid;
}

static void put(void) {
  type_bridge_plan_builder_t *p = plan();
  statement_t statements[2] = {{.count = 1}, {.count = 1}};
  tb_walkthrough_item_values_t key = {.sku = "M1"};
  OK(tb_walkthrough_item_put(p, &key, &statements[0].steps[0], NULL));
  tb_walkthrough_item_handle_t item;
  OK(tb_walkthrough_item_get(p, "M1", &item));
  tb_walkthrough_item_set_t values = {.price = tb_integer_64(3), .stock = tb_integer_64(6)};
  OK(tb_walkthrough_item_set(p, item, &values, &statements[1].steps[0]));
  type_bridge_rows_result_t *rows[2];
  show("put",
       "tb_walkthrough_item_values_t key = {.sku = \"M1\"};\n"
       "tb_walkthrough_item_handle_t item;\n"
       "tb_step_t put, update;\n"
       "OK(tb_walkthrough_item_put(p, &key, &put, NULL));\n"
       "OK(tb_walkthrough_item_get(p, \"M1\", &item));\n"
       "tb_walkthrough_item_set_t values = {.price = tb_integer_64(3), .stock = tb_integer_64(6)};\n"
       "OK(tb_walkthrough_item_set(p, item, &values, &update));\n"
       "OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,\n"
       "                                    &diagnostics));\n"
       "OK(type_bridge_staged_transaction_stage_step(tx, p, &put, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,\n"
       "                                             &staged[0], &diagnostics));\n"
       "OK(type_bridge_staged_transaction_stage_step(tx, p, &update, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,\n"
       "                                             &staged[1], &diagnostics));\n"
       "OK(type_bridge_staged_transaction_commit(tx, &diagnostics));\n"
       "OK(type_bridge_staged_step_rows(staged[1], &items, &diagnostics));",
       p, statements, 2, false, rows);
  emit_models("put", rows[1], ITEM);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_rows_result_free(&rows[1]);
  type_bridge_plan_builder_free(&p);
}

static void typed_iid(const type_bridge_iid_t *iid) {
  type_bridge_plan_builder_t *p = plan();
  statement_t found = {.count = 1};
  tb_walkthrough_item_handle_t item;
  OK(tb_walkthrough_item_all(p, &item));
  OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));
  OK(tb_walkthrough_item_rows(p, item, &found.steps[0]));
  type_bridge_rows_result_t *rows[1];
  show("typed_iid",
       "tb_walkthrough_item_handle_t item;\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_item_all(p, &item));\n"
       "OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));\n"
       "OK(tb_walkthrough_item_rows(p, item, &step));\n"
       "OK(type_bridge_database_read(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &items,\n"
       "                             &diagnostics));",
       p, &found, 1, true, rows);
  emit_models("typed_iid", rows[0], ITEM);
  size_t count;
  type_bridge_byte_view_t expected;
  const tb_walkthrough_item_plan_view_t *v;
  OK(type_bridge_rows_result_count(rows[0], &count, &diagnostics));
  OK(type_bridge_iid_text(iid, &expected));
  OK(tb_walkthrough_item_at(rows[0], 0, 0, &v, &diagnostics));
  assert(count == 1 && strlen(v->iid) == expected.length &&
         memcmp(v->iid, expected.data, expected.length) == 0);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static void filtered_fetch(void) {
  type_bridge_plan_builder_t *p = plan();
  statement_t fetched = {.count = 1};
  tb_walkthrough_item_handle_t item;
  OK(tb_walkthrough_item_all(p, &item));
  OK(tb_walkthrough_item_where(
      p, &item, tb_string_eq(tb_walkthrough_item_plan_sku(p, item), tb_string(text("M1")))));
  OK(tb_walkthrough_item_rows(p, item, &fetched.steps[0]));
  type_bridge_rows_result_t *rows[1];
  show("filtered_fetch",
       "tb_walkthrough_item_handle_t item;\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_item_all(p, &item));\n"
       "OK(tb_walkthrough_item_where(\n"
       "    p, &item, tb_string_eq(tb_walkthrough_item_plan_sku(p, item), tb_string(text(\"M1\")))));\n"
       "OK(tb_walkthrough_item_rows(p, item, &step));\n"
       "OK(type_bridge_database_read(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &items,\n"
       "                             &diagnostics));",
       p, &fetched, 1, true, rows);
  emit_models("filtered_fetch", rows[0], ITEM);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static void update(const type_bridge_iid_t *iid) {
  type_bridge_plan_builder_t *p = plan();
  statement_t updated = {.count = 1};
  tb_walkthrough_item_handle_t item;
  OK(tb_walkthrough_item_all(p, &item));
  OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));
  tb_walkthrough_item_set_t values = {.price = tb_integer_64(3), .stock = tb_integer_64(8)};
  OK(tb_walkthrough_item_set(p, item, &values, &updated.steps[0]));
  type_bridge_rows_result_t *rows[1];
  show("update",
       "tb_walkthrough_item_handle_t item;\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_item_all(p, &item));\n"
       "OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));\n"
       "tb_walkthrough_item_set_t values = {.price = tb_integer_64(3), .stock = tb_integer_64(8)};\n"
       "OK(tb_walkthrough_item_set(p, item, &values, &step));\n"
       "OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &updated,\n"
       "                              &diagnostics));",
       p, &updated, 1, false, rows);
  emit_models("update", rows[0], ITEM);
  const tb_walkthrough_item_plan_view_t *v;
  OK(tb_walkthrough_item_at(rows[0], 0, 0, &v, &diagnostics));
  assert(v->has_stock && v->stock == 8);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static void insert_many(void) {
  type_bridge_plan_builder_t *p = plan();
  statement_t lines = {.count = 1};
  const char *keys[2] = {"L1", "L2"};
  tb_walkthrough_order_line_values_t values[2];
  for (size_t n = 0; n < 2; ++n) {
    tb_walkthrough_account_handle_t buyer;
    tb_walkthrough_item_handle_t item;
    OK(tb_walkthrough_account_get(p, "A1", &buyer));
    OK(tb_walkthrough_item_get(p, "I1", &item));
    values[n] = order_values(keys[n], buyer, item);
  }
  OK(tb_walkthrough_order_line_insert_many(p, values, 2, &lines.steps[0]));
  type_bridge_rows_result_t *rows[1];
  show("insert_many",
       "const char *keys[2] = {\"L1\", \"L2\"};\n"
       "tb_walkthrough_order_line_values_t values[2];\n"
       "for (size_t n = 0; n < 2; ++n) {\n"
       "  tb_walkthrough_account_handle_t buyer;\n"
       "  tb_walkthrough_item_handle_t item;\n"
       "  OK(tb_walkthrough_account_get(p, \"A1\", &buyer));\n"
       "  OK(tb_walkthrough_item_get(p, \"I1\", &item));\n"
       "  values[n] = (tb_walkthrough_order_line_values_t){\n"
       "      .order_id = keys[n], .has_order_id = true, .quantity = 1, .has_quantity = true,\n"
       "      .buyer = buyer, .item = item};\n"
       "}\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_order_line_insert_many(p, values, 2, &step));\n"
       "OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &lines,\n"
       "                              &diagnostics));",
       p, &lines, 1, false, rows);
  emit_models("insert_many", rows[0], ORDER_LINE);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static void delete_returning(const type_bridge_iid_t *iid) {
  type_bridge_plan_builder_t *p = plan();
  statement_t deleted = {.count = 1};
  tb_walkthrough_item_handle_t item;
  OK(tb_walkthrough_item_all(p, &item));
  OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));
  OK(tb_walkthrough_item_delete(p, item, &deleted.steps[0]));
  type_bridge_rows_result_t *rows[1];
  show("delete_returning",
       "tb_walkthrough_item_handle_t item;\n"
       "tb_step_t step;\n"
       "OK(tb_walkthrough_item_all(p, &item));\n"
       "OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));\n"
       "OK(tb_walkthrough_item_delete(p, item, &step));\n"
       "OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &deleted,\n"
       "                              &diagnostics));",
       p, &deleted, 1, false, rows);
  emit_models("delete_returning", rows[0], ITEM);
  const tb_walkthrough_item_plan_view_t *v;
  OK(tb_walkthrough_item_at(rows[0], 0, 0, &v, &diagnostics));
  assert(v->deleted);
  type_bridge_rows_result_free(&rows[0]);
  type_bridge_plan_builder_free(&p);
}

static void staged_transaction(void) {
  type_bridge_plan_builder_t *p = plan();
  statement_t statements[3] = {{.count = 1}, {.count = 1}, {.count = 1}};
  tb_walkthrough_account_values_t account = {.account_id = "A2", .balance = 20, .has_balance = true};
  tb_walkthrough_item_values_t item = item_values("I2", 4, 3);
  OK(tb_walkthrough_account_insert(p, &account, &statements[0].steps[0], NULL));
  OK(tb_walkthrough_item_insert(p, &item, &statements[1].steps[0], NULL));
  tb_walkthrough_account_handle_t buyer;
  tb_walkthrough_item_handle_t bought;
  OK(tb_walkthrough_account_get(p, "A2", &buyer));
  OK(tb_walkthrough_item_get(p, "I2", &bought));
  tb_walkthrough_order_line_values_t order = order_values("O2", buyer, bought);
  OK(tb_walkthrough_order_line_insert(p, &order, &statements[2].steps[0], NULL));
  type_bridge_rows_result_t *rows[3];
  show("staged_transaction",
       "tb_walkthrough_account_values_t account = {\n"
       "    .account_id = \"A2\", .balance = 20, .has_balance = true};\n"
       "tb_walkthrough_item_values_t item = {\n"
       "    .sku = \"I2\", .price = 4, .has_price = true, .stock = 3, .has_stock = true};\n"
       "tb_walkthrough_account_handle_t buyer;\n"
       "tb_walkthrough_item_handle_t bought;\n"
       "tb_step_t steps[3];\n"
       "OK(tb_walkthrough_account_insert(p, &account, &steps[0], NULL));\n"
       "OK(tb_walkthrough_item_insert(p, &item, &steps[1], NULL));\n"
       "OK(tb_walkthrough_account_get(p, \"A2\", &buyer));\n"
       "OK(tb_walkthrough_item_get(p, \"I2\", &bought));\n"
       "tb_walkthrough_order_line_values_t order = {.order_id = \"O2\", .has_order_id = true,\n"
       "                                            .quantity = 1, .has_quantity = true,\n"
       "                                            .buyer = buyer, .item = bought};\n"
       "OK(tb_walkthrough_order_line_insert(p, &order, &steps[2], NULL));\n"
       "OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,\n"
       "                                    &diagnostics));\n"
       "for (size_t i = 0; i < 3; ++i)\n"
       "  OK(type_bridge_staged_transaction_stage_step(tx, p, &steps[i], 1, TYPE_BRIDGE_PLAN_STEP_ROWS,\n"
       "                                               &staged[i], &diagnostics));\n"
       "OK(type_bridge_staged_transaction_commit(tx, &diagnostics));\n"
       "for (size_t i = 0; i < 3; ++i)\n"
       "  OK(type_bridge_staged_step_rows(staged[i], &answers[i], &diagnostics));",
       p, statements, 3, false, rows);
  size_t any = 0;
  begin("staged_transaction", "models");
  putchar('[');
  models(rows[0], ACCOUNT, &any);
  models(rows[1], ITEM, &any);
  models(rows[2], ORDER_LINE, &any);
  putchar(']');
  end();
  const tb_walkthrough_order_line_plan_view_t *line;
  OK(tb_walkthrough_order_line_at(rows[2], 0, 0, &line, &diagnostics));
  assert(line->buyer_count == 1 && line->item_count == 1);
  for (size_t i = 0; i < 3; ++i)
    type_bridge_rows_result_free(&rows[i]);
  type_bridge_plan_builder_free(&p);
}

static void raw_unchecked(void) {
  type_bridge_raw_transaction_t *tx = NULL;
  type_bridge_raw_result_t *answer = NULL;
  type_bridge_diagnostics_t *errors = NULL;
  type_bridge_byte_view_t json;
  emit_text("raw_unchecked", "call",
            "OK(type_bridge_database_raw_transaction(database, TYPE_BRIDGE_TRANSACTION_READ, &tx,\n"
            "                                        &errors));\n"
            "OK(type_bridge_raw_transaction_execute_query(\n"
            "    tx, text(\"match $x isa order-line; reduce $n = count;\"), &answer, &errors));");
  emit_text("raw_unchecked", "unchecked", "no plan, no hydration");
  OK(type_bridge_database_raw_transaction(database, TYPE_BRIDGE_TRANSACTION_READ, &tx, &errors));
  OK(type_bridge_raw_transaction_execute_query(
      tx, text("match $x isa order-line; reduce $n = count;"), &answer, &errors));
  OK(type_bridge_raw_result_json(answer, &json));
  begin("raw_unchecked", "raw");
  fwrite(json.data, 1, json.length, stdout);
  end();
  OK(type_bridge_raw_result_close(&answer));
  OK(type_bridge_raw_transaction_close(&tx, &errors));
  OK(type_bridge_diagnostics_close(&errors));
}

static const char *environment(const char *key, const char *fallback) {
  const char *value = getenv(key);
  return value ? value : fallback;
}

int main(void) {
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_runtime_config_v1_t runtime_config = {.struct_size = sizeof(runtime_config),
                                                    .version = TYPE_BRIDGE_RUNTIME_CONFIG_VERSION,
                                                    .worker_threads = 2};
  OK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  OK(tb_walkthrough_schema_package_open(&package, &diagnostics));
  type_bridge_database_config_t config = {
      .struct_size = sizeof(config),
      .version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION,
      .address = text(environment("TYPEDB_ADDRESS", "127.0.0.1:1729")),
      .database = text(getenv("TYPE_BRIDGE_WALKTHROUGH_DATABASE")),
      .username = text(environment("TYPEDB_USERNAME", "admin")),
      .password = text(environment("TYPEDB_PASSWORD", "password")),
      .http_port = (uint32_t)strtoul(environment("TYPEDB_HTTP_PORT", "8000"), NULL, 10),
      .tls_mode = TYPE_BRIDGE_TLS_DISABLED};
  OK(type_bridge_database_open(runtime, package, &config, NULL, &database, &diagnostics));
  OK(type_bridge_debug_listener_set(database, listener, NULL));
  seed();
  purchase();
  delete_subtypes();
  bulk_insert();
  type_bridge_iid_t *iid = insert();
  put();
  typed_iid(iid);
  filtered_fetch();
  update(iid);
  insert_many();
  delete_returning(iid);
  staged_transaction();
  raw_unchecked();
  OK(type_bridge_iid_close(&iid));
  OK(type_bridge_database_close(&database, &diagnostics));
  OK(type_bridge_runtime_close(&runtime, &diagnostics));
  OK(type_bridge_schema_package_close(&package));
  type_bridge_execution_diagnostics_close(&diagnostics);
  return 0;
}
