/*
 * The major TypeBridge pipelines through the C SDK, against a live TypeDB.
 *
 *   pipelines --out FILE --workspace DIR [--iterations N] [--warmup N]
 *       [--pipeline NAME]...
 *   pipelines --binding --out FILE [--iterations N] [--warmup N]
 *
 * `--binding` times the offline ops of perf/harness/binding.py with no
 * TypeDB and writes a `type-bridge-perf-binding/v1` report.
 *
 * The same data pipelines, seeds and statements as the Rust driver
 * (type-bridge-core/crates/perf/src/bin/pipelines.rs), written as the
 * `type-bridge-perf-pipelines/v1` report. `migration_apply` is a CLI
 * operation with no C SDK entry, so only the Rust report has it.
 *
 * Statements are the generated step functions of <tb_perf/models.h>, the C
 * package `python -m perf.drivers.workspace create` generates into
 * DIR/workspace/generated/c, fired with type_bridge_database_read/write.
 * `staged_mixed` still builds legacy plans with the ABI 1.7 plan builder
 * (see LEGACY_PIPELINE). Stage times come from `tb_perf_stages_json`, which only a
 * `type-bridge-c` built with `--features perf-stages` exports; it is no part
 * of the C ABI, so it is declared here and in no header. Build:
 *
 *   cargo build --release -p type-bridge-c --features perf-stages
 *   cc -std=c17 -O2 -Wall -Wextra -Werror -I DIR/workspace/generated/c/include \
 *     -I type-bridge-core/crates/c/include perf/drivers/c/pipelines.c \
 *     DIR/workspace/generated/c/src/models.c -L type-bridge-core/target/release \
 *     -ltype_bridge_c -Wl,-rpath,type-bridge-core/target/release -o pipelines
 *
 * `--workspace` is that workspace's DIR/workspace: this driver runs its
 * `apply` and `drop` commands through TB_PERF_SETUP, a JSON array of strings
 * naming a command line that takes `apply|drop DATABASE`. TypeDB comes from
 * TYPEDB_ADDRESS, TYPEDB_HTTP_PORT, TYPEDB_USERNAME and TYPEDB_PASSWORD.
 */
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include <typebridge/type_bridge.h>
#include <tb_perf/models.h>
/* The legacy plan builder of the runtime, for staged_mixed only. It is
 * included after the package header, so the package keeps its step
 * functions and no legacy ones. */
#include <typebridge/type_bridge_legacy.h>

/* The private recorder of a `perf-stages` build; see the header comment. */
size_t tb_perf_stages_json(char *buffer, size_t capacity);

#define SEEDED_ITEMS 1000
#define FILTER_STOCK 900
#define BATCH_ROWS 1000
#define MIXED_BATCH_ROWS 50
#define DOCTORS 10

#define MAX_PLANS 3u
#define MAX_ARGS 32u

typedef struct pipeline_spec {
  const char *name;
  unsigned operations;
} pipeline_spec_t;

static const pipeline_spec_t PIPELINES[] = {
    {"insert_one", 1},
    {"fetch_by_key", 1},
    {"fetch_filtered", 1},
    {"update", 1},
    {"delete", 1},
    {"batch_given_rows_1k", BATCH_ROWS},
    {"staged_mixed", 1},
};
#define PIPELINE_COUNT (sizeof(PIPELINES) / sizeof(PIPELINES[0]))
/* Its orders statement inserts given rows with role players, which have no
 * step spelling yet, and its three statements share one transaction, so it
 * stays on legacy plans until they have one. */
#define LEGACY_PIPELINE "staged_mixed"

#define CHECK(call)                                                            \
  do {                                                                         \
    if ((status = (call)) != TYPE_BRIDGE_STATUS_OK) {                          \
      fprintf(stderr, "%s:%d: status %d\n", __func__, __LINE__, (int)status);  \
      goto done;                                                               \
    }                                                                          \
  } while (0)

static void fail(const char *message) {
  fprintf(stderr, "error: %s\n", message);
  exit(1);
}

static type_bridge_byte_view_t view(const char *text) {
  type_bridge_byte_view_t value;
  value.data = (const uint8_t *)text;
  value.length = text == NULL ? 0u : strlen(text);
  return value;
}

/* ---------------------------------------------------------------- tokens */

/* The package's types, fields and roles, registered once per builder. */
typedef struct identities {
  uint32_t item, account, doctor, purchase;
  uint32_t item_id, stock, price, account_id, balance, name, on_call, order_id;
  uint32_t buyer, bought;
} identities_t;

static type_bridge_status_t identify(type_bridge_plan_builder_t *plan, identities_t *id) {
  type_bridge_status_t status;
  CHECK(type_bridge_plan_builder_type(plan, TYPE_BRIDGE_PLAN_THING_ENTITY, view("item"), &id->item));
  CHECK(type_bridge_plan_builder_type(plan, TYPE_BRIDGE_PLAN_THING_ENTITY, view("account"),
                                      &id->account));
  CHECK(type_bridge_plan_builder_type(plan, TYPE_BRIDGE_PLAN_THING_ENTITY, view("doctor"),
                                      &id->doctor));
  CHECK(type_bridge_plan_builder_type(plan, TYPE_BRIDGE_PLAN_THING_RELATION, view("purchase"),
                                      &id->purchase));
  CHECK(type_bridge_plan_builder_owns(plan, id->item, view("item-id"), &id->item_id));
  CHECK(type_bridge_plan_builder_owns(plan, id->item, view("stock"), &id->stock));
  CHECK(type_bridge_plan_builder_owns(plan, id->item, view("price"), &id->price));
  CHECK(type_bridge_plan_builder_owns(plan, id->account, view("account-id"), &id->account_id));
  CHECK(type_bridge_plan_builder_owns(plan, id->account, view("balance"), &id->balance));
  CHECK(type_bridge_plan_builder_owns(plan, id->doctor, view("name"), &id->name));
  CHECK(type_bridge_plan_builder_owns(plan, id->doctor, view("on-call"), &id->on_call));
  CHECK(type_bridge_plan_builder_owns(plan, id->purchase, view("order-id"), &id->order_id));
  CHECK(type_bridge_plan_builder_role(plan, id->purchase, view("buyer"), &id->buyer));
  CHECK(type_bridge_plan_builder_role(plan, id->purchase, view("item"), &id->bought));
done:
  return status;
}

