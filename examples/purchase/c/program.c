/*
 * The purchase program of the `writes` SDK conformance suite, in C17.
 *
 * Every plan is a step statement of the generated package. When a live target
 * is configured, the program runs them directly and over the proxy: seed, stage
 * the purchase, a touch and a batch of 50 orders in one transaction, commit,
 * and read the state back; then the journeys (a put, an update answering rows,
 * an insert whose players it inserts, a delete) in one transaction, and a
 * second read; last, one transaction stages a doctor, rolls it back, and
 * stages and commits another. It prints one JSON report.
 *
 * <tb_writes/models.h> is the package generated from
 * tests/contracts/sdk_conformance/writes/purchase. Built with
 * TYPE_BRIDGE_WRITES_CONSTRAINTS or TYPE_BRIDGE_WRITES_SUBTYPES defined, it is
 * the program of that suite instead, against that suite's package.
 */
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <tb_writes/models.h>

/* The most steps of one statement: the purchase's buyer, two sets and the order. */
#define MAX_STEPS 4u
#define MAX_STEP_STATEMENTS 4u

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

/* One statement: its steps, in order, on the program's plan, and what it
 * answers (TYPE_BRIDGE_PLAN_STEP_COUNT, _EXISTS or _ROWS). */
typedef struct statement {
  tb_step_t steps[MAX_STEPS];
  size_t count;
  uint32_t result;
} statement_t;

static type_bridge_status_t counted(type_bridge_status_t status, statement_t *out) {
  out->count = 1u;
  out->result = TYPE_BRIDGE_PLAN_STEP_COUNT;
  return status;
}

#if !defined(TYPE_BRIDGE_WRITES_CONSTRAINTS)
/* The accounts whose id is `account_id`. */
static type_bridge_status_t account_keyed(type_bridge_plan_builder_t *plan, const char *account_id,
                                          tb_writes_account_handle_t *out) {
  type_bridge_status_t status;
  CHECK(tb_writes_account_all(plan, out));
  CHECK(tb_writes_account_where(
      plan, out, tb_string_eq(tb_writes_account_plan_account_id(plan, *out), tb_string(view(account_id)))));
done:
  return status;
}
#endif

#if !defined(TYPE_BRIDGE_WRITES_CONSTRAINTS) && !defined(TYPE_BRIDGE_WRITES_SUBTYPES)
#define BATCH_ORDERS 50u

/* The items whose id is `item_id`. */
static type_bridge_status_t item_keyed(type_bridge_plan_builder_t *plan, const char *item_id,
                                       tb_writes_item_handle_t *out) {
  type_bridge_status_t status;
  CHECK(tb_writes_item_all(plan, out));
  CHECK(tb_writes_item_where(
      plan, out, tb_string_eq(tb_writes_item_plan_item_id(plan, *out), tb_string(view(item_id)))));
done:
  return status;
}

/* The purchases whose order id is `order_id`. */
static type_bridge_status_t order_keyed(type_bridge_plan_builder_t *plan, const char *order_id,
                                        tb_writes_purchase_handle_t *out) {
  type_bridge_status_t status;
  CHECK(tb_writes_purchase_all(plan, out));
  CHECK(tb_writes_purchase_where(
      plan, out, tb_string_eq(tb_writes_purchase_plan_order_id(plan, *out), tb_string(view(order_id)))));
done:
  return status;
}

/* The doctors on call. */
static type_bridge_status_t doctors_on_duty(type_bridge_plan_builder_t *plan,
                                            tb_writes_doctor_handle_t *out) {
  type_bridge_status_t status;
  CHECK(tb_writes_doctor_all(plan, out));
  CHECK(tb_writes_doctor_where(
      plan, out, tb_bool_eq(tb_writes_doctor_plan_on_call(plan, *out), tb_bool(1u))));
done:
  return status;
}

/* One item in stock, one funded account and one on-call doctor. */
static type_bridge_status_t seed(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  const tb_writes_item_values_t item = {.item_id = "I1", .has_item_id = true, .stock = 1,
                                        .has_stock = true, .price = 40, .has_price = true};
  const tb_writes_account_values_t account = {.account_id = "A1", .has_account_id = true,
                                              .balance = 100, .has_balance = true};
  const tb_writes_doctor_values_t doctor = {.name = "D1", .has_name = true, .on_call = true,
                                            .has_on_call = true};
  CHECK(tb_writes_item_insert(plan, &item, &out->steps[0], NULL));
  CHECK(tb_writes_account_insert(plan, &account, &out->steps[1], NULL));
  CHECK(tb_writes_doctor_insert(plan, &doctor, &out->steps[2], NULL));
  out->count = 3u;
  out->result = TYPE_BRIDGE_PLAN_STEP_COUNT;
done:
  return status;
}

