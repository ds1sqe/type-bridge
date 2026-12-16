/*
 * The shop checkout of the `writes` SDK conformance suite, in C17.
 *
 * A checkout takes a whole cart at once: every line must be in stock and the
 * account must cover the total, and then every stock, the balance and the
 * order lines change together. So a cart is one statement, and one statement
 * is one TypeQL query. If any check fails the match is empty, nothing is
 * written, and the statement counts 0 rows: check the answer.
 *
 * Several statements staged in one transaction commit together, and each sees
 * the writes staged before it. A statement whose check fails does not stop
 * the others, so a check that must gate the whole cart belongs in the cart's
 * own statement. In the race step BUYERS buyers commit the checkout of the
 * last lamp at once; the losers get a retry-safe conflict, store nothing, and
 * retry on a fresh snapshot where the lamp is gone.
 *
 * It builds every statement from the generated package's steps, then, when a
 * live target is configured, runs the steps of
 * tests/contracts/sdk_conformance/writes/shop/program.json directly and over
 * the proxy. It prints one JSON report. <tb_writes/models.h> is the package
 * generated from tests/contracts/sdk_conformance/writes/shop.
 */
/* pthread barriers are POSIX, hidden by -std=c17 without this. */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <tb_writes/models.h>

#define STATEMENT_COUNT 19u
#define STEP_COUNT 10u
#define MAX_STEP_STATEMENTS 4u
#define MAX_LINES 2u
/* A checkout: the buyer, a stock per line, the balance, an order line per line. */
#define MAX_STEPS (2u * MAX_LINES + 2u)
/* The race step: this many buyers commit its one statement at once. */
#define BUYERS 8u
#define ATTEMPTS 20u

#define CHECK(call)                                                            \
  do {                                                                         \
    if ((status = (call)) != TYPE_BRIDGE_STATUS_OK) {                          \
      fprintf(stderr, "%s:%d: status %d\n", __func__, __LINE__, (int)status);  \
      goto done;                                                               \
    }                                                                          \
  } while (0)

static type_bridge_byte_view_t view(const char *text) {
  type_bridge_byte_view_t value;
  value.data = (const uint8_t *)text;
  value.length = text == NULL ? 0u : strlen(text);
  return value;
}

/* One statement: its steps, in order, on the program's plan. Every
 * statement answers how many rows it matched (TYPE_BRIDGE_PLAN_STEP_COUNT). */
typedef struct statement {
  tb_step_t steps[MAX_STEPS];
  size_t count;
} statement_t;

/* Three accounts in one statement, counted. */
static type_bridge_status_t seed_accounts(type_bridge_plan_builder_t *plan, statement_t *out) {
  const tb_writes_account_values_t rows[] = {{"A1", 100, true}, {"A2", 30, true}, {"R1", 100, true}};
  out->count = 1u;
  return tb_writes_account_insert_many(plan, rows, 3u, &out->steps[0]);
}

/* Four items with a price and a stock in one statement, counted. */
static type_bridge_status_t seed_items(type_bridge_plan_builder_t *plan, statement_t *out) {
  const tb_writes_item_values_t rows[] = {{3, true, "pen", 10, true},
                                          {40, true, "book", 1, true},
                                          {12, true, "mug", 5, true},
                                          {10, true, "lamp", 1, true}};
  out->count = 1u;
  return tb_writes_item_insert_many(plan, rows, 4u, &out->steps[0]);
}

/* One cart line: an item's sku and the quantity taken. */
typedef struct line {
  const char *sku;
  int64_t quantity;
} line_t;

/* --8<-- [start:checkout] */
/* The cart's total. Each call reads the prices again, as the other SDKs'
 * expressions do. */
static tb_integer_64_t total(type_bridge_plan_builder_t *plan, const tb_writes_item_handle_t *items,
                             const line_t *cart, size_t lines) {
  tb_integer_64_t sum = tb_integer_64_mul(tb_writes_item_plan_price(plan, items[0]),
                                          tb_integer_64(cart[0].quantity));
  for (size_t at = 1u; at < lines; ++at)
    sum = tb_integer_64_add(sum, tb_integer_64_mul(tb_writes_item_plan_price(plan, items[at]),
                                                   tb_integer_64(cart[at].quantity)));
  return sum;
}

