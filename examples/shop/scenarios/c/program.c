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

typedef type_bridge_status_t (*answer_printer_t)(const type_bridge_rows_result_t *,
                                                 type_bridge_execution_diagnostics_t **);

static type_bridge_status_t print_orders(const type_bridge_rows_result_t *rows,
                                         type_bridge_execution_diagnostics_t **diagnostics) {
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

static type_bridge_status_t print_listings(const type_bridge_rows_result_t *rows,
                                           type_bridge_execution_diagnostics_t **diagnostics) {
  size_t count;
  TRY(type_bridge_rows_result_count(rows, &count, diagnostics));
  fputs("[\"models\",[", stdout);
  for (size_t index = 0; index < count; ++index) {
    const tb_writes_listing_plan_view_t *listing;
    TRY(tb_writes_listing_at(rows, index, 0, &listing, diagnostics));
    if (index)
      putchar(',');
    const char *product_iid = listing->product->kind == tb_writes_drink_model.ordinal
                                  ? listing->product->value.drink.iid
                                  : listing->product->value.book.iid;
    printf("{\"type\":\"listing\",\"iid\":\"%s\",\"deleted\":%s,\"fields\":{\"stock\":%" PRId64
           "},\"roles\":{\"product\":\"%s\",\"seller\":\"%s\"}}",
           listing->iid, listing->deleted ? "true" : "false", listing->stock, product_iid,
           listing->seller->iid);
  }
  puts("]]");
  fflush(stdout);
  return TYPE_BRIDGE_STATUS_OK;
}

/* Items read through Item: each row is the concrete Drink or Book. */
static void print_item(const tb_writes_item_plan_view_t *item) {
  if (item->kind == tb_writes_drink_model.ordinal) {
    const tb_writes_drink_plan_exact_view_t *drink = &item->value.drink;
    printf("{\"type\":\"drink\",\"iid\":\"%s\",\"deleted\":%s,\"fields\":{\"sku\":", drink->iid,
           drink->deleted ? "true" : "false");
    json_string(drink->sku);
    printf(",\"price\":%" PRId64 ",\"volume\":%" PRId64 "},\"roles\":{}}", drink->price,
           drink->volume);
  } else {
    const tb_writes_book_plan_exact_view_t *book = &item->value.book;
    printf("{\"type\":\"book\",\"iid\":\"%s\",\"deleted\":%s,\"fields\":{\"sku\":", book->iid,
           book->deleted ? "true" : "false");
    json_string(book->sku);
    printf(",\"price\":%" PRId64 ",\"author\":", book->price);
    json_string(book->author);
    fputs("},\"roles\":{}}", stdout);
  }
}

static type_bridge_status_t print_inventory(const type_bridge_rows_result_t *rows,
                                           type_bridge_execution_diagnostics_t **diagnostics) {
  size_t count;
  const char *last = NULL;
  bool comma = false;
  TRY(type_bridge_rows_result_count(rows, &count, diagnostics));
  fputs("[\"inventory\",[", stdout);
  for (size_t row = 0; row < count; ++row) {
    const tb_writes_store_plan_view_t *store;
    const tb_writes_item_plan_view_t *item;
    size_t buyers;
    TRY(tb_writes_store_at(rows, row, 0, &store, diagnostics));
    TRY(tb_writes_item_at(rows, row, 1, &item, diagnostics));
    TRY(type_bridge_rows_result_collect_count(rows, row, 2, &buyers, diagnostics));
    if (!last || strcmp(store->iid, last)) {
      if (last)
        fputs("]],", stdout);
      putchar('[');
      json_string(store->iid);
      fputs(",[", stdout);
      last = store->iid;
      comma = false;
    }
    if (!item) {
      if (buyers)
        return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
      continue;
    }
    if (comma)
      putchar(',');
    comma = true;
    putchar('[');
    print_item(item);
    fputs(",[", stdout);
    for (size_t i = 0; i < buyers; ++i) {
      const tb_writes_account_plan_view_t *buyer;
      TRY(tb_writes_account_collect_at(rows, row, 2, i, &buyer, diagnostics));
      if (i)
        putchar(',');
      json_string(buyer->iid);
    }
    fputs("]]", stdout);
  }
  if (last)
    fputs("]]", stdout);
  puts("]]");
  fflush(stdout);
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t print_items(const type_bridge_rows_result_t *rows,
                                        type_bridge_execution_diagnostics_t **diagnostics) {
  size_t count;
  TRY(type_bridge_rows_result_count(rows, &count, diagnostics));
  fputs("[\"models\",[", stdout);
  for (size_t index = 0; index < count; ++index) {
    const tb_writes_item_plan_view_t *item;
    TRY(tb_writes_item_at(rows, index, 0, &item, diagnostics));
    if (index)
      putchar(',');
    print_item(item);
  }
  puts("]]");
  fflush(stdout);
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t print_books(const type_bridge_rows_result_t *rows,
                                        type_bridge_execution_diagnostics_t **diagnostics) {
  size_t count;
  TRY(type_bridge_rows_result_count(rows, &count, diagnostics));
  fputs("[\"models\",[", stdout);
  for (size_t index = 0; index < count; ++index) {
    const tb_writes_book_plan_view_t *book;
    TRY(tb_writes_book_at(rows, index, 0, &book, diagnostics));
    if (index)
      putchar(',');
    printf("{\"type\":\"book\",\"iid\":\"%s\",\"deleted\":%s,\"fields\":{\"sku\":", book->iid,
           book->deleted ? "true" : "false");
    json_string(book->sku);
    printf(",\"price\":%" PRId64 ",\"author\":", book->price);
    json_string(book->author);
    fputs("},\"roles\":{}}", stdout);
  }
  puts("]]");
  fflush(stdout);
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t print_accounts(const type_bridge_rows_result_t *rows,
                                           type_bridge_execution_diagnostics_t **diagnostics) {
  size_t count;
  TRY(type_bridge_rows_result_count(rows, &count, diagnostics));
  fputs("[\"models\",[", stdout);
  for (size_t index = 0; index < count; ++index) {
    const tb_writes_account_plan_view_t *account;
    TRY(tb_writes_account_at(rows, index, 0, &account, diagnostics));
    if (index)
      putchar(',');
    printf("{\"type\":\"account\",\"iid\":\"%s\",\"deleted\":%s,\"fields\":{\"account-id\":",
           account->iid, account->deleted ? "true" : "false");
    json_string(account->account_id);
    printf(",\"balance\":%" PRId64, account->balance);
    if (account->has_opened_at)
      printf(",\"opened-at\":\"%s\"", account->opened_at);
    fputs("},\"roles\":{}}", stdout);
  }
  puts("]]");
  fflush(stdout);
  return TYPE_BRIDGE_STATUS_OK;
}

/* Every plan the statements stage, in order, as hex, from the plan bytes accessor.
 * plan_bytes gives each plan's canonical JSON on a line of its own. */
static type_bridge_status_t print_plans(type_bridge_plan_builder_t *plan,
                                        const statements_t *action,
                                        type_bridge_execution_diagnostics_t **diagnostics) {
  fputs("[\"plans\",[", stdout);
  int first = 1;
  for (size_t i = 0; i < action->count; ++i) {
    const statement_t *statement = &action->statements[i];
    type_bridge_canonical_bytes_t *bytes = NULL;
    type_bridge_byte_view_t lines;
    TRY(type_bridge_plan_step_plan_bytes(plan, statement->steps, statement->count,
                                         statement->shape, &bytes, diagnostics));
    TRY(type_bridge_canonical_bytes_view(bytes, &lines));
    for (size_t at = 0; at < lines.length; ++at) {
      if (at == 0 || lines.data[at - 1] == '\n') {
        fputs(first ? "\"" : ",\"", stdout);
        first = 0;
      }
      if (lines.data[at] == '\n')
        putchar('"');
      else
        printf("%02x", lines.data[at]);
    }
    type_bridge_canonical_bytes_close(&bytes);
  }
  puts("]]");
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t race(type_bridge_database_t *db, type_bridge_proxy_connection_t *proxy,
                                 type_bridge_plan_builder_t *plan, const statements_t *action,
                                 int racing, int wait, type_bridge_rows_result_t **rows,
                                 type_bridge_execution_diagnostics_t **diagnostics) {
  for (unsigned attempt = 1;; ++attempt) {
    type_bridge_staged_transaction_t *tx = NULL;
    type_bridge_staged_step_t *bought = NULL;
    type_bridge_status_t status =
        db ? type_bridge_database_transaction(db, TYPE_BRIDGE_TRANSACTION_WRITE, &tx, diagnostics)
           : type_bridge_proxy_connection_transaction(proxy, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
                                                      diagnostics);
    for (size_t i = 0; status == TYPE_BRIDGE_STATUS_OK && i < action->count; ++i) {
      const statement_t *statement = &action->statements[i];
      type_bridge_staged_step_free(&bought);
      status = type_bridge_staged_transaction_stage_step(
          tx, plan, statement->steps, statement->count, statement->shape, &bought, diagnostics);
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
    }
    type_bridge_staged_step_free(&bought);
    type_bridge_staged_transaction_close(&tx);
    if (!racing || !retry || attempt == MAX_ATTEMPTS)
      return status;
    type_bridge_execution_diagnostics_close(diagnostics);
  }
}

static type_bridge_status_t execute(type_bridge_database_t *db,
                                    type_bridge_proxy_connection_t *proxy,
                                    type_bridge_plan_builder_t *plan, const statements_t *action,
                                    answer_printer_t print_answer, int racing, int repeats,
                                    const char *refusal,
                                    type_bridge_execution_diagnostics_t **diagnostics) {
  int wait = racing;
  size_t count;
  do {
    const statement_t *first = &action->statements[0];
    type_bridge_rows_result_t *rows = NULL;
    type_bridge_status_t status;
    if (action->read_only)
      status = db ? type_bridge_database_read(db, plan, first->steps, first->count, first->shape,
                                              &rows, diagnostics)
                  : type_bridge_proxy_connection_read(proxy, plan, first->steps, first->count,
                                                      first->shape, &rows, diagnostics);
    else if (racing || action->count > 1)
      status = race(db, proxy, plan, action, racing, wait, &rows, diagnostics);
    else
      status = db ? type_bridge_database_write(db, plan, first->steps, first->count, first->shape,
                                               &rows, diagnostics)
                  : type_bridge_proxy_connection_write(proxy, plan, first->steps, first->count,
                                                       first->shape, &rows, diagnostics);
    if (status != TYPE_BRIDGE_STATUS_OK) {
      type_bridge_execution_diagnostic_view_v1_t error;
      if (!refusal || !*diagnostics ||
          type_bridge_execution_diagnostics_get_v1(*diagnostics, 0, &error) !=
              TYPE_BRIDGE_STATUS_OK ||
          error.code.length != strlen(refusal) ||
          memcmp(error.code.data, refusal, error.code.length))
        return status;
      printf("[\"failure\",{\"code\":\"%s\"}]\n", refusal);
      type_bridge_execution_diagnostics_close(diagnostics);
      return TYPE_BRIDGE_STATUS_OK;
    }
    TRY(type_bridge_rows_result_count(rows, &count, diagnostics));
    TRY(print_answer(rows, diagnostics));
    type_bridge_rows_result_free(&rows);
    wait = 0;
  } while (repeats && count);
  return TYPE_BRIDGE_STATUS_OK;
}

static const struct {
  const char *name;
  type_bridge_status_t (*build)(type_bridge_plan_builder_t *, const char *, statements_t *);
  answer_printer_t print_answer;
} statements[] = {
    {"buys_a_coke", buys_a_coke, print_orders},
    {"checks_out_a_coke", checks_out_a_coke, print_orders},
    {"cancels_an_order", cancels_an_order, print_orders},
    {"takes_the_oldest_open_order", takes_the_oldest_open_order, print_orders},
    {"what_the_stores_sell", what_the_stores_sell, print_inventory},
    {"drops_unstocked_items", drops_unstocked_items, print_items},
    {"clears_its_sold_out_shelf", clears_its_sold_out_shelf, print_listings},
    {"lists_each_drink_dearer_than_a_cheap_one", lists_each_drink_dearer_than_a_cheap_one,
     print_listings},
    {"lists_each_dearer_drink_once", lists_each_dearer_drink_once, print_listings},
    {"puts_a_coke_listing", puts_a_coke_listing, print_listings},
    {"gives_the_first_customer_a_bonus", gives_the_first_customer_a_bonus, print_accounts},
    {"adds_a_paperback", adds_a_paperback, print_books},
};

static type_bridge_status_t run(const char *name, const char *actor, const char *route, int racing,
                                int repeats, const char *refusal,
                                type_bridge_execution_diagnostics_t **diagnostics) {
  type_bridge_plan_builder_t *plan = NULL;
  TRY(tb_writes_plan_open(NULL, &plan, diagnostics));
  statements_t action = {0};
  answer_printer_t print_answer = NULL;
  for (size_t i = 0; i < sizeof(statements) / sizeof(*statements); ++i) {
    if (!strcmp(name, statements[i].name)) {
      print_answer = statements[i].print_answer;
      TRY(statements[i].build(plan, actor, &action));
      break;
    }
  }
  if (!action.count) {
    fprintf(stderr, "Missing statement %s\n", name);
    return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
  }
  if (!strcmp(route, "plans")) {
    TRY(print_plans(plan, &action, diagnostics));
    type_bridge_plan_builder_free(&plan);
    return TYPE_BRIDGE_STATUS_OK;
  }
  type_bridge_schema_package_t *package = NULL;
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
    TRY(execute(database, NULL, plan, &action, print_answer, racing, repeats, refusal,
                diagnostics));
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
    TRY(execute(NULL, proxy, plan, &action, print_answer, racing, repeats, refusal, diagnostics));
    TRY(type_bridge_proxy_connection_close(&proxy));
  }
  type_bridge_plan_builder_free(&plan);
  type_bridge_schema_package_close(&package);
  return TYPE_BRIDGE_STATUS_OK;
}

int main(int argc, char **argv) {
  int repeats = argc >= 5 && !strcmp(argv[4], "race-until-empty");
  if (argc < 4 || argc > 6 || (argc >= 5 && !repeats && strcmp(argv[4], "race")))
    return EXIT_FAILURE;
  if (strcmp(argv[3], "direct") && strcmp(argv[3], "proxy") && strcmp(argv[3], "plans"))
    return EXIT_FAILURE;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_status_t status =
      run(argv[1], argv[2], argv[3], argc >= 5, repeats, argc == 6 ? argv[5] : NULL, &diagnostics);
  if (status != TYPE_BRIDGE_STATUS_OK && diagnostics) {
    type_bridge_execution_diagnostic_view_v1_t first;
    if (type_bridge_execution_diagnostics_get_v1(diagnostics, 0, &first) == TYPE_BRIDGE_STATUS_OK)
      fprintf(stderr, "%.*s: %.*s\n", (int)first.code.length, first.code.data,
              (int)first.message.length, first.message.data);
  }
  type_bridge_execution_diagnostics_close(&diagnostics);
  return status == TYPE_BRIDGE_STATUS_OK ? EXIT_SUCCESS : EXIT_FAILURE;
}