/* --8<-- [start:purchase] */
/* The purchase as one statement: take one item at its price, record the order. */
static type_bridge_status_t purchase(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_item_handle_t item;
  tb_writes_account_handle_t buyer;
  CHECK(item_keyed(plan, "I1", &item));
  CHECK(tb_writes_item_where(
      plan, &item, tb_integer_64_gt(tb_writes_item_plan_stock(plan, item), tb_integer_64(0))));
  CHECK(account_keyed(plan, "A1", &buyer));
  CHECK(tb_writes_account_where(plan, &buyer,
                                tb_integer_64_ge(tb_writes_account_plan_balance(plan, buyer),
                                                 tb_writes_item_plan_price(plan, item))));
  /* The buyer is matched first, so its match holds both checks; an empty
   * match writes nothing and counts 0. */
  CHECK(tb_writes_account_rows(plan, buyer, &out->steps[0]));
  tb_writes_item_set_t take = {
      .stock = tb_integer_64_sub(tb_writes_item_plan_stock(plan, item), tb_integer_64(1))};
  CHECK(tb_writes_item_set(plan, item, &take, &out->steps[1]));
  tb_writes_account_set_t pay = {.balance = tb_integer_64_sub(
                                     tb_writes_account_plan_balance(plan, buyer),
                                     tb_writes_item_plan_price(plan, item))};
  CHECK(tb_writes_account_set(plan, buyer, &pay, &out->steps[2]));
  tb_writes_purchase_values_t order = {
      .order_id = "O1", .has_order_id = true, .buyer = buyer, .item = item};
  CHECK(tb_writes_purchase_insert(plan, &order, &out->steps[3], NULL));
  out->count = 4u;
  out->result = TYPE_BRIDGE_PLAN_STEP_COUNT;
done:
  return status;
}
/* --8<-- [end:purchase] */

/* Rewrite every doctor's on-call value with itself, taking its lock. */
static type_bridge_status_t touch(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_doctor_handle_t doctor;
  CHECK(tb_writes_doctor_all(plan, &doctor));
  tb_writes_doctor_set_t same = {.on_call = tb_writes_doctor_plan_on_call(plan, doctor)};
  status = counted(tb_writes_doctor_set(plan, doctor, &same, &out->steps[0]), out);
done:
  return status;
}

/* Fifty orders of the item by the account, in one statement. */
static type_bridge_status_t batch(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_item_handle_t item;
  tb_writes_account_handle_t buyer;
  tb_writes_purchase_values_t orders[BATCH_ORDERS];
  char order_ids[BATCH_ORDERS][4];
  CHECK(item_keyed(plan, "I1", &item));
  CHECK(account_keyed(plan, "A1", &buyer));
  for (size_t at = 0u; at < BATCH_ORDERS; ++at) {
    snprintf(order_ids[at], sizeof order_ids[at], "B%02u", (unsigned)(at + 1u));
    orders[at] = (tb_writes_purchase_values_t){
        .order_id = order_ids[at], .has_order_id = true, .buyer = buyer, .item = item};
  }
  status = counted(tb_writes_purchase_insert_many(plan, orders, BATCH_ORDERS, &out->steps[0]), out);
done:
  return status;
}

static type_bridge_status_t sold_out(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_item_handle_t item;
  CHECK(item_keyed(plan, "I1", &item));
  CHECK(tb_writes_item_where(
      plan, &item, tb_integer_64_eq(tb_writes_item_plan_stock(plan, item), tb_integer_64(0))));
  status = counted(tb_writes_item_rows(plan, item, &out->steps[0]), out);
done:
  return status;
}

static type_bridge_status_t charged(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_account_handle_t account;
  CHECK(account_keyed(plan, "A1", &account));
  CHECK(tb_writes_account_where(
      plan, &account,
      tb_integer_64_eq(tb_writes_account_plan_balance(plan, account), tb_integer_64(60))));
  status = counted(tb_writes_account_rows(plan, account, &out->steps[0]), out);
done:
  return status;
}

static type_bridge_status_t orders(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_purchase_handle_t order;
  CHECK(tb_writes_purchase_all(plan, &order));
  status = counted(tb_writes_purchase_rows(plan, order, &out->steps[0]), out);
done:
  return status;
}