/* The whole cart in one query: check every line and the total, then write. */
static type_bridge_status_t checkout(type_bridge_plan_builder_t *plan, const char *account_id,
                                     const char *order_id, const line_t *cart, size_t lines,
                                     statement_t *out) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  tb_writes_item_handle_t items[MAX_LINES];
  tb_writes_account_handle_t buyer;
  size_t at, step = 0u;
  for (at = 0u; at < lines; ++at) {
    CHECK(tb_writes_item_get(plan, cart[at].sku, &items[at]));
    tb_integer_64_t stock = tb_writes_item_plan_stock(plan, items[at]);
    CHECK(tb_writes_item_where(plan, &items[at],
                               tb_integer_64_ge(stock, tb_integer_64(cart[at].quantity))));
  }
  /* The buyer is matched first, so its match holds every check. */
  CHECK(tb_writes_account_get(plan, account_id, &buyer));
  tb_integer_64_t balance = tb_writes_account_plan_balance(plan, buyer);
  CHECK(tb_writes_account_where(plan, &buyer,
                                tb_integer_64_ge(balance, total(plan, items, cart, lines))));
  CHECK(tb_writes_account_rows(plan, buyer, &out->steps[step++]));
  for (at = 0u; at < lines; ++at) {
    tb_writes_item_set_t take = {.stock = tb_integer_64_sub(tb_writes_item_plan_stock(plan, items[at]),
                                                            tb_integer_64(cart[at].quantity))};
    CHECK(tb_writes_item_set(plan, items[at], &take, &out->steps[step++]));
  }
  tb_writes_account_set_t pay = {.balance = tb_integer_64_sub(
                                     tb_writes_account_plan_balance(plan, buyer),
                                     total(plan, items, cart, lines))};
  CHECK(tb_writes_account_set(plan, buyer, &pay, &out->steps[step++]));
  for (at = 0u; at < lines; ++at) {
    tb_writes_order_line_values_t order = {.order_id = order_id,
                                           .has_order_id = true,
                                           .quantity = cart[at].quantity,
                                           .has_quantity = true,
                                           .buyer = buyer,
                                           .item = items[at]};
    CHECK(tb_writes_order_line_insert(plan, &order, &out->steps[step++], NULL));
  }
  out->count = step;
done:
  return status;
}
/* --8<-- [end:checkout] */

/* Count the accounts whose id and balance hold the given values. */
static type_bridge_status_t balance_is(type_bridge_plan_builder_t *plan, const char *account_id,
                                       int64_t value, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_account_handle_t account;
  CHECK(tb_writes_account_get(plan, account_id, &account));
  tb_integer_64_t balance = tb_writes_account_plan_balance(plan, account);
  CHECK(tb_writes_account_where(plan, &account, tb_integer_64_eq(balance, tb_integer_64(value))));
  out->count = 1u;
  CHECK(tb_writes_account_rows(plan, account, &out->steps[0]));
done:
  return status;
}

/* Count the items whose sku and stock hold the given values. */
static type_bridge_status_t stock_is(type_bridge_plan_builder_t *plan, const char *sku,
                                     int64_t value, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_item_handle_t item;
  CHECK(tb_writes_item_get(plan, sku, &item));
  tb_integer_64_t stock = tb_writes_item_plan_stock(plan, item);
  CHECK(tb_writes_item_where(plan, &item, tb_integer_64_eq(stock, tb_integer_64(value))));
  out->count = 1u;
  CHECK(tb_writes_item_rows(plan, item, &out->steps[0]));
done:
  return status;
}

static type_bridge_status_t order_lines(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_order_line_handle_t line;
  CHECK(tb_writes_order_line_all(plan, &line));
  out->count = 1u;
  CHECK(tb_writes_order_line_rows(plan, line, &out->steps[0]));
done:
  return status;
}

