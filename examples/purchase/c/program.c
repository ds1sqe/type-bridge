/*
 * The purchase program of the `writes` SDK conformance suite, in C17.
 *
 * It builds every plan with the ABI 1.8 plan builder against the generated
 * schema package, then, when a live target is configured, runs the same
 * program directly and over the proxy: seed, stage the purchase, a touch and
 * a batch of 50 orders in one transaction, commit, and read the state back;
 * then the journeys (a put, an update answering rows, an insert whose
 * players it inserts, a delete) in one transaction, and a second read.
 * It prints one JSON report. <tb_writes/models.h> is the package generated
 * from tests/contracts/sdk_conformance/writes/purchase.
 */
/* The legacy authoring layers until this producer moves to steps (12.7). */
#define TYPE_BRIDGE_C_LEGACY_V2 1
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <typebridge/type_bridge.h>
#include <tb_writes/models.h>

#define PLAN_COUNT 23u
#define BATCH_ORDERS 50u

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

/* The identities of the package's types, fields and roles, registered once
 * per builder: the C counterpart of the generated tokens of other SDKs. */
typedef struct identities {
  uint32_t item, account, doctor, purchase;
  uint32_t item_id, stock, price, account_id, balance, name, on_call, order_id;
  uint32_t buyer, item_role;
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
  CHECK(type_bridge_plan_builder_role(plan, id->purchase, view("item"), &id->item_role));
done:
  return status;
}

static type_bridge_status_t input(type_bridge_plan_builder_t *plan, const char *name,
                                  type_bridge_projected_value_kind_t kind, uint32_t *out) {
  return type_bridge_plan_builder_input(plan, view(name), kind, 0u, out);
}

/* `binding == value` against a literal value id. */
static type_bridge_status_t equals(type_bridge_plan_builder_t *plan, uint32_t binding,
                                   uint32_t value) {
  return type_bridge_plan_builder_compare(plan, TYPE_BRIDGE_PLAN_OPERAND_BINDING, binding,
                                          TYPE_BRIDGE_PLAN_COMPARE_EQUAL,
                                          TYPE_BRIDGE_PLAN_OPERAND_VALUE, value);
}

/* One item in stock, one funded account and one on-call doctor. */
static type_bridge_status_t seed(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t item_id, stock, price, account_id, balance, doctor, on_call;
  uint32_t item, account, doctor_thing;
  uint32_t row[7];
  CHECK(input(plan, "item_id", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &item_id));
  CHECK(input(plan, "stock", TYPE_BRIDGE_PROJECTED_VALUE_INTEGER, &stock));
  CHECK(input(plan, "price", TYPE_BRIDGE_PROJECTED_VALUE_INTEGER, &price));
  CHECK(input(plan, "account_id", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &account_id));
  CHECK(input(plan, "balance", TYPE_BRIDGE_PROJECTED_VALUE_INTEGER, &balance));
  CHECK(input(plan, "doctor", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &doctor));
  CHECK(input(plan, "on_call", TYPE_BRIDGE_PROJECTED_VALUE_BOOLEAN, &on_call));
  CHECK(type_bridge_plan_builder_insert(plan, id->item, &item));
  CHECK(type_bridge_plan_builder_thing_field(plan, item, id->item_id,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, item_id));
  CHECK(type_bridge_plan_builder_thing_field(plan, item, id->stock, TYPE_BRIDGE_PLAN_OPERAND_INPUT,
                                             stock));
  CHECK(type_bridge_plan_builder_thing_field(plan, item, id->price, TYPE_BRIDGE_PLAN_OPERAND_INPUT,
                                             price));
  CHECK(type_bridge_plan_builder_insert(plan, id->account, &account));
  CHECK(type_bridge_plan_builder_thing_field(plan, account, id->account_id,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, account_id));
  CHECK(type_bridge_plan_builder_thing_field(plan, account, id->balance,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, balance));
  CHECK(type_bridge_plan_builder_insert(plan, id->doctor, &doctor_thing));
  CHECK(type_bridge_plan_builder_thing_field(plan, doctor_thing, id->name,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, doctor));
  CHECK(type_bridge_plan_builder_thing_field(plan, doctor_thing, id->on_call,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, on_call));
  CHECK(type_bridge_plan_builder_value_string(plan, view("I1"), &row[0]));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 1, &row[1]));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 40, &row[2]));
  CHECK(type_bridge_plan_builder_value_string(plan, view("A1"), &row[3]));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 100, &row[4]));
  CHECK(type_bridge_plan_builder_value_string(plan, view("D1"), &row[5]));
  CHECK(type_bridge_plan_builder_value_boolean(plan, 1u, &row[6]));
  CHECK(type_bridge_plan_builder_row(plan, row, 7u));