static type_bridge_status_t input(type_bridge_plan_builder_t *plan, const char *name,
                                  type_bridge_projected_value_kind_t kind, uint32_t *out) {
  return type_bridge_plan_builder_input(plan, view(name), kind, 0u, out);
}

static type_bridge_status_t compare(type_bridge_plan_builder_t *plan, uint32_t binding,
                                    uint32_t op, uint32_t kind,
                                    uint32_t operand) {
  return type_bridge_plan_builder_compare(plan, TYPE_BRIDGE_PLAN_OPERAND_BINDING, binding, op,
                                          kind, operand);
}

/* `thing.field == literal`, binding the field. */
static type_bridge_status_t key_is(type_bridge_plan_builder_t *plan, uint32_t thing,
                                   uint32_t field, const char *key) {
  type_bridge_status_t status;
  uint32_t binding, value;
  CHECK(type_bridge_plan_builder_field(plan, thing, field, &binding));
  CHECK(type_bridge_plan_builder_value_string(plan, view(key), &value));
  CHECK(compare(plan, binding, TYPE_BRIDGE_PLAN_COMPARE_EQUAL, TYPE_BRIDGE_PLAN_OPERAND_VALUE,
                value));
done:
  return status;
}

static type_bridge_status_t string_row(type_bridge_plan_builder_t *plan, const char *text) {
  type_bridge_status_t status;
  uint32_t value;
  CHECK(type_bridge_plan_builder_value_string(plan, view(text), &value));
  CHECK(type_bridge_plan_builder_row(plan, &value, 1u));
done:
  return status;
}

static type_bridge_status_t set_long(type_bridge_plan_builder_t *plan, uint32_t thing,
                                     uint32_t field, int64_t literal) {
  type_bridge_status_t status;
  uint32_t value;
  CHECK(type_bridge_plan_builder_value_integer_64(plan, literal, &value));
  CHECK(type_bridge_plan_builder_thing_field(plan, thing, field, TYPE_BRIDGE_PLAN_OPERAND_VALUE,
                                             value));
done:
  return status;
}

static type_bridge_status_t set_string(type_bridge_plan_builder_t *plan, uint32_t thing,
                                       uint32_t field, const char *literal) {
  type_bridge_status_t status;
  uint32_t value;
  CHECK(type_bridge_plan_builder_value_string(plan, view(literal), &value));
  CHECK(type_bridge_plan_builder_thing_field(plan, thing, field, TYPE_BRIDGE_PLAN_OPERAND_VALUE,
                                             value));
done:
  return status;
}

/* ----------------------------------------------------------------- plans */

/* What one plan builds: the builder, its parameters, and its rows. */
typedef struct plan_args {
  const char *prefix;
  const char *key;
  unsigned from, to;
} plan_args_t;

typedef type_bridge_status_t (*plan_fn)(type_bridge_plan_builder_t *, const identities_t *,
                                        const plan_args_t *);

static type_bridge_status_t owners(type_bridge_plan_builder_t *plan, const identities_t *id,
                                   const plan_args_t *args) {
  type_bridge_status_t status;
  uint32_t item, account;
  (void)args;
  CHECK(type_bridge_plan_builder_insert(plan, id->item, &item));
  CHECK(set_string(plan, item, id->item_id, "I1"));
  CHECK(set_long(plan, item, id->stock, 1000000));
  CHECK(set_long(plan, item, id->price, 1));
  CHECK(type_bridge_plan_builder_insert(plan, id->account, &account));
  CHECK(set_string(plan, account, id->account_id, "A1"));
  CHECK(set_long(plan, account, id->balance, 1000000000));
done:
  return status;
}

static type_bridge_status_t doctors(type_bridge_plan_builder_t *plan, const identities_t *id,
                                    const plan_args_t *args) {
  type_bridge_status_t status;
  uint32_t name, doctor, yes;
  unsigned number;
  char text[16];
  (void)args;
  CHECK(input(plan, "name", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &name));
  CHECK(type_bridge_plan_builder_insert(plan, id->doctor, &doctor));
  CHECK(type_bridge_plan_builder_thing_field(plan, doctor, id->name,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, name));
  CHECK(type_bridge_plan_builder_value_boolean(plan, 1u, &yes));
  CHECK(type_bridge_plan_builder_thing_field(plan, doctor, id->on_call,
                                             TYPE_BRIDGE_PLAN_OPERAND_VALUE, yes));
  for (number = 0u; number < DOCTORS; ++number) {
    snprintf(text, sizeof(text), "D%u", number);
    CHECK(string_row(plan, text));
  }
done:
  return status;
}