#define CART(name, account, order, ...)                                                            \
  static type_bridge_status_t name(type_bridge_plan_builder_t *plan, statement_t *out) {           \
    const line_t cart[] = {__VA_ARGS__};                                                           \
    return checkout(plan, account, order, cart, sizeof(cart) / sizeof(*cart), out);                \
  }
#define BALANCE_IS(name, account, value)                                                           \
  static type_bridge_status_t name(type_bridge_plan_builder_t *plan, statement_t *out) {           \
    return balance_is(plan, account, value, out);                                                  \
  }
#define STOCK_IS(name, sku, value)                                                                 \
  static type_bridge_status_t name(type_bridge_plan_builder_t *plan, statement_t *out) {           \
    return stock_is(plan, sku, value, out);                                                        \
  }

CART(checkout_a1, "A1", "O1", {"pen", 2}, {"book", 1})
BALANCE_IS(a1_paid, "A1", 54)
STOCK_IS(book_sold_out, "book", 0)
STOCK_IS(pens_left, "pen", 8)
CART(checkout_a2, "A2", "O2", {"mug", 1}, {"book", 1})
CART(checkout_short, "A2", "O3", {"mug", 3})
STOCK_IS(mugs_kept, "mug", 5)
BALANCE_IS(a2_kept, "A2", 30)
CART(checkout_a2_mug, "A2", "O4", {"mug", 1})
CART(checkout_a2_pens, "A2", "O5", {"pen", 6})
BALANCE_IS(a2_spent, "A2", 0)
STOCK_IS(pens_final, "pen", 2)
STOCK_IS(mugs_final, "mug", 4)
CART(race_lamp, "R1", "L1", {"lamp", 1})
STOCK_IS(lamp_sold_out, "lamp", 0)
BALANCE_IS(r1_paid_once, "R1", 90)

typedef type_bridge_status_t (*statement_fn)(type_bridge_plan_builder_t *, statement_t *);

static const char *const NAMES[STATEMENT_COUNT] = {
    "seed_accounts",   "seed_items",       "checkout_a1", "a1_paid",
    "book_sold_out",   "pens_left",        "lines",       "checkout_a2",
    "checkout_short",  "mugs_kept",        "a2_kept",     "checkout_a2_mug",
    "checkout_a2_pens", "a2_spent",        "pens_final",  "mugs_final",
    "race_lamp",       "lamp_sold_out",    "r1_paid_once"};
static const statement_fn BUILDERS[STATEMENT_COUNT] = {
    seed_accounts,    seed_items,     checkout_a1, a1_paid,
    book_sold_out,    pens_left,      order_lines, checkout_a2,
    checkout_short,   mugs_kept,      a2_kept,     checkout_a2_mug,
    checkout_a2_pens, a2_spent,       pens_final,  mugs_final,
    race_lamp,        lamp_sold_out,  r1_paid_once};

/* A write or read step stages the statements it names, by index into NAMES,
 * in one transaction and commits once; every read step also counts `lines`.
 * A race step commits its one statement from BUYERS transactions at once. */
typedef enum step_kind { STEP_WRITE, STEP_READ, STEP_RACE } step_kind_t;

typedef struct step {
  const char *name;
  step_kind_t kind;
  size_t count;
  size_t statements[MAX_STEP_STATEMENTS];
} step_t;

static const step_t STEPS[STEP_COUNT] = {
    {"seed", STEP_WRITE, 2u, {0u, 1u}},
    {"checkout", STEP_WRITE, 1u, {2u}},
    {"checked_out", STEP_READ, 4u, {3u, 4u, 5u, 6u}},
    {"sold_out", STEP_WRITE, 1u, {7u}},
    {"short", STEP_WRITE, 1u, {8u}},
    {"unchanged", STEP_READ, 3u, {9u, 10u, 6u}},
    {"two_carts", STEP_WRITE, 2u, {11u, 12u}},
    {"final", STEP_READ, 4u, {13u, 14u, 15u, 6u}},
    {"race", STEP_RACE, 1u, {16u}},
    {"raced", STEP_READ, 3u, {17u, 18u, 6u}},
};