done:
  return status;
}

/* --8<-- [start:purchase] */
/* The one-query purchase: take one item and its price, record the order. */
static type_bridge_status_t purchase(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  tb_writes_item_handle_t item;
  tb_writes_account_handle_t buyer;
  tb_writes_item_match_t item_match = {0};
  tb_writes_account_match_t account_match = {0};
  tb_writes_item_set_t stock = {0};
  tb_writes_account_set_t balance = {0};
  tb_writes_purchase_insert_t order = {0};
  tb_writes_purchase_plan_t held;
  (void)id;
  item_match.item_id = tb_string(view("I1"));
  CHECK(tb_writes_item_match_by(plan, &item_match, &item));
  CHECK(tb_writes_item_where(plan, item, tb_integer_64_gt(tb_writes_item_plan_stock(plan, item), tb_integer_64(0))));
  account_match.account_id = tb_string(view("A1"));
  CHECK(tb_writes_account_match_by(plan, &account_match, &buyer));
  CHECK(tb_writes_account_where(plan, buyer, tb_integer_64_le(tb_writes_item_plan_price(plan, item), tb_writes_account_plan_balance(plan, buyer))));
  stock.stock = tb_integer_64_sub(tb_writes_item_plan_stock(plan, item), tb_integer_64(1));
  CHECK(tb_writes_item_set(plan, item, &stock));
  balance.balance = tb_integer_64_sub(tb_writes_account_plan_balance(plan, buyer), tb_writes_item_plan_price(plan, item));
  CHECK(tb_writes_account_set(plan, buyer, &balance));
  order.order_id = "O1";
#ifndef TYPE_BRIDGE_WRITES_CONSTRAINTS
  order.has_order_id = true;
#endif
  order.buyer = buyer;
  order.item = item;
  CHECK(tb_writes_purchase_insert(plan, &order, &held));
done:
  return status;
}
/* --8<-- [end:purchase] */

/* Rewrite every doctor's on-call value with itself, taking its lock. */
static type_bridge_status_t touch(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  tb_writes_doctor_handle_t doctor;
  tb_writes_doctor_match_t match = {0};
  tb_writes_doctor_set_t updated = {0};
  (void)id;
  CHECK(tb_writes_doctor_match_by(plan, &match, &doctor));
  updated.on_call = tb_writes_doctor_plan_on_call(plan, doctor);
  CHECK(tb_writes_doctor_set(plan, doctor, &updated));
done:
  return status;
}

/* Fifty orders of the item by the account, one given row each. */
static type_bridge_status_t batch(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t item, buyer, order_input, item_key, buyer_key, item_value, account_value, order;
  uint32_t index;
  char order_id[8];
  CHECK(type_bridge_plan_builder_exact(plan, id->item, &item));
  CHECK(type_bridge_plan_builder_exact(plan, id->account, &buyer));
  CHECK(input(plan, "order_id", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &order_input));
  CHECK(type_bridge_plan_builder_field(plan, item, id->item_id, &item_key));
  CHECK(type_bridge_plan_builder_value_string(plan, view("I1"), &item_value));
  CHECK(equals(plan, item_key, item_value));
  CHECK(type_bridge_plan_builder_field(plan, buyer, id->account_id, &buyer_key));
  CHECK(type_bridge_plan_builder_value_string(plan, view("A1"), &account_value));
  CHECK(equals(plan, buyer_key, account_value));
  CHECK(type_bridge_plan_builder_insert(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_thing_field(plan, order, id->order_id,
                                             TYPE_BRIDGE_PLAN_OPERAND_INPUT, order_input));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->buyer, buyer));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->item_role, item));
  for (index = 1u; index <= BATCH_ORDERS; ++index) {
    uint32_t value;
    snprintf(order_id, sizeof(order_id), "B%02u", (unsigned)index);
    CHECK(type_bridge_plan_builder_value_string(plan, view(order_id), &value));
    CHECK(type_bridge_plan_builder_row(plan, &value, 1u));
  }
done:
  return status;
}

static type_bridge_status_t sold_out(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t item, key, stock, key_value, zero;
  CHECK(type_bridge_plan_builder_exact(plan, id->item, &item));
  CHECK(type_bridge_plan_builder_field(plan, item, id->item_id, &key));
  CHECK(type_bridge_plan_builder_value_string(plan, view("I1"), &key_value));
  CHECK(equals(plan, key, key_value));
  CHECK(type_bridge_plan_builder_field(plan, item, id->stock, &stock));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 0, &zero));
  CHECK(equals(plan, stock, zero));
  CHECK(type_bridge_plan_builder_count(plan));