/* The one-query purchase: take one item and its price, record the order. */
static type_bridge_status_t purchase(type_bridge_plan_builder_t *plan, const identities_t *id,
                                     const plan_args_t *args) {
  type_bridge_status_t status;
  uint32_t item, buyer, order_id, stock, price, balance, zero, one;
  uint32_t stock_expr, balance_expr, next_stock, next_balance, order;
  CHECK(type_bridge_plan_builder_exact(plan, id->item, &item));
  CHECK(type_bridge_plan_builder_exact(plan, id->account, &buyer));
  CHECK(input(plan, "order_id", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &order_id));
  CHECK(type_bridge_plan_builder_field(plan, item, id->stock, &stock));
  CHECK(type_bridge_plan_builder_field(plan, item, id->price, &price));
  CHECK(type_bridge_plan_builder_field(plan, buyer, id->balance, &balance));
  CHECK(key_is(plan, item, id->item_id, "I1"));
  CHECK(key_is(plan, buyer, id->account_id, "A1"));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 0, &zero));
  CHECK(compare(plan, stock, TYPE_BRIDGE_PLAN_COMPARE_GREATER, TYPE_BRIDGE_PLAN_OPERAND_VALUE,
                zero));
  CHECK(compare(plan, balance, TYPE_BRIDGE_PLAN_COMPARE_GE,
                TYPE_BRIDGE_PLAN_OPERAND_BINDING, price));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 1, &one));
  CHECK(type_bridge_plan_builder_expr_arith(plan, TYPE_BRIDGE_PLAN_ARITH_SUB,
                                            TYPE_BRIDGE_PLAN_OPERAND_BINDING, stock,
                                            TYPE_BRIDGE_PLAN_OPERAND_VALUE, one, &stock_expr));
  CHECK(type_bridge_plan_builder_let(plan, view("next_stock"), TYPE_BRIDGE_PLAN_OPERAND_EXPR,
                                     stock_expr, &next_stock));
  CHECK(type_bridge_plan_builder_update(plan, item, id->stock, TYPE_BRIDGE_PLAN_OPERAND_BINDING,
                                        next_stock));
  CHECK(type_bridge_plan_builder_expr_arith(plan, TYPE_BRIDGE_PLAN_ARITH_SUB,
                                            TYPE_BRIDGE_PLAN_OPERAND_BINDING, balance,
                                            TYPE_BRIDGE_PLAN_OPERAND_BINDING, price,
                                            &balance_expr));
  CHECK(type_bridge_plan_builder_let(plan, view("next_balance"), TYPE_BRIDGE_PLAN_OPERAND_EXPR,
                                     balance_expr, &next_balance));
  CHECK(type_bridge_plan_builder_update(plan, buyer, id->balance,
                                        TYPE_BRIDGE_PLAN_OPERAND_BINDING, next_balance));
  CHECK(type_bridge_plan_builder_insert(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_thing_field(plan, order, id->order_id,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, order_id));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->buyer, buyer));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->bought, item));
  CHECK(string_row(plan, args->key));
done:
  return status;
}

/* Rewrite every doctor's on-call value with itself, taking its lock. */
static type_bridge_status_t touch(type_bridge_plan_builder_t *plan, const identities_t *id,
                                  const plan_args_t *args) {
  type_bridge_status_t status;
  uint32_t doctor, on_call;
  (void)args;
  CHECK(type_bridge_plan_builder_exact(plan, id->doctor, &doctor));
  CHECK(type_bridge_plan_builder_field(plan, doctor, id->on_call, &on_call));
  CHECK(type_bridge_plan_builder_update(plan, doctor, id->on_call,
                                        TYPE_BRIDGE_PLAN_OPERAND_BINDING, on_call));
done:
  return status;
}

/* `to` orders of the item by the account, one given row each. */
static type_bridge_status_t orders(type_bridge_plan_builder_t *plan, const identities_t *id,
                                   const plan_args_t *args) {
  type_bridge_status_t status;
  uint32_t item, buyer, order_id, order;
  unsigned number;
  char text[64];
  CHECK(type_bridge_plan_builder_exact(plan, id->item, &item));
  CHECK(type_bridge_plan_builder_exact(plan, id->account, &buyer));
  CHECK(input(plan, "order_id", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &order_id));
  CHECK(key_is(plan, item, id->item_id, "I1"));
  CHECK(key_is(plan, buyer, id->account_id, "A1"));
  CHECK(type_bridge_plan_builder_insert(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_thing_field(plan, order, id->order_id,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, order_id));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->buyer, buyer));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->bought, item));
  for (number = 0u; number < args->to; ++number) {
    snprintf(text, sizeof(text), "%s%u", args->prefix, number);
    CHECK(string_row(plan, text));
  }
done:
  return status;
}