/* Print the statement's one plan as hex, from the plan bytes accessor. */
static type_bridge_status_t print_hex(type_bridge_plan_builder_t *plan,
                                      const statement_t *statement) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_canonical_bytes_t *bytes = NULL;
  type_bridge_byte_view_t lines = {NULL, 0u};
  CHECK(type_bridge_plan_step_plan_bytes(plan, statement->steps, statement->count,
                                         TYPE_BRIDGE_PLAN_STEP_COUNT, &bytes, &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(bytes, &lines));
  /* One plan is one line of canonical JSON. */
  if (lines.length == 0u || memchr(lines.data, '\n', lines.length) != lines.data + lines.length - 1u) {
    status = TYPE_BRIDGE_STATUS_PANIC;
    goto done;
  }
  for (size_t at = 0u; at + 1u < lines.length; ++at) printf("%02x", lines.data[at]);
done:
  type_bridge_canonical_bytes_close(&bytes);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

/* What a fresh connection opens: the direct database (`config`) or the
 * proxy (`options`). */
typedef struct source {
  const type_bridge_runtime_t *runtime;
  const type_bridge_schema_package_t *package;
  const type_bridge_database_config_t *config;
  const type_bridge_proxy_connection_options_v1_t *options;
} source_t;

/* One open connection: a direct database or a proxy connection. */
typedef struct connection {
  type_bridge_database_t *database;
  type_bridge_proxy_connection_t *proxy;
} connection_t;

static type_bridge_status_t connect_to(const source_t *source, connection_t *connection) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  if (source->config != NULL)
    status = type_bridge_database_open(source->runtime, source->package, source->config, NULL,
                                          &connection->database, &diagnostics);
  else
    status = type_bridge_proxy_connection_open_v1(source->package, source->options, NULL,
                                                  &connection->proxy, &diagnostics);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

static void disconnect(connection_t *connection) {
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  if (connection->database != NULL)
    (void)type_bridge_database_close(&connection->database, &diagnostics);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  (void)type_bridge_proxy_connection_close(&connection->proxy);
}

/* Opens one transaction of `kind` on the direct database or the proxy. */
static type_bridge_status_t open_transaction(const connection_t *connection, uint32_t kind,
                                             type_bridge_staged_transaction_t **transaction,
                                             type_bridge_execution_diagnostics_t **diagnostics) {
  if (connection->database != NULL)
    return type_bridge_database_transaction(connection->database, kind, transaction, diagnostics);
  return type_bridge_proxy_connection_transaction(connection->proxy, kind, transaction,
                                                  diagnostics);
}

/* --8<-- [start:stage] */
/* Stage `step`'s statements in one transaction, commit once, and print their
 * counts as `"name":{...}`. */
static type_bridge_status_t run_step(const connection_t *connection, const step_t *step,
                                     const char *separator, type_bridge_plan_builder_t *plan,
                                     const statement_t *statements) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged[MAX_STEP_STATEMENTS] = {NULL, NULL, NULL, NULL};
  type_bridge_rows_result_t *answer = NULL;
  uint32_t kind =
      step->kind == STEP_READ ? TYPE_BRIDGE_TRANSACTION_READ : TYPE_BRIDGE_TRANSACTION_WRITE;
  size_t index;
  CHECK(open_transaction(connection, kind, &transaction, &diagnostics));
  for (index = 0u; index < step->count; ++index) {
    const statement_t *statement = &statements[step->statements[index]];
    CHECK(type_bridge_staged_transaction_stage_step(transaction, plan, statement->steps,
                                                    statement->count, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                                    &staged[index], &diagnostics));
  }
  CHECK(type_bridge_staged_transaction_commit(transaction, &diagnostics));
  /* The step committed; each answer is known only now. */
  printf("%s\"%s\":{", separator, step->name);
  for (index = 0u; index < step->count; ++index) {
    int64_t count = 0;
    CHECK(type_bridge_staged_step_rows(staged[index], &answer, &diagnostics));
    CHECK(type_bridge_rows_result_integer_64(answer, 0u, 0u, &count, &diagnostics));
    type_bridge_rows_result_free(&answer);
    printf("%s\"%s\":[\"count\",%lld]", index == 0u ? "" : ",", NAMES[step->statements[index]],
           (long long)count);
  }
  printf("}");
done:
  type_bridge_rows_result_free(&answer);
  type_bridge_staged_transaction_close(&transaction);
  for (index = 0u; index < MAX_STEP_STATEMENTS; ++index) type_bridge_staged_step_free(&staged[index]);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}