done:
  return status;
}

static type_bridge_status_t charged(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t account, key, balance, key_value, sixty;
  CHECK(type_bridge_plan_builder_exact(plan, id->account, &account));
  CHECK(type_bridge_plan_builder_field(plan, account, id->account_id, &key));
  CHECK(type_bridge_plan_builder_value_string(plan, view("A1"), &key_value));
  CHECK(equals(plan, key, key_value));
  CHECK(type_bridge_plan_builder_field(plan, account, id->balance, &balance));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 60, &sixty));
  CHECK(equals(plan, balance, sixty));
  CHECK(type_bridge_plan_builder_count(plan));
done:
  return status;
}

static type_bridge_status_t orders(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t order;
  CHECK(type_bridge_plan_builder_exact(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_count(plan));
done:
  return status;
}

static type_bridge_status_t on_call(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t doctor, value, yes;
  CHECK(type_bridge_plan_builder_exact(plan, id->doctor, &doctor));
  CHECK(type_bridge_plan_builder_field(plan, doctor, id->on_call, &value));
  CHECK(type_bridge_plan_builder_value_boolean(plan, 1u, &yes));
  CHECK(equals(plan, value, yes));
  CHECK(type_bridge_plan_builder_exists(plan));
done:
  return status;
}

/* `thing.field = literal`, for an insert or put binding. */
static type_bridge_status_t set_value(type_bridge_plan_builder_t *plan, uint32_t thing,
                                      uint32_t field, uint32_t value) {
  return type_bridge_plan_builder_thing_field(plan, thing, field, TYPE_BRIDGE_PLAN_OPERAND_VALUE,
                                              value);
}

/* Match `type` whose `field` equals the string `key`. */
static type_bridge_status_t keyed(type_bridge_plan_builder_t *plan, uint32_t type, uint32_t field,
                                  const char *key, uint32_t *out_thing, uint32_t *out_field) {
  type_bridge_status_t status;
  uint32_t value;
  CHECK(type_bridge_plan_builder_exact(plan, type, out_thing));
  CHECK(type_bridge_plan_builder_field(plan, *out_thing, field, out_field));
  CHECK(type_bridge_plan_builder_value_string(plan, view(key), &value));
  CHECK(equals(plan, *out_field, value));
done:
  return status;
}

/* Put a second doctor, off call: created, since none matches. */
static type_bridge_status_t put_doctor(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t doctor, name, off;
  CHECK(type_bridge_plan_builder_put(plan, id->doctor, &doctor));
  CHECK(type_bridge_plan_builder_value_string(plan, view("D2"), &name));
  CHECK(set_value(plan, doctor, id->name, name));
  CHECK(type_bridge_plan_builder_value_boolean(plan, 0u, &off));
  CHECK(set_value(plan, doctor, id->on_call, off));
done:
  return status;
}

/* Put the second doctor on call and answer its name (`Write{returns}`). */
static type_bridge_status_t returns(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t doctor, name, on;
  CHECK(keyed(plan, id->doctor, id->name, "D2", &doctor, &name));
  CHECK(type_bridge_plan_builder_value_boolean(plan, 1u, &on));
  CHECK(type_bridge_plan_builder_update(plan, doctor, id->on_call, TYPE_BRIDGE_PLAN_OPERAND_VALUE,
                                        on));
  CHECK(type_bridge_plan_builder_returning(plan, &name, 1u));
done:
  return status;
}

/* A purchase whose players are the item and account this write inserts. */
static type_bridge_status_t refer(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t item, buyer, order, value;
  CHECK(type_bridge_plan_builder_insert(plan, id->item, &item));
  CHECK(type_bridge_plan_builder_value_string(plan, view("I2"), &value));
  CHECK(set_value(plan, item, id->item_id, value));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 3, &value));
  CHECK(set_value(plan, item, id->stock, value));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 10, &value));
  CHECK(set_value(plan, item, id->price, value));
  CHECK(type_bridge_plan_builder_insert(plan, id->account, &buyer));
  CHECK(type_bridge_plan_builder_value_string(plan, view("A2"), &value));
  CHECK(set_value(plan, buyer, id->account_id, value));
  CHECK(type_bridge_plan_builder_value_integer_64(plan, 50, &value));
  CHECK(set_value(plan, buyer, id->balance, value));
  CHECK(type_bridge_plan_builder_insert(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_value_string(plan, view("R1"), &value));
  CHECK(set_value(plan, order, id->order_id, value));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->buyer, buyer));
  CHECK(type_bridge_plan_builder_thing_player(plan, order, id->item_role, item));
done:
  return status;
}