static type_bridge_status_t on_call(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_doctor_handle_t doctor;
  CHECK(doctors_on_duty(plan, &doctor));
  status = counted(tb_writes_doctor_rows(plan, doctor, &out->steps[0]), out);
  out->result = TYPE_BRIDGE_PLAN_STEP_EXISTS;
done:
  return status;
}

/* Put a second doctor, off call: created, since none matches. */
static type_bridge_status_t put_doctor(type_bridge_plan_builder_t *plan, statement_t *out) {
  const tb_writes_doctor_values_t doctor = {.name = "D2", .has_name = true, .on_call = false,
                                            .has_on_call = true};
  return counted(tb_writes_doctor_put(plan, &doctor, &out->steps[0], NULL), out);
}

/* Put the second doctor on call; the write answers the doctor it updated. */
static type_bridge_status_t returns(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_doctor_handle_t doctor;
  CHECK(tb_writes_doctor_all(plan, &doctor));
  CHECK(tb_writes_doctor_where(
      plan, &doctor, tb_string_eq(tb_writes_doctor_plan_name(plan, doctor), tb_string(view("D2")))));
  tb_writes_doctor_set_t on = {.on_call = tb_bool(1u)};
  status = counted(tb_writes_doctor_set(plan, doctor, &on, &out->steps[0]), out);
  out->result = TYPE_BRIDGE_PLAN_STEP_ROWS;
done:
  return status;
}

/* A purchase whose players are the item and account this write inserts. */
static type_bridge_status_t refer(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_item_handle_t item;
  tb_writes_account_handle_t buyer;
  const tb_writes_item_values_t new_item = {.item_id = "I2", .has_item_id = true, .stock = 3,
                                            .has_stock = true, .price = 10, .has_price = true};
  const tb_writes_account_values_t new_buyer = {.account_id = "A2", .has_account_id = true,
                                                .balance = 50, .has_balance = true};
  CHECK(tb_writes_item_insert(plan, &new_item, &out->steps[0], NULL));
  CHECK(tb_writes_account_insert(plan, &new_buyer, &out->steps[1], NULL));
  /* Each binding is matched where the plan first mentions it: after the
   * inserts, so it finds the new item and account. */
  CHECK(account_keyed(plan, "A2", &buyer));
  CHECK(item_keyed(plan, "I2", &item));
  tb_writes_purchase_values_t order = {
      .order_id = "R1", .has_order_id = true, .buyer = buyer, .item = item};
  CHECK(tb_writes_purchase_insert(plan, &order, &out->steps[2], NULL));
  out->count = 3u;
  out->result = TYPE_BRIDGE_PLAN_STEP_COUNT;
done:
  return status;
}

/* Delete the first purchase. */
static type_bridge_status_t remove_order(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_purchase_handle_t order;
  CHECK(order_keyed(plan, "O1", &order));
  status = counted(tb_writes_purchase_delete(plan, order, &out->steps[0]), out);
done:
  return status;
}

/* --8<-- [start:read_back] */
/* Read the inserted purchase; the model carries both players. */
static type_bridge_status_t read_back(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_purchase_handle_t order;
  CHECK(order_keyed(plan, "R1", &order));
  status = counted(tb_writes_purchase_rows(plan, order, &out->steps[0]), out);
  out->result = TYPE_BRIDGE_PLAN_STEP_ROWS;
done:
  return status;
}
/* --8<-- [end:read_back] */

static type_bridge_status_t doctors_on_call(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_doctor_handle_t doctor;
  CHECK(doctors_on_duty(plan, &doctor));
  status = counted(tb_writes_doctor_rows(plan, doctor, &out->steps[0]), out);
done:
  return status;
}

static type_bridge_status_t referred(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_account_handle_t buyer;
  tb_writes_purchase_handle_t order;
  CHECK(account_keyed(plan, "A2", &buyer));
  CHECK(order_keyed(plan, "R1", &order));
  CHECK(tb_writes_purchase_where(plan, &order, tb_writes_purchase_links_buyer(plan, order, buyer)));
  status = counted(tb_writes_purchase_rows(plan, order, &out->steps[0]), out);
done:
  return status;
}

static type_bridge_status_t removed(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_purchase_handle_t order;
  CHECK(order_keyed(plan, "O1", &order));
  status = counted(tb_writes_purchase_rows(plan, order, &out->steps[0]), out);
  out->result = TYPE_BRIDGE_PLAN_STEP_EXISTS;
done:
  return status;
}