/* --8<-- [end:stage] */

/* One racing buyer. Its connection, plan and transactions are its own: the
 * ABI does not document a handle as shareable across threads. */
typedef struct buyer {
  connection_t connection;
  type_bridge_plan_builder_t *plan;
  statement_t statement;
  pthread_barrier_t *ready;
  int64_t bought;
  int conflicts;
  type_bridge_status_t status;
} buyer_t;

/* --8<-- [start:race] */
/* A retry-safe conflict: another commit won and nothing was stored. */
static int lost_race(const type_bridge_execution_diagnostics_t *diagnostics) {
  type_bridge_execution_failure_v1_t failure;
  return diagnostics != NULL &&
         type_bridge_execution_diagnostics_failure_get_v1(diagnostics, 0u, &failure) ==
             TYPE_BRIDGE_STATUS_OK &&
         failure.retry_safe && failure.reason == TYPE_BRIDGE_FAILURE_REASON_CONFLICT;
}

/* Stage the statement, wait until every buyer has staged so the commits
 * overlap, then commit. A buyer that loses gets a retry-safe conflict and
 * nothing it staged is stored; it runs the whole transaction again on a fresh
 * snapshot, where the lamp is gone. */
static void *buy(void *argument) {
  buyer_t *buyer = (buyer_t *)argument;
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  unsigned attempt;
  for (attempt = 0u; attempt < ATTEMPTS; ++attempt) {
    type_bridge_staged_transaction_t *transaction = NULL;
    type_bridge_staged_step_t *bought = NULL;
    type_bridge_rows_result_t *answer = NULL;
    type_bridge_execution_diagnostics_t *diagnostics = NULL;
    int retry = 0;
    status = open_transaction(&buyer->connection, TYPE_BRIDGE_TRANSACTION_WRITE, &transaction,
                              &diagnostics);
    if (status == TYPE_BRIDGE_STATUS_OK)
      status = type_bridge_staged_transaction_stage_step(
          transaction, buyer->plan, buyer->statement.steps, buyer->statement.count,
          TYPE_BRIDGE_PLAN_STEP_COUNT, &bought, &diagnostics);
    /* Every buyer reaches the barrier once, even after a failure, so none
     * waits forever. */
    if (attempt == 0u) (void)pthread_barrier_wait(buyer->ready);
    if (status == TYPE_BRIDGE_STATUS_OK) {
      status = type_bridge_staged_transaction_commit(transaction, &diagnostics);
      /* A lost race stored nothing: run the whole transaction again. */
      retry = status != TYPE_BRIDGE_STATUS_OK && lost_race(diagnostics) && attempt + 1u < ATTEMPTS;
    }
    if (status == TYPE_BRIDGE_STATUS_OK)
      status = type_bridge_staged_step_rows(bought, &answer, &diagnostics);
    if (status == TYPE_BRIDGE_STATUS_OK)
      status = type_bridge_rows_result_integer_64(answer, 0u, 0u, &buyer->bought, &diagnostics);
    type_bridge_rows_result_free(&answer);
    type_bridge_staged_transaction_close(&transaction);
    type_bridge_staged_step_free(&bought);
    (void)type_bridge_execution_diagnostics_close(&diagnostics);
    if (!retry) break;
    ++buyer->conflicts;
  }
  buyer->status = status;
  return NULL;
}