/* Delete the first purchase. */
static type_bridge_status_t remove_order(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t order, key;
  CHECK(keyed(plan, id->purchase, id->order_id, "O1", &order, &key));
  CHECK(type_bridge_plan_builder_delete(plan, order));
done:
  return status;
}

// --8<-- [start:read_back]
static type_bridge_status_t read_back(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t purchase, key, order, value;
  type_bridge_fetch_role_t roles[2] = {{id->buyer, true}, {id->item_role, true}};
  CHECK(type_bridge_plan_builder_exact(plan, id->purchase, &purchase));
  CHECK(type_bridge_plan_builder_field(plan, purchase, id->order_id, &key));
  CHECK(input(plan, "order_id", TYPE_BRIDGE_PROJECTED_VALUE_STRING, &order));
  CHECK(type_bridge_plan_builder_compare(plan, TYPE_BRIDGE_PLAN_OPERAND_BINDING, key,
                                        TYPE_BRIDGE_PLAN_COMPARE_EQUAL, TYPE_BRIDGE_PLAN_OPERAND_INPUT, order));
  CHECK(type_bridge_plan_builder_fetch(plan, purchase, roles, 2u));
  CHECK(type_bridge_plan_builder_value_string(plan, view("R1"), &value));
  CHECK(type_bridge_plan_builder_row(plan, &value, 1u));
done:
  return status;
}
// --8<-- [end:read_back]

static type_bridge_status_t doctors_on_call(type_bridge_plan_builder_t *plan,
                                            const identities_t *id) {
  type_bridge_status_t status;
  uint32_t doctor, value, yes;
  CHECK(type_bridge_plan_builder_exact(plan, id->doctor, &doctor));
  CHECK(type_bridge_plan_builder_field(plan, doctor, id->on_call, &value));
  CHECK(type_bridge_plan_builder_value_boolean(plan, 1u, &yes));
  CHECK(equals(plan, value, yes));
  CHECK(type_bridge_plan_builder_count(plan));
done:
  return status;
}