static type_bridge_status_t build(const type_bridge_schema_package_t *package, plan_fn builder,
                                  const plan_args_t *args, type_bridge_plan_t **out) {
  type_bridge_status_t status;
  type_bridge_plan_builder_t *plan = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  identities_t id;
  CHECK(type_bridge_plan_builder_new(&plan));
  CHECK(identify(plan, &id));
  CHECK(builder(plan, &id, args));
  CHECK(type_bridge_plan_builder_build(plan, package, out, &diagnostics));
done:
  type_bridge_plan_builder_free(&plan);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

/* ------------------------------------------------------------ statements */

/* One step statement on plan `p`; `args` as for the legacy plans. */
typedef type_bridge_status_t (*step_fn)(type_bridge_plan_builder_t *, const plan_args_t *,
                                        tb_step_t *);

/* Item `new-{from}` with stock `from`. */
static type_bridge_status_t insert_one(type_bridge_plan_builder_t *p, const plan_args_t *args,
                                       tb_step_t *step) {
  char text[64];
  tb_perf_item_values_t values;
  snprintf(text, sizeof(text), "new-%u", args->from);
  memset(&values, 0, sizeof(values));
  values.item_id = text;
  values.stock = (int64_t)args->from;
  values.has_stock = true;
  values.price = 5;
  values.has_price = true;
  return tb_perf_item_insert(p, &values, step, NULL);
}

/* Items `{prefix}{n}` with stock `n` for n in [from, to): one statement
 * over given rows, answering the inserted items. */
static type_bridge_status_t insert_rows(type_bridge_plan_builder_t *p, const plan_args_t *args,
                                        tb_step_t *step) {
  type_bridge_status_t status;
  size_t count = args->to - args->from, index;
  tb_perf_item_values_t *rows = calloc(count == 0u ? 1u : count, sizeof(*rows));
  char(*keys)[64] = calloc(count == 0u ? 1u : count, sizeof(*keys));
  if (rows == NULL || keys == NULL) fail("out of memory");
  for (index = 0u; index < count; ++index) {
    unsigned number = args->from + (unsigned)index;
    snprintf(keys[index], sizeof(keys[index]), "%s%u", args->prefix, number);
    rows[index].item_id = keys[index];
    rows[index].stock = (int64_t)number;
    rows[index].has_stock = true;
    rows[index].price = 5;
    rows[index].has_price = true;
  }
  status = tb_perf_item_insert_many(p, rows, count, step);
  free(keys);
  free(rows);
  return status;
}

/* The item whose id is `key`. */
static type_bridge_status_t keyed(type_bridge_plan_builder_t *p, const char *key,
                                  tb_perf_item_handle_t *item) {
  type_bridge_status_t status;
  CHECK(tb_perf_item_all(p, item));
  CHECK(tb_perf_item_where(p, item,
                           tb_string_eq(tb_perf_item_plan_item_id(p, *item), tb_string(view(key)))));
done:
  return status;
}

static type_bridge_status_t fetch_key(type_bridge_plan_builder_t *p, const plan_args_t *args,
                                      tb_step_t *step) {
  type_bridge_status_t status;
  const uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE, TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE};
  uint32_t columns[2];
  tb_perf_item_handle_t item;
  CHECK(keyed(p, args->key, &item));
  CHECK(type_bridge_plan_integer_64_step_value(p, tb_perf_item_plan_stock(p, item), &columns[0]));
  CHECK(type_bridge_plan_integer_64_step_value(p, tb_perf_item_plan_price(p, item), &columns[1]));
  CHECK(type_bridge_plan_step_select(p, kinds, columns, 2u, step));
done:
  return status;
}

static type_bridge_status_t fetch_stocked(type_bridge_plan_builder_t *p, const plan_args_t *args,
                                          tb_step_t *step) {
  type_bridge_status_t status;
  const uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE, TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE};
  uint32_t columns[2];
  tb_perf_item_handle_t item;
  (void)args;
  CHECK(tb_perf_item_all(p, &item));
  CHECK(tb_perf_item_where(
      p, &item, tb_integer_64_ge(tb_perf_item_plan_stock(p, item), tb_integer_64(FILTER_STOCK))));
  CHECK(type_bridge_plan_string_step_value(p, tb_perf_item_plan_item_id(p, item), &columns[0]));
  CHECK(type_bridge_plan_integer_64_step_value(p, tb_perf_item_plan_stock(p, item), &columns[1]));
  CHECK(type_bridge_plan_step_select(p, kinds, columns, 2u, step));
done:
  return status;
}

static type_bridge_status_t restock_key(type_bridge_plan_builder_t *p, const plan_args_t *args,
                                        tb_step_t *step) {
  type_bridge_status_t status;
  tb_perf_item_handle_t item;
  tb_perf_item_set_t values;
  CHECK(keyed(p, args->key, &item));
  memset(&values, 0, sizeof(values));
  values.stock = tb_integer_64_add(tb_perf_item_plan_stock(p, item), tb_integer_64(1));
  CHECK(tb_perf_item_set(p, item, &values, step));
done:
  return status;
}

static type_bridge_status_t delete_key(type_bridge_plan_builder_t *p, const plan_args_t *args,
                                       tb_step_t *step) {
  type_bridge_status_t status;
  tb_perf_item_handle_t item;
  CHECK(keyed(p, args->key, &item));
  CHECK(tb_perf_item_delete(p, item, step));
done:
  return status;
}

/* The one-statement purchase of I1 by A1, the binding ops' purchase: the
 * buyer who can pay, take one, charge the price, record the purchase. */
static type_bridge_status_t buy(type_bridge_plan_builder_t *p, const char *order,
                                tb_step_t steps[4]) {
  type_bridge_status_t status;
  tb_perf_item_handle_t item;
  tb_perf_account_handle_t buyer;
  tb_perf_item_set_t take;
  tb_perf_account_set_t pay;
  tb_perf_purchase_values_t values;
  tb_perf_purchase_handle_t created;
  CHECK(tb_perf_item_get(p, "I1", &item));
  CHECK(tb_perf_item_where(
      p, &item, tb_integer_64_gt(tb_perf_item_plan_stock(p, item), tb_integer_64(0))));
  CHECK(tb_perf_account_get(p, "A1", &buyer));
  CHECK(tb_perf_account_where(p, &buyer,
                              tb_integer_64_ge(tb_perf_account_plan_balance(p, buyer),
                                               tb_perf_item_plan_price(p, item))));
  CHECK(tb_perf_account_rows(p, buyer, &steps[0]));
  memset(&take, 0, sizeof(take));
  take.stock = tb_integer_64_sub(tb_perf_item_plan_stock(p, item), tb_integer_64(1));
  CHECK(tb_perf_item_set(p, item, &take, &steps[1]));
  memset(&pay, 0, sizeof(pay));
  pay.balance = tb_integer_64_sub(tb_perf_account_plan_balance(p, buyer),
                                  tb_perf_item_plan_price(p, item));
  CHECK(tb_perf_account_set(p, buyer, &pay, &steps[2]));
  memset(&values, 0, sizeof(values));
  values.order_id = order;
  values.has_order_id = true;
  values.buyer = buyer;
  values.item = item;
  CHECK(tb_perf_purchase_insert(p, &values, &steps[3], &created));
done:
  return status;
}