/* A third doctor, on call: staged, then rolled back. */
static type_bridge_status_t ghost(type_bridge_plan_builder_t *plan, statement_t *out) {
  const tb_writes_doctor_values_t doctor = {.name = "D3", .has_name = true, .on_call = true,
                                            .has_on_call = true};
  return counted(tb_writes_doctor_insert(plan, &doctor, &out->steps[0], NULL), out);
}

/* A fourth doctor, off call: staged after the rollback and committed. */
static type_bridge_status_t kept(type_bridge_plan_builder_t *plan, statement_t *out) {
  const tb_writes_doctor_values_t doctor = {.name = "D4", .has_name = true, .on_call = false,
                                            .has_on_call = true};
  return counted(tb_writes_doctor_insert(plan, &doctor, &out->steps[0], NULL), out);
}

#define STATEMENT_COUNT 18u
#define STEP_COUNT 7u
#define SUITE_READS_BACK 1
static const char *const NAMES[STATEMENT_COUNT] = {
    "seed",       "purchase", "touch", "batch",  "sold_out",        "charged",  "orders",
    "on_call",    "put_doctor", "returns", "refer", "remove", "read_back", "doctors_on_call",
    "referred",   "removed",  "ghost", "kept"};
static type_bridge_status_t (*const BUILDERS[STATEMENT_COUNT])(type_bridge_plan_builder_t *,
                                                               statement_t *) = {
    seed,       purchase, touch,   batch, sold_out,     charged,   orders,
    on_call,    put_doctor, returns, refer, remove_order, read_back, doctors_on_call,
    referred,   removed,  ghost,   kept};
#endif

#if defined(TYPE_BRIDGE_WRITES_CONSTRAINTS)
/* The doctor named D1, keyed by its name. */
static type_bridge_status_t named_doctor(type_bridge_plan_builder_t *plan, bool on_call,
                                         statement_t *out) {
  const tb_writes_doctor_values_t doctor = {.name = "D1", .on_call = on_call, .has_on_call = true};
  return counted(tb_writes_doctor_insert(plan, &doctor, &out->steps[0], NULL), out);
}

static type_bridge_status_t seed_doctor(type_bridge_plan_builder_t *plan, statement_t *out) {
  return named_doctor(plan, true, out);
}

static type_bridge_status_t duplicate_doctor(type_bridge_plan_builder_t *plan, statement_t *out) {
  return named_doctor(plan, false, out);
}

#define STATEMENT_COUNT 2u
#define STEP_COUNT 2u
static const char *const NAMES[STATEMENT_COUNT] = {"seed_doctor", "duplicate_doctor"};
static type_bridge_status_t (*const BUILDERS[STATEMENT_COUNT])(type_bridge_plan_builder_t *,
                                                               statement_t *) = {
    seed_doctor, duplicate_doctor};
#endif

#if defined(TYPE_BRIDGE_WRITES_SUBTYPES)
/* Purchases, rushes included, and their buyers (`buyer_id` alone if given). */
static type_bridge_status_t bought_by(type_bridge_plan_builder_t *plan, const char *buyer_id,
                                      statement_t *out) {
  type_bridge_status_t status;
  tb_writes_account_handle_t buyer;
  tb_writes_purchase_handle_t order;
  if (buyer_id == NULL)
    CHECK(tb_writes_account_all(plan, &buyer));
  else
    CHECK(account_keyed(plan, buyer_id, &buyer));
  CHECK(tb_writes_purchase_all(plan, &order));
  CHECK(tb_writes_purchase_where(plan, &order, tb_writes_purchase_links_buyer(plan, order, buyer)));
  status = counted(tb_writes_purchase_rows(plan, order, &out->steps[0]), out);
done:
  return status;
}

static type_bridge_status_t bought(type_bridge_plan_builder_t *plan, statement_t *out) {
  return bought_by(plan, NULL, out);
}

static type_bridge_status_t bought_by_a2(type_bridge_plan_builder_t *plan, statement_t *out) {
  return bought_by(plan, "A2", out);
}

/* Exact purchases and their buyers: no rush. */
static type_bridge_status_t bought_exactly(type_bridge_plan_builder_t *plan, statement_t *out) {
  type_bridge_status_t status;
  tb_writes_purchase_handle_t order;
  tb_writes_account_handle_t buyer;
  CHECK(tb_writes_purchase_exact(plan, &order));
  CHECK(tb_writes_account_all(plan, &buyer));
  CHECK(tb_writes_purchase_where(plan, &order, tb_writes_purchase_links_buyer(plan, order, buyer)));
  status = counted(tb_writes_purchase_rows(plan, order, &out->steps[0]), out);
done:
  return status;
}