static type_bridge_status_t referred(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t order, buyer, key, buyer_key, value;
  CHECK(type_bridge_plan_builder_exact(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_exact(plan, id->account, &buyer));
  CHECK(type_bridge_plan_builder_field(plan, order, id->order_id, &key));
  CHECK(type_bridge_plan_builder_value_string(plan, view("R1"), &value));
  CHECK(equals(plan, key, value));
  CHECK(type_bridge_plan_builder_field(plan, buyer, id->account_id, &buyer_key));
  CHECK(type_bridge_plan_builder_value_string(plan, view("A2"), &value));
  CHECK(equals(plan, buyer_key, value));
  CHECK(type_bridge_plan_builder_links(plan, order, id->buyer, buyer));
  CHECK(type_bridge_plan_builder_count(plan));
done:
  return status;
}

static type_bridge_status_t removed(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t order, key;
  CHECK(keyed(plan, id->purchase, id->order_id, "O1", &order, &key));
  CHECK(type_bridge_plan_builder_exists(plan));
done:
  return status;
}

/* Insert one doctor: D3 on call is staged and rolled back, D4 off call is
 * staged after the rollback and committed. */
static type_bridge_status_t insert_doctor(type_bridge_plan_builder_t *plan, const identities_t *id,
                                          const char *key, uint8_t on_call) {
  type_bridge_status_t status;
  uint32_t doctor, name, value;
  CHECK(type_bridge_plan_builder_insert(plan, id->doctor, &doctor));
  CHECK(type_bridge_plan_builder_value_string(plan, view(key), &name));
  CHECK(set_value(plan, doctor, id->name, name));
  CHECK(type_bridge_plan_builder_value_boolean(plan, on_call, &value));
  CHECK(set_value(plan, doctor, id->on_call, value));
done:
  return status;
}

static type_bridge_status_t ghost(type_bridge_plan_builder_t *plan, const identities_t *id) {
  return insert_doctor(plan, id, "D3", 1u);
}

static type_bridge_status_t kept(type_bridge_plan_builder_t *plan, const identities_t *id) {
  return insert_doctor(plan, id, "D4", 0u);
}

/* The constraints suite: doctor D1, then a second D1 the key rejects. */
static type_bridge_status_t seed_doctor(type_bridge_plan_builder_t *plan, const identities_t *id) {
  tb_writes_doctor_insert_t value = {0};
  tb_writes_doctor_plan_t held;
  (void)id;
  value.name = "D1";
#ifndef TYPE_BRIDGE_WRITES_CONSTRAINTS
  value.has_name = true;
#endif
  value.on_call = true;
  value.has_on_call = true;
  return tb_writes_doctor_insert(plan, &value, &held);
}

static type_bridge_status_t duplicate_doctor(type_bridge_plan_builder_t *plan, const identities_t *id) {
  tb_writes_doctor_insert_t value = {0};
  tb_writes_doctor_plan_t held;
  (void)id;
  value.name = "D1";
#ifndef TYPE_BRIDGE_WRITES_CONSTRAINTS
  value.has_name = true;
#endif
  value.on_call = false;
  value.has_on_call = true;
  return tb_writes_doctor_insert(plan, &value, &held);
}

/* Purchases, rushes included, and their buyers (`buyer_id` alone if given). */
static type_bridge_status_t bought_by(type_bridge_plan_builder_t *plan, const identities_t *id,
                                      const char *buyer_id) {
  type_bridge_status_t status;
  uint32_t order, buyer, key, value;
  CHECK(type_bridge_plan_builder_subtypes(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_exact(plan, id->account, &buyer));
  if (buyer_id != NULL) {
    CHECK(type_bridge_plan_builder_field(plan, buyer, id->account_id, &key));
    CHECK(type_bridge_plan_builder_value_string(plan, view(buyer_id), &value));
    CHECK(equals(plan, key, value));
  }
  CHECK(type_bridge_plan_builder_links(plan, order, id->buyer, buyer));
  CHECK(type_bridge_plan_builder_count(plan));
done:
  return status;
}

static type_bridge_status_t bought(type_bridge_plan_builder_t *plan, const identities_t *id) {
  return bought_by(plan, id, NULL);
}

static type_bridge_status_t bought_by_a2(type_bridge_plan_builder_t *plan, const identities_t *id) {
  return bought_by(plan, id, "A2");
}

/* Exact purchases and their buyers: no rush. */
static type_bridge_status_t bought_exactly(type_bridge_plan_builder_t *plan, const identities_t *id) {
  type_bridge_status_t status;
  uint32_t order, buyer;
  CHECK(type_bridge_plan_builder_exact(plan, id->purchase, &order));
  CHECK(type_bridge_plan_builder_exact(plan, id->account, &buyer));
  CHECK(type_bridge_plan_builder_links(plan, order, id->buyer, buyer));
  CHECK(type_bridge_plan_builder_count(plan));
done:
  return status;
}

typedef type_bridge_status_t (*plan_fn)(type_bridge_plan_builder_t *, const identities_t *);

static const char *const NAMES[PLAN_COUNT] = {
    "seed",       "purchase", "touch", "batch",  "sold_out",        "charged",  "orders", "on_call",
    "put_doctor", "returns",  "refer", "remove", "doctors_on_call", "referred", "removed",
    "ghost",      "kept",     "read_back", "seed_doctor", "duplicate_doctor",
    "bought",     "bought_by_a2", "bought_exactly"};
static const plan_fn BUILDERS[PLAN_COUNT] = {
    seed,       purchase, touch, batch,        sold_out,        charged,  orders, on_call,
    put_doctor, returns,  refer, remove_order, doctors_on_call, referred, removed,
    ghost,      kept,     read_back, seed_doctor, duplicate_doctor,
    bought,     bought_by_a2, bought_exactly};

#include "program_explicit.h"

static type_bridge_status_t verify_explicit(const type_bridge_schema_package_t *package,
                                           const type_bridge_plan_t *plan, size_t index) {
  type_bridge_plan_builder_t *builder = NULL;
  type_bridge_plan_t *oracle = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  identities_t id;
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  if (index != 1u && index != 2u && index != 18u && index != 19u) return status;
  CHECK(type_bridge_plan_builder_new(&builder));
  CHECK(identify(builder, &id));
  if (index == 1u) status = purchase_explicit(builder, &id);
  else if (index == 2u) status = touch_explicit(builder, &id);
  else status = doctor_explicit(builder, &id, index == 18u ? 1u : 0u);
  if (status != TYPE_BRIDGE_STATUS_OK) goto done;
  CHECK(type_bridge_plan_builder_build(builder, package, &oracle, &diagnostics));
  /* Only a plan without caller values has one spelling: an explicit column
     keeps the caller's name, while a bound value is a parameter named after
     its attribute. The other explicit oracles only build. */
  if (index == 2u && !same_plan(plan, oracle)) {
    fprintf(stderr, "%s: explicit bytes differ\n", NAMES[index]);
    status = TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
  }
done:
  type_bridge_plan_free(&oracle);
  type_bridge_plan_builder_free(&builder);
  (void)type_bridge_execution_diagnostics_close(&diagnostics);
  return status;
}

/* A suite names a range of the plans above and its steps. Each step names a
 * range of plans, and a range it stages and rolls back first.
 *
 * purchase: seed, then purchase, touch and batch in one transaction, then the
 * reads in one read transaction; then the journeys in one transaction and a
 * second read; last, one transaction stages a plan, rolls it back, and stages
 * and commits another.
 *
 * constraints: seed doctor D1, then insert D1 again; the key rejects that
 * commit.
 *
 * subtypes: over the provider's seed (O1 bought by A1, and R1, a rush, which
 * is a purchase, bought by A2), one read transaction. */
#define MAX_STEPS 7u
typedef struct {
  const char *name;
  size_t plan_first, plan_count, step_total;
  const char *steps[MAX_STEPS];
  size_t step_first[MAX_STEPS], step_count[MAX_STEPS];
  int step_read[MAX_STEPS];
  size_t discard_first[MAX_STEPS], discard_count[MAX_STEPS];
} suite_t;

static const suite_t SUITES[3] = {
    {"purchase",
     0u,
     18u,
     7u,
     {"seed", "program", "read", "journeys", "read_back", "after", "rollback"},
     {0u, 1u, 4u, 8u, 17u, 12u, 16u},
     {1u, 3u, 4u, 4u, 1u, 3u, 1u},
     {0, 0, 1, 0, 1, 1, 0},
     {0u, 0u, 0u, 0u, 0u, 0u, 15u},
     {0u, 0u, 0u, 0u, 0u, 0u, 1u}},
    {"constraints",
     18u,
     2u,
     2u,
     {"seed", "reject"},
     {18u, 19u},
     {1u, 1u},
     {0, 0},
     {0u, 0u},
     {0u, 0u}},
    {"subtypes", 20u, 3u, 1u, {"read"}, {20u}, {3u}, {1}, {0u}, {0u}},
};

static type_bridge_status_t build_all(const suite_t *suite,
                                      const type_bridge_schema_package_t *package,
                                      type_bridge_plan_t **plans) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  size_t index;
  for (index = suite->plan_first; index < suite->plan_first + suite->plan_count; ++index) {
    type_bridge_plan_builder_t *plan = NULL;
    identities_t id;
    CHECK(tb_writes_plan_open(NULL, &plan, &diagnostics));
    status = identify(plan, &id);
    if (status == TYPE_BRIDGE_STATUS_OK) status = BUILDERS[index](plan, &id);
    if (status == TYPE_BRIDGE_STATUS_OK)
      status = type_bridge_plan_builder_build(plan, package, &plans[index], &diagnostics);
    type_bridge_plan_builder_free(&plan);
    (void)type_bridge_execution_diagnostics_close(&diagnostics);
    if (status == TYPE_BRIDGE_STATUS_OK) status = verify_explicit(package, plans[index], index);
    if (status != TYPE_BRIDGE_STATUS_OK) {
      fprintf(stderr, "plan %s does not build: status %d\n", NAMES[index], (int)status);
      goto done;
    }
  }
done:
  return status;
}

static int print_hex(const type_bridge_plan_t *plan) {
  size_t length = 0u, index;
  uint8_t *bytes;
  if (type_bridge_plan_canonical_bytes(plan, NULL, 0u, &length) !=
      TYPE_BRIDGE_STATUS_RESOURCE_LIMIT)
    return 0;
  bytes = (uint8_t *)malloc(length);
  if (bytes == NULL) return 0;
  if (type_bridge_plan_canonical_bytes(plan, bytes, length, &length) != TYPE_BRIDGE_STATUS_OK) {
    free(bytes);
    return 0;
  }
  for (index = 0u; index < length; ++index) printf("%02x", bytes[index]);
  free(bytes);
  return 1;
}

static const char *answer_kind(type_bridge_plan_answer_kind_t kind) {
  switch (kind) {
  case TYPE_BRIDGE_PLAN_ANSWER_ROWS: return "rows";
  case TYPE_BRIDGE_PLAN_ANSWER_COUNT: return "count";
  case TYPE_BRIDGE_PLAN_ANSWER_EXISTS: return "exists";
  case TYPE_BRIDGE_PLAN_ANSWER_MATCHED: return "matched";
  case TYPE_BRIDGE_PLAN_ANSWER_DOCUMENTS: return "documents";
  default: return "unknown";
  }
}

/* Opens one transaction of `kind` on the direct database or the proxy. */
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

/* Run every step on `target`, printing `{"seed":{...},...}`. */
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

/* Every plan of a rejected step answers ["failure",{phase,reason,code,retry_safe}]. */
static void print_failure(const suite_t *suite, size_t step,
                          const type_bridge_execution_failure_v1_t *failure) {
  size_t index;
  printf("%s\"%s\":{", step == 0u ? "" : ",", suite->steps[step]);
  for (index = 0u; index < suite->step_count[step]; ++index) {
    printf("%s\"%s\":[\"failure\",{\"code\":", index == 0u ? "" : ",",
           NAMES[suite->step_first[step] + index]);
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
  printf("}");
}

typedef struct {
  char type[32], order_id[32], buyer[32], item[32];
} read_back_t;

static type_bridge_status_t copy_view(type_bridge_byte_view_t value, char out[32]) {
  if (value.length >= 32u) return TYPE_BRIDGE_STATUS_RESOURCE_LIMIT;
  memcpy(out, value.data, value.length);
  out[value.length] = '\0';
  return TYPE_BRIDGE_STATUS_OK;
}

static int view_is(type_bridge_byte_view_t value, const char *expected) {
  return value.length == strlen(expected) && memcmp(value.data, expected, value.length) == 0;
}

static type_bridge_status_t capture_read_back(const type_bridge_pending_t *pending, read_back_t *out) {
  type_bridge_status_t status;
  const type_bridge_document_t *doc = NULL, *buyer = NULL, *item = NULL;
  type_bridge_byte_view_t value = {NULL, 0u};
  size_t count = 0u;
  CHECK(type_bridge_pending_document_count(pending, &count));
  if (count != 1u) return TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
  CHECK(type_bridge_pending_document(pending, 0u, &doc));
  CHECK(type_bridge_document_type(doc, &value));
  CHECK(copy_view(value, out->type));
  CHECK(type_bridge_document_attribute_string(doc, view("order-id"), 0u, &value));
  CHECK(copy_view(value, out->order_id));
  CHECK(type_bridge_document_role(doc, 0u, &buyer));
  CHECK(type_bridge_document_role(doc, 1u, &item));
  CHECK(type_bridge_document_type(buyer, &value));
  if (!view_is(value, "account")) return TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
  CHECK(type_bridge_document_type(item, &value));
  if (!view_is(value, "item")) return TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
  CHECK(type_bridge_document_attribute_string(buyer, view("account-id"), 0u, &value));
  CHECK(copy_view(value, out->buyer));
  CHECK(type_bridge_document_attribute_string(item, view("item-id"), 0u, &value));
  CHECK(copy_view(value, out->item));
  if (strcmp(out->type, "purchase") || strcmp(out->order_id, "R1") ||
      strcmp(out->buyer, "A2") || strcmp(out->item, "I2")) return TYPE_BRIDGE_STATUS_EXECUTION_FAILED;
done:
  return status;
}

static void print_read_back(const read_back_t *value) {
  printf("{\"type\":\"%s\",\"order_id\":\"%s\",\"buyer\":\"%s\",\"item\":\"%s\"}",
         value->type, value->order_id, value->buyer, value->item);
}

static type_bridge_status_t run_program(const suite_t *suite, const target_t *target,
                                        type_bridge_plan_t *const *plans, read_back_t *snapshot) {
  type_bridge_status_t status = TYPE_BRIDGE_STATUS_OK;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  size_t step, index;
  printf("{");
  for (step = 0u; step < suite->step_total; ++step) {
    type_bridge_staged_transaction_t *transaction = NULL;
    type_bridge_pending_t *pending[4] = {NULL, NULL, NULL, NULL};
    type_bridge_pending_t *discarded = NULL;
    uint32_t kind = suite->step_read[step] ? TYPE_BRIDGE_TRANSACTION_READ : TYPE_BRIDGE_TRANSACTION_WRITE;
    status = open_transaction(target, kind, &transaction, &diagnostics);
    /* Rollback discards the staged plans and keeps the transaction usable. */
    for (index = 0u; status == TYPE_BRIDGE_STATUS_OK && index < suite->discard_count[step]; ++index) {
      type_bridge_pending_free(&discarded);
      status = type_bridge_staged_transaction_stage(transaction, plans[suite->discard_first[step] + index],
                                                    &discarded, &diagnostics);
    }
    if (status == TYPE_BRIDGE_STATUS_OK && suite->discard_count[step] != 0u)
      status = type_bridge_staged_transaction_rollback(transaction);
    for (index = 0u; status == TYPE_BRIDGE_STATUS_OK && index < suite->step_count[step]; ++index)
      status = type_bridge_staged_transaction_stage(transaction, plans[suite->step_first[step] + index],
                                                    &pending[index], &diagnostics);
    if (status == TYPE_BRIDGE_STATUS_OK) {
      type_bridge_execution_failure_v1_t failure;
      status = type_bridge_staged_transaction_commit(transaction, &diagnostics);
      /* A rejected step stored nothing: a query rejection (EXECUTION_FAILED)
       * or a commit rejection (COMMIT_REJECTED, COMMIT_CONFLICT). */
      if ((status == TYPE_BRIDGE_STATUS_EXECUTION_FAILED ||
           status == TYPE_BRIDGE_STATUS_COMMIT_REJECTED ||
           status == TYPE_BRIDGE_STATUS_COMMIT_CONFLICT) &&
          typed_failure(diagnostics, &failure)) {
        print_failure(suite, step, &failure);
        status = TYPE_BRIDGE_STATUS_OK;
        goto next;
      }
    }
    if (status == TYPE_BRIDGE_STATUS_OK) {
      printf("%s\"%s\":{", step == 0u ? "" : ",", suite->steps[step]);
      for (index = 0u; status == TYPE_BRIDGE_STATUS_OK && index < suite->step_count[step]; ++index) {
        type_bridge_plan_answer_kind_t answer = TYPE_BRIDGE_PLAN_ANSWER_ROWS;
        uint64_t value = 0u;
        status = type_bridge_pending_answer(pending[index], &answer, &value);
        if (status == TYPE_BRIDGE_STATUS_OK && strcmp(NAMES[suite->step_first[step] + index], "read_back") == 0)
          status = capture_read_back(pending[index], snapshot);
        printf("%s\"%s\":[\"%s\",%llu]", index == 0u ? "" : ",",
               NAMES[suite->step_first[step] + index], answer_kind(answer), (unsigned long long)value);
      }
      printf("}");
    } else {
      fprintf(stderr, "step %s failed: status %d\n", suite->steps[step], (int)status);
    }
  next:
    type_bridge_staged_transaction_close(&transaction);
    type_bridge_pending_free(&discarded);
    for (index = 0u; index < 4u; ++index) type_bridge_pending_free(&pending[index]);
    (void)type_bridge_execution_diagnostics_close(&diagnostics);
    if (status != TYPE_BRIDGE_STATUS_OK) break;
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
  type_bridge_database_t *database = NULL;
  type_bridge_proxy_connection_t *proxy = NULL;
  type_bridge_plan_t *plans[PLAN_COUNT] = {NULL};
  read_back_t direct_snapshot = {0}, proxy_snapshot = {0};
  const char *database_name = env_or("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE", NULL);
  const char *endpoint = env_or("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT", NULL);
  const char *separator = "";
  const char *suite_name = env_or("TYPE_BRIDGE_SDK_WRITES_SUITE", "purchase");
  const suite_t *suite = NULL;
  size_t index;

  for (index = 0u; index < sizeof SUITES / sizeof SUITES[0]; ++index)
    if (strcmp(SUITES[index].name, suite_name) == 0) suite = &SUITES[index];
  if (suite == NULL) {
    fprintf(stderr, "unknown writes suite %s\n", suite_name);
    return 1;
  }
  CHECK(tb_writes_schema_package_open(&package, &package_diagnostics));
  CHECK(build_all(suite, package, plans));
  printf("{\"binding\":\"c\",\"plans\":{");
  for (index = suite->plan_first; index < suite->plan_first + suite->plan_count; ++index) {
    printf("%s\"%s\":\"", index == suite->plan_first ? "" : ",", NAMES[index]);
    if (!print_hex(plans[index])) {
      status = TYPE_BRIDGE_STATUS_PANIC;
      goto done;
    }
    printf("\"");
  }
  printf("}");
  if (strcmp(suite->name, "purchase") == 0) {
    type_bridge_canonical_bytes_t *explanation = NULL;
    type_bridge_byte_view_t view = {NULL, 0u};
    CHECK(type_bridge_plan_explain(plans[1], &explanation, &diagnostics));
    CHECK(type_bridge_canonical_bytes_view(explanation, &view));
    printf(",\"explanation\":");
    fwrite(view.data, 1u, view.length, stdout);
    CHECK(type_bridge_canonical_bytes_close(&explanation));
  }
  printf(",\"results\":{");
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
    CHECK(run_program(suite, &target, plans, &direct_snapshot));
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
    CHECK(run_program(suite, &target, plans, &proxy_snapshot));
  }
  printf("}");
  if (strcmp(suite->name, "purchase") == 0) {
    printf(",\"read_back\":{");
    if (database_name != NULL) { printf("\"direct\":"); print_read_back(&direct_snapshot); }
    if (endpoint != NULL) { printf("%s\"proxy\":", database_name != NULL ? "," : ""); print_read_back(&proxy_snapshot); }
    printf("}");
  }
  printf("}\n");

done:
  for (index = 0u; index < PLAN_COUNT; ++index) type_bridge_plan_free(&plans[index]);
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