/* ------------------------------------------------------------ iterations */

typedef struct context {
  const type_bridge_schema_package_t *package;
  const type_bridge_database_t *database;
  /* The pipeline's step plan: every statement is built on it, as the
   * legacy plans were built against the one package. */
  type_bridge_plan_builder_t *plan;
} context_t;

typedef struct staged {
  plan_fn builder;
  plan_args_t args;
  unsigned rows; /* the expected answer; 0 skips the check (seeding) */
} staged_t;

/* Build `plans`, stage them in one transaction, commit, check the answers. */
static type_bridge_status_t commit(const context_t *context, uint32_t kind, const staged_t *plans,
                                   size_t count) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_plan_t *built[MAX_PLANS] = {NULL, NULL, NULL};
  type_bridge_pending_t *pending[MAX_PLANS] = {NULL, NULL, NULL};
  size_t index;
  for (index = 0u; index < count; ++index)
    CHECK(build(context->package, plans[index].builder, &plans[index].args, &built[index]));
  CHECK(type_bridge_database_transaction(context->database, kind, &transaction, &diagnostics));
  for (index = 0u; index < count; ++index)
    CHECK(type_bridge_staged_transaction_stage(transaction, built[index], &pending[index],
                                               &diagnostics));
  CHECK(type_bridge_staged_transaction_commit(transaction, &diagnostics));
  for (index = 0u; index < count; ++index) {
    type_bridge_plan_answer_kind_t answer = TYPE_BRIDGE_PLAN_ANSWER_ROWS;
    uint64_t value = 0u;
    CHECK(type_bridge_pending_answer(pending[index], &answer, &value));
    if (plans[index].rows == 0u) continue;
    if ((answer != TYPE_BRIDGE_PLAN_ANSWER_ROWS && answer != TYPE_BRIDGE_PLAN_ANSWER_MATCHED &&
         answer != TYPE_BRIDGE_PLAN_ANSWER_COUNT) ||
        value != plans[index].rows) {
      fprintf(stderr, "unexpected answer kind %d value %llu, expected %u rows\n", (int)answer,
              (unsigned long long)value, plans[index].rows);
      status = TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
      goto done;
    }
  }
done:
  /* ABI 1.7: commit keeps the handle; close releases it. */
  type_bridge_staged_transaction_close(&transaction);
  for (index = 0u; index < MAX_PLANS; ++index) {
    type_bridge_pending_free(&pending[index]);
    type_bridge_plan_free(&built[index]);
  }
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

/* Build one step statement on the pipeline's plan, fire it on its own
 * transaction, and check it answers `rows` (a COUNT answers one integer
 * cell); 0 skips the check (seeding). */
static type_bridge_status_t fire(const context_t *context, int write, step_fn build,
                                 const plan_args_t *args, uint32_t shape, unsigned rows) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_plan_builder_t *plan = context->plan;
  type_bridge_rows_result_t *answer = NULL;
  tb_step_t step;
  size_t actual = 0u;
  CHECK(build(plan, args, &step));
  CHECK(write ? type_bridge_database_write(context->database, plan, &step, 1u, shape, &answer,
                                           &diagnostics)
              : type_bridge_database_read(context->database, plan, &step, 1u, shape, &answer,
                                          &diagnostics));
  if (shape == TYPE_BRIDGE_PLAN_STEP_COUNT) {
    int64_t count = 0;
    CHECK(type_bridge_rows_result_integer_64(answer, 0u, 0u, &count, &diagnostics));
    actual = (size_t)count;
  } else {
    CHECK(type_bridge_rows_result_count(answer, &actual, &diagnostics));
  }
  if (rows != 0u && actual != rows) {
    fprintf(stderr, "%zu rows, expected %u\n", actual, rows);
    status = TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
  }
done:
  type_bridge_rows_result_free(&answer);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