#define STATEMENT_COUNT 3u
#define STEP_COUNT 1u
static const char *const NAMES[STATEMENT_COUNT] = {"bought", "bought_by_a2", "bought_exactly"};
static type_bridge_status_t (*const BUILDERS[STATEMENT_COUNT])(type_bridge_plan_builder_t *,
                                                               statement_t *) = {
    bought, bought_by_a2, bought_exactly};
#endif

/* A step stages the statements it names, by index into NAMES, in one
 * transaction and commits once; `discarded` statements are staged first and
 * rolled back, and the transaction stays usable for the step's own. */
typedef struct step {
  const char *name;
  int read;
  size_t count;
  size_t statements[MAX_STEP_STATEMENTS];
  size_t discarded_count;
  size_t discarded[1];
} step_t;

#if defined(TYPE_BRIDGE_WRITES_CONSTRAINTS)
/* Seed doctor D1, then insert D1 again; the key rejects that commit. */
static const step_t STEPS[STEP_COUNT] = {
    {"seed", 0, 1u, {0u}, 0u, {0u}},
    {"reject", 0, 1u, {1u}, 0u, {0u}},
};
#elif defined(TYPE_BRIDGE_WRITES_SUBTYPES)
/* The provider seeds O1 bought by A1 and R1, a rush (a purchase subtype),
 * bought by A2. */
static const step_t STEPS[STEP_COUNT] = {{"read", 1, 3u, {0u, 1u, 2u}, 0u, {0u}}};
#else
static const step_t STEPS[STEP_COUNT] = {
    {"seed", 0, 1u, {0u}, 0u, {0u}},
    {"program", 0, 3u, {1u, 2u, 3u}, 0u, {0u}},
    {"read", 1, 4u, {4u, 5u, 6u, 7u}, 0u, {0u}},
    {"journeys", 0, 4u, {8u, 9u, 10u, 11u}, 0u, {0u}},
    {"read_back", 1, 1u, {12u}, 0u, {0u}},
    {"after", 1, 3u, {13u, 14u, 15u}, 0u, {0u}},
    {"rollback", 0, 1u, {17u}, 1u, {16u}},
};
#endif

/* Print the statement's plans in execution order as a JSON list of hex, from
 * the plan bytes accessor: one line of canonical JSON per plan. A relation
 * read runs two, the models and then their players. */
static type_bridge_status_t print_plans(type_bridge_plan_builder_t *plan,
                                        const statement_t *statement) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_canonical_bytes_t *bytes = NULL;
  type_bridge_byte_view_t lines = {NULL, 0u};
  CHECK(type_bridge_plan_step_plan_bytes(plan, statement->steps, statement->count,
                                         statement->result, &bytes, &diagnostics));
  CHECK(type_bridge_canonical_bytes_view(bytes, &lines));
  if (lines.length == 0u || lines.data[lines.length - 1u] != '\n') {
    status = TYPE_BRIDGE_STATUS_PANIC;
    goto done;
  }
  printf("[\"");
  for (size_t at = 0u; at + 1u < lines.length; ++at) {
    if (lines.data[at] == '\n')
      printf("\",\"");
    else
      printf("%02x", lines.data[at]);
  }
  printf("\"]");
done:
  type_bridge_canonical_bytes_close(&bytes);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

static const char *failure_phase(uint32_t phase) {
  switch (phase) {
  case TYPE_BRIDGE_FAILURE_PHASE_QUERY: return "query";
  case TYPE_BRIDGE_FAILURE_PHASE_COMMIT: return "commit";
  default: return NULL;
  }
}

static const char *failure_reason(uint32_t reason) {
  switch (reason) {
  case TYPE_BRIDGE_FAILURE_REASON_CONFLICT: return "conflict";
  case TYPE_BRIDGE_FAILURE_REASON_CARDINALITY: return "cardinality";
  case TYPE_BRIDGE_FAILURE_REASON_UNIQUE: return "unique";
  case TYPE_BRIDGE_FAILURE_REASON_CONSTRAINT: return "constraint";
  case TYPE_BRIDGE_FAILURE_REASON_OTHER: return "other";
  default: return NULL;
  }
}

static void print_name(const char *name) {
  if (name == NULL)
    printf("null");
  else
    printf("\"%s\"", name);
}