/* BUYERS buyers commit statement `index` at once; `out_bought` is the sum of
 * their counts. */
static type_bridge_status_t race(const source_t *source, size_t index, int64_t *out_bought) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  buyer_t buyers[BUYERS];
  pthread_t threads[BUYERS];
  pthread_barrier_t ready;
  int conflicts = 0;
  size_t buyer;
  *out_bought = 0;
  memset(buyers, 0, sizeof(buyers));
  for (buyer = 0u; buyer < BUYERS; ++buyer) buyers[buyer].ready = &ready;
  /* Connections and plans are opened here, one thread at a time. */
  for (buyer = 0u; status == TYPE_BRIDGE_STATUS_OK && buyer < BUYERS; ++buyer) {
    status = connect_to(source, &buyers[buyer].connection);
    if (status == TYPE_BRIDGE_STATUS_OK) {
      type_bridge_execution_diagnostics_t *diagnostics = NULL;
      status = tb_writes_plan_open(NULL, &buyers[buyer].plan, &diagnostics);
      (void)type_bridge_execution_diagnostics_close(&diagnostics);
    }
    if (status == TYPE_BRIDGE_STATUS_OK)
      status = BUILDERS[index](buyers[buyer].plan, &buyers[buyer].statement);
  }
  if (status == TYPE_BRIDGE_STATUS_OK && pthread_barrier_init(&ready, NULL, BUYERS) != 0)
    status = TYPE_BRIDGE_STATUS_PANIC;
  if (status == TYPE_BRIDGE_STATUS_OK) {
    for (buyer = 0u; buyer < BUYERS; ++buyer) {
      if (pthread_create(&threads[buyer], NULL, buy, &buyers[buyer]) != 0) {
        /* The started buyers wait at the barrier for all BUYERS. */
        fprintf(stderr, "race: cannot start buyer %u\n", (unsigned)buyer);
        exit(EXIT_FAILURE);
      }
    }
    for (buyer = 0u; buyer < BUYERS; ++buyer) (void)pthread_join(threads[buyer], NULL);
    (void)pthread_barrier_destroy(&ready);
    for (buyer = 0u; buyer < BUYERS; ++buyer) {
      if (status == TYPE_BRIDGE_STATUS_OK) status = buyers[buyer].status;
      *out_bought += buyers[buyer].bought;
      conflicts += buyers[buyer].conflicts;
    }
    /* Diagnostic only: how many commits lost and were retried varies by run. */
    if (status == TYPE_BRIDGE_STATUS_OK) fprintf(stderr, "race: %d conflicts retried\n", conflicts);
  }
  for (buyer = 0u; buyer < BUYERS; ++buyer) {
    type_bridge_plan_builder_free(&buyers[buyer].plan);
    disconnect(&buyers[buyer].connection);
  }
  return status;
}
/* --8<-- [end:race] */

/* Run every step on `connection`, printing `{"seed":{...},...}`; the race
 * step opens its buyers' connections from `source`. */
static type_bridge_status_t run_program(const source_t *source, const connection_t *connection,
                                        type_bridge_plan_builder_t *plan,
                                        const statement_t *statements) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  size_t step;
  printf("{");
  for (step = 0u; step < STEP_COUNT; ++step) {
    const step_t *current = &STEPS[step];
    const char *separator = step == 0u ? "" : ",";
    if (current->kind == STEP_RACE) {
      int64_t bought = 0;
      status = race(source, current->statements[0], &bought);
      if (status == TYPE_BRIDGE_STATUS_OK)
        printf("%s\"%s\":{\"%s\":[\"count\",%lld]}", separator, current->name,
               NAMES[current->statements[0]], (long long)bought);
    } else {
      status = run_step(connection, current, separator, plan, statements);
    }
    if (status != TYPE_BRIDGE_STATUS_OK) {
      fprintf(stderr, "step %s failed: status %d\n", current->name, (int)status);
      break;
    }
  }
  printf("}");
  return status;
}