static type_bridge_status_t seed(const char *name, const context_t *context, unsigned iterations) {
  const uint32_t rows = TYPE_BRIDGE_PLAN_STEP_ROWS;
  if (!strcmp(name, "fetch_by_key") || !strcmp(name, "fetch_filtered") || !strcmp(name, "update")) {
    plan_args_t args = {"item-", NULL, 0u, SEEDED_ITEMS};
    return fire(context, 1, insert_rows, &args, rows, 0u);
  }
  if (!strcmp(name, "delete")) {
    plan_args_t args = {"doomed-", NULL, 0u, iterations};
    return fire(context, 1, insert_rows, &args, rows, 0u);
  }
  if (!strcmp(name, LEGACY_PIPELINE)) {
    staged_t plans[] = {{owners, {NULL, NULL, 0u, 0u}, 0u}, {doctors, {NULL, NULL, 0u, 0u}, 0u}};
    return commit(context, TYPE_BRIDGE_TRANSACTION_WRITE, plans, 2u);
  }
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t iteration(const char *name, const context_t *context,
                                      unsigned number) {
  const uint32_t rows = TYPE_BRIDGE_PLAN_STEP_ROWS, count = TYPE_BRIDGE_PLAN_STEP_COUNT;
  char key[64], prefix[64];
  snprintf(key, sizeof(key), "item-%u", number % SEEDED_ITEMS);
  if (!strcmp(name, "insert_one")) {
    plan_args_t args = {NULL, NULL, number, number + 1u};
    return fire(context, 1, insert_one, &args, count, 1u);
  }
  if (!strcmp(name, "fetch_by_key")) {
    plan_args_t args = {NULL, key, 0u, 0u};
    return fire(context, 0, fetch_key, &args, rows, 1u);
  }
  if (!strcmp(name, "fetch_filtered")) {
    plan_args_t args = {NULL, NULL, 0u, 0u};
    return fire(context, 0, fetch_stocked, &args, rows, SEEDED_ITEMS - FILTER_STOCK);
  }
  if (!strcmp(name, "update")) {
    plan_args_t args = {NULL, key, 0u, 0u};
    return fire(context, 1, restock_key, &args, count, 1u);
  }
  if (!strcmp(name, "delete")) {
    snprintf(key, sizeof(key), "doomed-%u", number);
    plan_args_t args = {NULL, key, 0u, 0u};
    return fire(context, 1, delete_key, &args, count, 1u);
  }
  if (!strcmp(name, "batch_given_rows_1k")) {
    snprintf(prefix, sizeof(prefix), "batch-%u-", number);
    plan_args_t args = {prefix, NULL, 0u, BATCH_ROWS};
    return fire(context, 1, insert_rows, &args, rows, BATCH_ROWS);
  }
  if (!strcmp(name, LEGACY_PIPELINE)) {
    snprintf(key, sizeof(key), "O%u", number);
    snprintf(prefix, sizeof(prefix), "B%u-", number);
    staged_t plans[] = {{purchase, {NULL, key, 0u, 0u}, 1u},
                        {touch, {NULL, NULL, 0u, 0u}, DOCTORS},
                        {orders, {prefix, NULL, 0u, MIXED_BATCH_ROWS}, MIXED_BATCH_ROWS}};
    return commit(context, TYPE_BRIDGE_TRANSACTION_WRITE, plans, 3u);
  }
  fprintf(stderr, "%s is not a data pipeline\n", name);
  return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
}

/* ---------------------------------------------------------------- driver */

typedef struct config {
  const char *out, *workspace;
  unsigned iterations, warmup;
  const char *only[PIPELINE_COUNT];
  size_t only_count;
  int binding;
} config_t;

static unsigned count_of(const char *text) {
  char *end = NULL;
  unsigned long value;
  errno = 0;
  value = strtoul(text, &end, 10);
  if (errno != 0 || end == text || *end != '\0' || value < 1ul || value > 1000000ul)
    fail("counts must be positive integers");
  return (unsigned)value;
}

static int known(const char *name) {
  size_t index;
  for (index = 0u; index < PIPELINE_COUNT; ++index)
    if (!strcmp(PIPELINES[index].name, name)) return 1;
  return 0;
}

static config_t parse(int argc, char **argv) {
  config_t config;
  int index;
  memset(&config, 0, sizeof(config));
  config.iterations = 30u;
  config.warmup = 5u;
  for (index = 1; index < argc; index += 2) {
    const char *flag = argv[index], *value = index + 1 < argc ? argv[index + 1] : NULL;
    if (!strcmp(flag, "--binding")) {
      config.binding = 1;
      index -= 1;
      continue;
    }
    if (value == NULL) fail("every flag takes a value");
    if (!strcmp(flag, "--out")) config.out = value;
    else if (!strcmp(flag, "--workspace")) config.workspace = value;
    else if (!strcmp(flag, "--iterations")) config.iterations = count_of(value);
    else if (!strcmp(flag, "--warmup")) config.warmup = count_of(value);
    else if (!strcmp(flag, "--pipeline")) {
      if (!known(value)) fail("unknown pipeline");
      if (config.only_count < PIPELINE_COUNT) config.only[config.only_count++] = value;
    } else fail("unknown argument");
  }
  if (config.binding) {
    if (config.out == NULL) fail("--out FILE is required");
    return config;
  }
  if (config.out == NULL || config.workspace == NULL)
    fail("--out FILE and --workspace DIR are required");
  if (getenv("TYPEDB_USERNAME") == NULL || getenv("TYPEDB_PASSWORD") == NULL ||
      getenv("TB_PERF_SETUP") == NULL)
    fail("set TYPEDB_USERNAME, TYPEDB_PASSWORD and TB_PERF_SETUP");
  return config;
}

/* Parse TB_PERF_SETUP, a JSON array of strings, into `argv` (NULL-ended). */
static size_t setup_command(char *text, char **argv) {
  size_t count = 0u;
  char *cursor = text, *write;
  while (*cursor == ' ') ++cursor;
  if (*cursor++ != '[') fail("TB_PERF_SETUP is not a JSON array of strings");
  for (;;) {
    while (*cursor == ' ' || *cursor == ',') ++cursor;
    if (*cursor == ']') break;
    if (*cursor++ != '"' || count + 3u >= MAX_ARGS) fail("TB_PERF_SETUP is not a JSON array of strings");
    argv[count++] = write = cursor;
    while (*cursor != '"') {
      if (*cursor == '\0') fail("TB_PERF_SETUP is not a JSON array of strings");
      if (*cursor == '\\') {
        ++cursor;
        if (*cursor != '"' && *cursor != '\\' && *cursor != '/')
          fail("TB_PERF_SETUP uses an unsupported escape");
      }
      *write++ = *cursor++;
    }
    ++cursor;
    *write = '\0';
  }
  if (count == 0u) fail("TB_PERF_SETUP is empty");
  return count;
}

/* Run the harness's workspace setup command: `apply|drop DATABASE`. */
static void setup(const char *action, const char *database) {
  char *text = strdup(getenv("TB_PERF_SETUP"));
  char *argv[MAX_ARGS];
  size_t count;
  pid_t child;
  int wstatus = 0;
  if (text == NULL) fail("out of memory");
  count = setup_command(text, argv);
  argv[count] = (char *)action;
  argv[count + 1u] = (char *)database;
  argv[count + 2u] = NULL;
  fflush(NULL);
  child = fork();
  if (child < 0) fail("fork failed");
  if (child == 0) {
    int null = open("/dev/null", O_RDWR);
    if (null >= 0) {
      dup2(null, STDIN_FILENO);
      dup2(null, STDOUT_FILENO);
    }
    execvp(argv[0], argv);
    _exit(127);
  }
  if (waitpid(child, &wstatus, 0) < 0 || !WIFEXITED(wstatus) || WEXITSTATUS(wstatus) != 0) {
    fprintf(stderr, "error: setup %s %s failed\n", action, database);
    exit(1);
  }
  free(text);
}

static uint32_t http_port(void) {
  const char *text = getenv("TYPEDB_HTTP_PORT");
  char *end = NULL;
  unsigned long value;
  if (text == NULL || text[0] == '\0') return 8000u;
  errno = 0;
  value = strtoul(text, &end, 10);
  if (errno != 0 || end == text || *end != '\0' || value == 0ul || value > 65535ul)
    fail("TYPEDB_HTTP_PORT is not a port");
  return (uint32_t)value;
}

static uint64_t now_ns(void) {
  struct timespec at;
  clock_gettime(CLOCK_MONOTONIC, &at);
  return (uint64_t)at.tv_sec * 1000000000u + (uint64_t)at.tv_nsec;
}

/* The stages since the last call as a JSON object, freshly allocated. */
static char *take_stages(void) {
  size_t capacity = 256u;
  for (;;) {
    char *buffer = malloc(capacity);
    size_t length;
    if (buffer == NULL) fail("out of memory");
    length = tb_perf_stages_json(buffer, capacity);
    if (length == SIZE_MAX) fail("another tracing subscriber prevents the stage recorder");
    if (length < capacity) return buffer;
    free(buffer);
    capacity = length + 1u;
  }
}

typedef struct sample {
  uint64_t total_ns;
  char *stages;
} sample_t;

static sample_t *run_pipeline(const char *name, const config_t *config,
                              const type_bridge_runtime_t *runtime,
                              const type_bridge_schema_package_t *package) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_database_t *database = NULL;
  type_bridge_database_config_t db_config;
  unsigned total = config->warmup + config->iterations, number;
  sample_t *samples = calloc(config->iterations, sizeof(sample_t));
  char database_name[128];
  context_t context = {NULL, NULL, NULL};
  if (samples == NULL) fail("out of memory");
  snprintf(database_name, sizeof(database_name), "tb_perf_c_%ld_%s", (long)getpid(), name);
  setup("apply", database_name);
  memset(&db_config, 0, sizeof(db_config));
  db_config.struct_size = sizeof(db_config);
  db_config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  db_config.address = view(getenv("TYPEDB_ADDRESS") ? getenv("TYPEDB_ADDRESS") : "localhost:1729");
  db_config.database = view(database_name);
  db_config.username = view(getenv("TYPEDB_USERNAME"));
  db_config.password = view(getenv("TYPEDB_PASSWORD"));
  db_config.http_port = http_port();
  db_config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  CHECK(type_bridge_database_open(runtime, package, &db_config, NULL, &database, &diagnostics));
  context.package = package;
  context.database = database;
  CHECK(tb_perf_plan_open(NULL, &context.plan, &diagnostics));
  CHECK(seed(name, &context, total));
  for (number = 0u; number < total; ++number) {
    uint64_t started, elapsed;
    char *stages;
    free(take_stages());
    started = now_ns();
    CHECK(iteration(name, &context, number));
    elapsed = now_ns() - started;
    stages = take_stages();
    if (number >= config->warmup) {
      samples[number - config->warmup].total_ns = elapsed;
      samples[number - config->warmup].stages = stages;
    } else {
      free(stages);
    }
  }
done:
  type_bridge_plan_builder_free(&context.plan);
  (void)type_bridge_database_close(&database, &diagnostics);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  setup("drop", database_name);
  if (status != TYPE_BRIDGE_STATUS_OK) {
    fprintf(stderr, "error: pipeline %s failed\n", name);
    exit(1);
  }
  return samples;
}