/* The typed failure of a rejected commit, or 0 when `diagnostics` has none. */
static int typed_failure(const type_bridge_execution_diagnostics_t *diagnostics,
                         type_bridge_execution_failure_v1_t *failure) {
  size_t count = 0u, index;
  if (type_bridge_execution_diagnostics_count(diagnostics, &count) != TYPE_BRIDGE_STATUS_OK)
    return 0;
  for (index = 0u; index < count; ++index) {
    if (type_bridge_execution_diagnostics_failure_get_v1(diagnostics, index, failure) !=
        TYPE_BRIDGE_STATUS_OK)
      return 0;
    if (failure->outcome == TYPE_BRIDGE_FAILURE_OUTCOME_REJECTED) return 1;
  }
  return 0;
}

/* Every statement of a rejected step answers
 * ["failure",{phase,reason,code,retry_safe}]. */
static void print_failure(const step_t *step, const type_bridge_execution_failure_v1_t *failure) {
  for (size_t index = 0u; index < step->count; ++index) {
    printf("%s\"%s\":[\"failure\",{\"code\":", index == 0u ? "" : ",",
           NAMES[step->statements[index]]);
    if (failure->code.length == 0u)
      printf("null");
    else
      printf("\"%.*s\"", (int)failure->code.length, (const char *)failure->code.data);
    printf(",\"phase\":");
    print_name(failure_phase(failure->phase));
    printf(",\"reason\":");
    print_name(failure_reason(failure->reason));
    printf(",\"retry_safe\":%s}]", failure->retry_safe ? "true" : "false");
  }
}

/* A staged statement rolled back answers no rows, only the
 * `transaction_rolled_back` diagnostic. */
static type_bridge_status_t check_rolled_back(const type_bridge_staged_step_t *staged) {
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_execution_diagnostic_view_v1_t diagnostic;
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
  memset(&diagnostic, 0, sizeof diagnostic);
  if (type_bridge_staged_step_rows(staged, &rows, &diagnostics) != TYPE_BRIDGE_STATUS_OK &&
      rows == NULL &&
      type_bridge_execution_diagnostics_get_v1(diagnostics, 0u, &diagnostic) ==
          TYPE_BRIDGE_STATUS_OK &&
      diagnostic.code.length == strlen("transaction_rolled_back") &&
      memcmp(diagnostic.code.data, "transaction_rolled_back", diagnostic.code.length) == 0)
    status = TYPE_BRIDGE_STATUS_OK;
  else
    fprintf(stderr, "a rolled back statement answered\n");
  type_bridge_rows_result_free(&rows);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

typedef struct {
  char order_id[32], buyer[32], item[32];
} read_back_t;

#ifdef SUITE_READS_BACK
static type_bridge_status_t copy_text(const char *value, char out[32]) {
  if (value == NULL || strlen(value) >= 32u) return TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
  strcpy(out, value);
  return TYPE_BRIDGE_STATUS_OK;
}

/* The one purchase R1 and its players. */
static type_bridge_status_t capture_read_back(const type_bridge_rows_result_t *rows,
                                              read_back_t *out) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  const tb_writes_purchase_plan_view_t *order = NULL;
  size_t count = 0u;
  CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
  CHECK(count == 1u ? TYPE_BRIDGE_STATUS_OK : TYPE_BRIDGE_STATUS_EXECUTION_FAILED);
  CHECK(tb_writes_purchase_at(rows, 0u, 0u, &order, &diagnostics));
  CHECK(order->buyer_count == 1u && order->item_count == 1u ? TYPE_BRIDGE_STATUS_OK
                                                             : TYPE_BRIDGE_STATUS_EXECUTION_FAILED);
  CHECK(copy_text(order->order_id, out->order_id));
  CHECK(copy_text(order->buyer[0].account_id, out->buyer));
  CHECK(copy_text(order->item[0].item_id, out->item));
  if (strcmp(out->order_id, "R1") || strcmp(out->buyer, "A2") || strcmp(out->item, "I2"))
    status = TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
done:
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}
#endif