static uint32_t http_port(void) {
  const char *text = getenv("TYPEDB_HTTP_PORT");
  char *end = NULL;
  unsigned long value;
  if (text == NULL || text[0] == '\0') return 8000u;
  errno = 0;
  value = strtoul(text, &end, 10);
  if (errno != 0 || end == text || *end != '\0' || value == 0ul || value > 65535ul) return 0u;
  return (uint32_t)value;
}

static const char *env_or(const char *name, const char *fallback) {
  const char *value = getenv(name);
  return value == NULL || value[0] == '\0' ? fallback : value;
}

int main(void) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_execution_diagnostics_t *package_diagnostics = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_plan_builder_t *plan = NULL;
  connection_t direct = {NULL, NULL}, proxied = {NULL, NULL};
  statement_t statements[STATEMENT_COUNT];
  const char *database_name = env_or("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE", NULL);
  const char *endpoint = env_or("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT", NULL);
  const char *separator = "";
  size_t index;

  CHECK(tb_writes_schema_package_open(&package, &package_diagnostics));
  CHECK(tb_writes_plan_open(NULL, &plan, &diagnostics));
  for (index = 0u; index < STATEMENT_COUNT; ++index) CHECK(BUILDERS[index](plan, &statements[index]));
  printf("{\"binding\":\"c\",\"plans\":{");
  for (index = 0u; index < STATEMENT_COUNT; ++index) {
    printf("%s\"%s\":\"", index == 0u ? "" : ",", NAMES[index]);
    CHECK(print_hex(plan, &statements[index]));
    printf("\"");
  }
  printf("},\"results\":{");
  if (database_name != NULL) {
    type_bridge_runtime_config_v1_t runtime_config = {
        sizeof(type_bridge_runtime_config_v1_t), TYPE_BRIDGE_RUNTIME_CONFIG_VERSION, 2u, 0u,
        {0u, 0u, 0u, 0u}};
    type_bridge_database_config_t config;
    source_t source = {NULL, NULL, NULL, NULL};
    CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
    memset(&config, 0, sizeof(config));
    config.struct_size = sizeof(config);
    config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
    config.address = view(env_or("TYPEDB_ADDRESS", "localhost:1729"));
    config.database = view(database_name);
    const char *username = getenv("TYPEDB_USERNAME");
    const char *password = getenv("TYPEDB_PASSWORD");
    if (username == NULL && password == NULL) {
      username = "admin";
      password = "password";
    }
    config.username = view(username == NULL ? "" : username);
    config.password = view(password == NULL ? "" : password);
    config.http_port = http_port();
    config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    source.runtime = runtime;
    source.package = package;
    source.config = &config;
    CHECK(connect_to(&source, &direct));
    printf("\"direct\":");
    CHECK(run_program(&source, &direct, plan, statements));
    separator = ",";
  }
  if (endpoint != NULL) {
    type_bridge_proxy_connection_options_v1_t options;
    source_t source = {NULL, NULL, NULL, NULL};
    memset(&options, 0, sizeof(options));
    options.struct_size = sizeof(options);
    options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
    options.endpoint = view(endpoint);
    options.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    source.package = package;
    source.options = &options;
    CHECK(connect_to(&source, &proxied));
    printf("%s\"proxy\":", separator);
    CHECK(run_program(&source, &proxied, plan, statements));
  }
  printf("}}\n");

done:
  type_bridge_plan_builder_free(&plan);
  disconnect(&proxied);
  disconnect(&direct);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  if (runtime != NULL) (void)type_bridge_runtime_close(&runtime, &diagnostics);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  if (package_diagnostics != NULL) (void)type_bridge_execution_diagnostics_close(&package_diagnostics);
  if (package != NULL) (void)type_bridge_schema_package_close(&package);
  fflush(stdout);
  return status == TYPE_BRIDGE_STATUS_OK ? 0 : 1;
}