/* `mkdir -p` of the directory holding `path`. */
static void make_parent(const char *path) {
  char *copy = strdup(path), *slash;
  if (copy == NULL) fail("out of memory");
  for (slash = strchr(copy + 1, '/'); slash != NULL; slash = strchr(slash + 1, '/')) {
    *slash = '\0';
    if (mkdir(copy, 0777) != 0 && errno != EEXIST) fail("cannot create the report directory");
    *slash = '/';
  }
  free(copy);
}

/* ------------------------------------------------------- binding overhead */

/* The offline `--binding` ops, in report order. None opens a database:
 * staging needs a connected one. Each takes a step statement's plan bytes,
 * which builds its plans: the purchase and the 1k-row insert from their
 * values, and the same insert's plan bytes again from its steps. All are
 * built on one plan, as each pipeline keeps one. */
static const char *const BINDING_OPS[] = {"build_purchase", "build_rows_1k", "encode_rows_1k"};
#define BINDING_OP_COUNT (sizeof(BINDING_OPS) / sizeof(BINDING_OPS[0]))

/* The plan bytes of the statement `steps`, answering its rows. */
static type_bridge_status_t plan_bytes(type_bridge_plan_builder_t *plan, const tb_step_t *steps,
                                       size_t count) {
  type_bridge_status_t status;
  type_bridge_canonical_bytes_t *bytes = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  status = type_bridge_plan_step_plan_bytes(plan, steps, count, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                            &bytes, &diagnostics);
  (void)type_bridge_canonical_bytes_close(&bytes);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

/* One op; `rows` is the 1k-row insert `encode_rows_1k` takes the plan bytes of. */
static type_bridge_status_t binding_op(size_t op, type_bridge_plan_builder_t *plan,
                                       tb_step_t rows) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  tb_step_t steps[4];
  if (op == 0u) {
    CHECK(buy(plan, "O0", steps));
    CHECK(plan_bytes(plan, steps, 4u));
  } else if (op == 1u) {
    plan_args_t args = {"batch-", NULL, 0u, BATCH_ROWS};
    CHECK(insert_rows(plan, &args, &steps[0]));
    CHECK(plan_bytes(plan, steps, 1u));
  } else {
    CHECK(plan_bytes(plan, &rows, 1u));
  }
done:
  return status;
}