/* One answer as [kind, value]: rows report their count, exists 0 or 1. */
static type_bridge_status_t print_answer(const statement_t *statement,
                                         const type_bridge_rows_result_t *rows) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  if (statement->result == TYPE_BRIDGE_PLAN_STEP_COUNT) {
    int64_t count = 0;
    CHECK(type_bridge_rows_result_integer_64(rows, 0u, 0u, &count, &diagnostics));
    printf("[\"count\",%lld]", (long long)count);
  } else if (statement->result == TYPE_BRIDGE_PLAN_STEP_EXISTS) {
    bool exists = false;
    CHECK(type_bridge_rows_result_bool(rows, 0u, 0u, &exists, &diagnostics));
    printf("[\"exists\",%d]", exists ? 1 : 0);
  } else {
    size_t count = 0u;
    CHECK(type_bridge_rows_result_count(rows, &count, &diagnostics));
    printf("[\"rows\",%zu]", count);
  }
done:
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

/* One open connection: a direct database or a proxy connection. */
typedef struct target {
  const type_bridge_database_t *database;
  const type_bridge_proxy_connection_t *proxy;
} target_t;

static type_bridge_status_t open_transaction(const target_t *target, uint32_t kind,
                                             type_bridge_staged_transaction_t **transaction,
                                             type_bridge_execution_diagnostics_t **diagnostics) {
  if (target->database != NULL)
    return type_bridge_database_transaction(target->database, kind, transaction, diagnostics);
  return type_bridge_proxy_connection_transaction(target->proxy, kind, transaction, diagnostics);
}

/* Stage `step`'s statements in one transaction, commit once, and print their
 * answers as `"name":{...}`. */
static type_bridge_status_t run_step(const target_t *target, const step_t *step,
                                     const char *separator, type_bridge_plan_builder_t *plan,
                                     const statement_t *statements, read_back_t *snapshot) {
  type_bridge_status_t status;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_staged_transaction_t *transaction = NULL;
  type_bridge_staged_step_t *staged[MAX_STEP_STATEMENTS] = {NULL, NULL, NULL, NULL};
  type_bridge_staged_step_t *discarded = NULL;
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_execution_failure_v1_t failure;
  size_t index;
  CHECK(open_transaction(target,
                         step->read ? TYPE_BRIDGE_TRANSACTION_READ : TYPE_BRIDGE_TRANSACTION_WRITE,
                         &transaction, &diagnostics));
  for (index = 0u; index < step->discarded_count; ++index) {
    const statement_t *statement = &statements[step->discarded[index]];
    type_bridge_staged_step_free(&discarded);
    CHECK(type_bridge_staged_transaction_stage_step(transaction, plan, statement->steps,
                                                    statement->count, statement->result,
                                                    &discarded, &diagnostics));
  }
  if (step->discarded_count != 0u) {
    CHECK(type_bridge_staged_transaction_rollback(transaction));
    CHECK(check_rolled_back(discarded));
  }
  for (index = 0u; index < step->count; ++index) {
    const statement_t *statement = &statements[step->statements[index]];
    CHECK(type_bridge_staged_transaction_stage_step(transaction, plan, statement->steps,
                                                    statement->count, statement->result,
                                                    &staged[index], &diagnostics));
  }
  status = type_bridge_staged_transaction_commit(transaction, &diagnostics);
  printf("%s\"%s\":{", separator, step->name);
  /* A rejected step stored nothing: a query rejection (EXECUTION_FAILED) or a
   * commit rejection (COMMIT_REJECTED, COMMIT_CONFLICT). */
  if ((status == TYPE_BRIDGE_STATUS_EXECUTION_FAILED ||
       status == TYPE_BRIDGE_STATUS_COMMIT_REJECTED ||
       status == TYPE_BRIDGE_STATUS_COMMIT_CONFLICT) &&
      typed_failure(diagnostics, &failure)) {
    print_failure(step, &failure);
    status = TYPE_BRIDGE_STATUS_OK;
  } else {
    CHECK(status);
    /* The step committed; each answer is known only now. */
    for (index = 0u; index < step->count; ++index) {
      const statement_t *statement = &statements[step->statements[index]];
      type_bridge_rows_result_free(&rows);
      CHECK(type_bridge_staged_step_rows(staged[index], &rows, &diagnostics));
      printf("%s\"%s\":", index == 0u ? "" : ",", NAMES[step->statements[index]]);
      CHECK(print_answer(statement, rows));
#ifdef SUITE_READS_BACK
      if (strcmp(NAMES[step->statements[index]], "read_back") == 0)
        CHECK(capture_read_back(rows, snapshot));
#else
      (void)snapshot;
#endif
    }
  }
  printf("}");
done:
  type_bridge_rows_result_free(&rows);
  type_bridge_staged_transaction_close(&transaction);
  type_bridge_staged_step_free(&discarded);
  for (index = 0u; index < MAX_STEP_STATEMENTS; ++index) type_bridge_staged_step_free(&staged[index]);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

/* Run every step on `target`, printing `{"seed":{...},...}`. */
static type_bridge_status_t run_program(const target_t *target, type_bridge_plan_builder_t *plan,
                                        const statement_t *statements, read_back_t *snapshot) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  printf("{");
  for (size_t step = 0u; step < STEP_COUNT; ++step) {
    status = run_step(target, &STEPS[step], step == 0u ? "" : ",", plan, statements, snapshot);
    if (status != TYPE_BRIDGE_STATUS_OK) {
      fprintf(stderr, "step %s failed: status %d\n", STEPS[step].name, (int)status);
      break;
    }
  }
  printf("}");
  return status;
}