static type_bridge_status_t run_binding(const config_t *config) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  type_bridge_plan_builder_t *plan = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  plan_args_t args = {"batch-", NULL, 0u, BATCH_ROWS};
  uint64_t *samples = calloc((size_t)config->iterations * BINDING_OP_COUNT, sizeof(uint64_t));
  tb_step_t rows;
  size_t op;
  unsigned number;
  FILE *out;
  if (samples == NULL) fail("out of memory");
  CHECK(tb_perf_plan_open(NULL, &plan, &diagnostics));
  CHECK(insert_rows(plan, &args, &rows));
  for (op = 0u; op < BINDING_OP_COUNT; ++op) {
    for (number = 0u; number < config->warmup + config->iterations; ++number) {
      uint64_t started = now_ns();
      CHECK(binding_op(op, plan, rows));
      if (number >= config->warmup)
        samples[op * config->iterations + number - config->warmup] = now_ns() - started;
    }
  }
  make_parent(config->out);
  out = fopen(config->out, "w");
  if (out == NULL) fail("cannot write the report");
  fprintf(out, "{\"format\":\"type-bridge-perf-binding/v1\",\"binding\":\"c\",\"warmup\":%u,"
               "\"ops\":[",
          config->warmup);
  for (op = 0u; op < BINDING_OP_COUNT; ++op) {
    fprintf(out, "%s{\"name\":\"%s\",\"samples_ns\":[", op ? "," : "", BINDING_OPS[op]);
    for (number = 0u; number < config->iterations; ++number)
      fprintf(out, "%s%llu", number ? "," : "",
              (unsigned long long)samples[op * config->iterations + number]);
    fprintf(out, "]}");
  }
  fprintf(out, "]}\n");
  if (fclose(out) != 0) fail("cannot write the report");
done:
  type_bridge_plan_builder_free(&plan);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  free(samples);
  return status;
}

int main(int argc, char **argv) {
  config_t config = parse(argc, argv);
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_execution_diagnostics_t *package_diagnostics = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_runtime_config_v1_t runtime_config = {
      sizeof(type_bridge_runtime_config_v1_t), TYPE_BRIDGE_RUNTIME_CONFIG_VERSION, 2u, 0u,
      {0u, 0u, 0u, 0u}};
  sample_t *results[PIPELINE_COUNT] = {NULL};
  FILE *out;
  size_t index, written = 0u, only;
  unsigned number;
  if (config.binding) {
    status = run_binding(&config);
    goto done;
  }
  CHECK(tb_perf_schema_package_open(&package, &package_diagnostics));
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  for (index = 0u; index < PIPELINE_COUNT; ++index) {
    int wanted = config.only_count == 0u;
    for (only = 0u; only < config.only_count; ++only)
      if (!strcmp(config.only[only], PIPELINES[index].name)) wanted = 1;
    if (!wanted) continue;
    fprintf(stderr, "pipeline %s\n", PIPELINES[index].name);
    results[index] = run_pipeline(PIPELINES[index].name, &config, runtime, package);
  }
  make_parent(config.out);
  out = fopen(config.out, "w");
  if (out == NULL) fail("cannot write the report");
  fprintf(out, "{\"format\":\"type-bridge-perf-pipelines/v1\",\"binding\":\"c\",\"warmup\":%u,"
               "\"pipelines\":[",
          config.warmup);
  for (index = 0u; index < PIPELINE_COUNT; ++index) {
    if (results[index] == NULL) continue;
    fprintf(out, "%s{\"name\":\"%s\",\"operations\":%u,\"samples\":[", written++ ? "," : "",
            PIPELINES[index].name, PIPELINES[index].operations);
    for (number = 0u; number < config.iterations; ++number) {
      /* The recorder writes its stages sorted by name. */
      fprintf(out, "%s{\"total_ns\":%llu,\"stages\":%s}", number ? "," : "",
              (unsigned long long)results[index][number].total_ns, results[index][number].stages);
      free(results[index][number].stages);
    }
    fprintf(out, "]}");
    free(results[index]);
  }
  fprintf(out, "]}\n");
  if (fclose(out) != 0) fail("cannot write the report");
done:
  (void)type_bridge_runtime_close(&runtime, &diagnostics);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  (void)type_bridge_execution_diagnostics_close(&package_diagnostics);
  type_bridge_schema_package_close(&package);
  return status == TYPE_BRIDGE_STATUS_OK ? 0 : 1;
}