#ifdef SUITE_READS_BACK
static void print_read_back(const read_back_t *value) {
  printf("{\"type\":\"purchase\",\"order_id\":\"%s\",\"buyer\":\"%s\",\"item\":\"%s\"}",
         value->order_id, value->buyer, value->item);
}
#endif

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
  type_bridge_database_t *database = NULL;
  type_bridge_proxy_connection_t *proxy = NULL;
  type_bridge_plan_builder_t *plan = NULL;
  statement_t statements[STATEMENT_COUNT];
  read_back_t direct_snapshot = {{0}, {0}, {0}}, proxy_snapshot = {{0}, {0}, {0}};
  const char *database_name = env_or("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE", NULL);
  const char *endpoint = env_or("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT", NULL);
  const char *separator = "";
  size_t index;

  CHECK(tb_writes_schema_package_open(&package, &package_diagnostics));
  CHECK(tb_writes_plan_open(NULL, &plan, &diagnostics));
  for (index = 0u; index < STATEMENT_COUNT; ++index) CHECK(BUILDERS[index](plan, &statements[index]));
  printf("{\"binding\":\"c\",\"plans\":{");
  for (index = 0u; index < STATEMENT_COUNT; ++index) {
    printf("%s\"%s\":", index == 0u ? "" : ",", NAMES[index]);
    CHECK(print_plans(plan, &statements[index]));
  }
  /* C's step explain answers TypeQL text, so this report carries no
   * program explanation. */
  printf("},\"results\":{");
  if (database_name != NULL) {
    type_bridge_runtime_config_v1_t runtime_config = {
        sizeof(type_bridge_runtime_config_v1_t), TYPE_BRIDGE_RUNTIME_CONFIG_VERSION, 2u, 0u,
        {0u, 0u, 0u, 0u}};
    type_bridge_database_config_t config;
    target_t target = {NULL, NULL};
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
    CHECK(type_bridge_database_open(runtime, package, &config, NULL, &database, &diagnostics));
    target.database = database;
    printf("\"direct\":");
    CHECK(run_program(&target, plan, statements, &direct_snapshot));
    separator = ",";
  }
  if (endpoint != NULL) {
    type_bridge_proxy_connection_options_v1_t options;
    target_t target = {NULL, NULL};
    memset(&options, 0, sizeof(options));
    options.struct_size = sizeof(options);
    options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
    options.endpoint = view(endpoint);
    options.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
    CHECK(type_bridge_proxy_connection_open_v1(package, &options, NULL, &proxy, &diagnostics));
    target.proxy = proxy;
    printf("%s\"proxy\":", separator);
    CHECK(run_program(&target, plan, statements, &proxy_snapshot));
  }
  printf("}");
#ifdef SUITE_READS_BACK
  printf(",\"read_back\":{");
  if (database_name != NULL) {
    printf("\"direct\":");
    print_read_back(&direct_snapshot);
  }
  if (endpoint != NULL) {
    printf("%s\"proxy\":", database_name != NULL ? "," : "");
    print_read_back(&proxy_snapshot);
  }
  printf("}");
#else
  (void)direct_snapshot;
  (void)proxy_snapshot;
#endif
  printf("}\n");

done:
  type_bridge_plan_builder_free(&plan);
  (void)type_bridge_proxy_connection_close(&proxy);
  if (database != NULL) (void)type_bridge_database_close(&database, &diagnostics);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  if (runtime != NULL) (void)type_bridge_runtime_close(&runtime, &diagnostics);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  if (package_diagnostics != NULL) (void)type_bridge_execution_diagnostics_close(&package_diagnostics);
  if (package != NULL) (void)type_bridge_schema_package_close(&package);
  fflush(stdout);
  return status == TYPE_BRIDGE_STATUS_OK ? 0 : 1;
}
