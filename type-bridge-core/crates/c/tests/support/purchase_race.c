/* The generated step purchase, bought and raced, live.
 *   purchase_race ADDRESS HTTP_PORT DATABASE USERNAME PASSWORD ROUNDS
 * The database holds item I1 (stock 1) and account A1, and for each round r
 * item R<r> (stock 1) and account B<r>. The purchase of I1 buys once, then
 * finds no stock (count 1, then 0). Each round, two connections stage the
 * purchase of R<r> and commit at once from two threads: one buys, and the
 * other's commit is a typed STC2 conflict after which its handle rolls back
 * and stays usable. Rounds repeat until a commit conflicts. */
#define _POSIX_C_SOURCE 200809L
#include <pthread.h>
#include <shop/models.h>
#include "step_checks.h"

typedef struct racer {
  type_bridge_database_t *database;
  pthread_barrier_t *barrier;
  char order[32], item[32], account[32];
  type_bridge_plan_builder_t *plan;
  type_bridge_staged_transaction_t *transaction;
  type_bridge_staged_step_t *staged;
  type_bridge_execution_diagnostics_t *diagnostics;
  type_bridge_status_t status;
  int64_t bought;
} racer_t;

/* Stage the purchase on the racer's own plan and write transaction: the item
 * loses one stock, the account pays its price, and the purchase links them. */
static type_bridge_status_t stage(racer_t *r) {
  type_bridge_status_t status;
  shop_item_handle_t item;
  shop_account_handle_t buyer;
  tb_step_t steps[4];
  type_bridge_plan_builder_t *p;
#define TRY(call) if ((status = (call)) != TYPE_BRIDGE_STATUS_OK) return status
  TRY(shop_plan_open(NULL, &r->plan, &r->diagnostics));
  p = r->plan;
  TRY(shop_item_get(p, r->item, &item));
  TRY(shop_item_where(p, &item, tb_integer_64_gt(shop_item_plan_stock(p, item), tb_integer_64(0))));
  TRY(shop_account_get(p, r->account, &buyer));
  TRY(shop_account_where(p, &buyer, tb_integer_64_ge(shop_account_plan_balance(p, buyer),
                                                     shop_item_plan_price(p, item))));
  TRY(shop_account_rows(p, buyer, &steps[0]));
  TRY(shop_item_set(p, item, &(shop_item_set_t){
      .stock = tb_integer_64_sub(shop_item_plan_stock(p, item), tb_integer_64(1))}, &steps[1]));
  TRY(shop_account_set(p, buyer, &(shop_account_set_t){
      .balance = tb_integer_64_sub(shop_account_plan_balance(p, buyer),
                                   shop_item_plan_price(p, item))}, &steps[2]));
  TRY(shop_purchase_insert(p, &(shop_purchase_values_t){
      .order_id = r->order, .has_order_id = true, .buyer = buyer, .item = item}, &steps[3], NULL));
  TRY(type_bridge_database_transaction(r->database, TYPE_BRIDGE_TRANSACTION_WRITE,
                                       &r->transaction, &r->diagnostics));
  TRY(type_bridge_staged_transaction_stage_step(r->transaction, p, steps, 4,
                                                TYPE_BRIDGE_PLAN_STEP_COUNT, &r->staged,
                                                &r->diagnostics));
#undef TRY
  return TYPE_BRIDGE_STATUS_OK;
}

/* Commit, then read how many purchases were bought. */
static type_bridge_status_t commit(racer_t *r) {
  type_bridge_rows_result_t *rows = NULL;
  type_bridge_status_t status = type_bridge_staged_transaction_commit(r->transaction, &r->diagnostics);
  if (status == TYPE_BRIDGE_STATUS_OK)
    status = type_bridge_staged_step_rows(r->staged, &rows, &r->diagnostics);
  if (status == TYPE_BRIDGE_STATUS_OK)
    status = type_bridge_rows_result_integer_64(rows, 0, 0, &r->bought, &r->diagnostics);
  type_bridge_rows_result_free(&rows);
  return status;
}

static void *race(void *argument) {
  racer_t *r = (racer_t *)argument;
  pthread_barrier_wait(r->barrier);
  r->status = commit(r);
  return NULL;
}

static void release(racer_t *r) {
  type_bridge_staged_step_free(&r->staged);
  type_bridge_staged_transaction_close(&r->transaction);
  type_bridge_plan_builder_free(&r->plan);
  type_bridge_execution_diagnostics_close(&r->diagnostics);
}

/* Buy `item` once on `database`; the count bought, or -1. */
static int64_t buy(type_bridge_database_t *database, const char *order, const char *item) {
  racer_t r;
  int64_t bought = -1;
  memset(&r, 0, sizeof(r));
  r.database = database;
  snprintf(r.order, sizeof(r.order), "%s", order);
  snprintf(r.item, sizeof(r.item), "%s", item);
  snprintf(r.account, sizeof(r.account), "A1");
  if (stage(&r) == TYPE_BRIDGE_STATUS_OK && commit(&r) == TYPE_BRIDGE_STATUS_OK) bought = r.bought;
  report(r.diagnostics);
  release(&r);
  return bought;
}

/* The loser's failure is a rejected STC2 commit conflict with a lock kind. */
static int is_stc2_conflict(type_bridge_execution_diagnostics_t *diagnostics, int round) {
  size_t count = 0u, index;
  int typed = 0;
  if (type_bridge_execution_diagnostics_count(diagnostics, &count) != TYPE_BRIDGE_STATUS_OK) return 0;
  for (index = 0u; index < count; ++index) {
    type_bridge_execution_failure_v1_t failure;
    if (type_bridge_execution_diagnostics_failure_get_v1(diagnostics, index, &failure) !=
        TYPE_BRIDGE_STATUS_OK)
      return 0;
    if (failure.outcome == TYPE_BRIDGE_FAILURE_OUTCOME_NONE) continue;
    if (failure.outcome != TYPE_BRIDGE_FAILURE_OUTCOME_REJECTED ||
        failure.phase != TYPE_BRIDGE_FAILURE_PHASE_COMMIT ||
        failure.reason != TYPE_BRIDGE_FAILURE_REASON_CONFLICT ||
        failure.lock_kind == TYPE_BRIDGE_FAILURE_LOCK_NONE || failure.retry_safe != 1u ||
        failure.code.length != 4u || memcmp(failure.code.data, "STC2", 4u) != 0)
      return 0;
    printf("race round %d: STC2 conflict, lock kind %u\n", round, (unsigned)failure.lock_kind);
    typed = 1;
  }
  return typed;
}

int main(int argc, char **argv) {
  int ok = 0, round, side, rounds, losers = 0;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_runtime_t *runtime = NULL;
  type_bridge_schema_package_t *package = NULL;
  type_bridge_database_t *databases[2] = {NULL, NULL};
  type_bridge_runtime_config_v1_t runtime_config;
  type_bridge_database_config_t config;
  racer_t racers[2];
  memset(racers, 0, sizeof(racers));
  if (argc != 7) return 2;
  rounds = atoi(argv[6]);

  memset(&runtime_config, 0, sizeof(runtime_config));
  runtime_config.struct_size = sizeof(runtime_config);
  runtime_config.version = TYPE_BRIDGE_RUNTIME_CONFIG_VERSION;
  runtime_config.worker_threads = 2u;
  CHECK(type_bridge_runtime_open_v1(&runtime_config, &runtime, &diagnostics));
  CHECK(shop_schema_package_open(&package, &diagnostics));
  memset(&config, 0, sizeof(config));
  config.struct_size = sizeof(config);
  config.version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION;
  config.address = view(argv[1]);
  config.http_port = (uint32_t)strtoul(argv[2], NULL, 10);
  config.database = view(argv[3]);
  config.username = view(argv[4]);
  config.password = view(argv[5]);
  config.tls_mode = TYPE_BRIDGE_TLS_DISABLED;
  for (side = 0; side < 2; ++side)
    CHECK(type_bridge_database_open(runtime, package, &config, NULL, &databases[side], &diagnostics));

  EXPECT(buy(databases[0], "O1", "I1") == 1);
  EXPECT(buy(databases[0], "O2", "I1") == 0);
  printf("purchase: bought 1, then 0\n");

  for (round = 0; round < rounds && losers == 0; ++round) {
    pthread_barrier_t barrier;
    pthread_t threads[2];
    int winners = 0;
    EXPECT(pthread_barrier_init(&barrier, NULL, 2u) == 0);
    for (side = 0; side < 2; ++side) {
      racers[side].database = databases[side];
      racers[side].barrier = &barrier;
      snprintf(racers[side].order, sizeof(racers[side].order), "O%d%c", round, 'a' + side);
      snprintf(racers[side].item, sizeof(racers[side].item), "R%d", round);
      snprintf(racers[side].account, sizeof(racers[side].account), "B%d", round);
      CHECK(stage(&racers[side]));
    }
    for (side = 0; side < 2; ++side)
      EXPECT(pthread_create(&threads[side], NULL, race, &racers[side]) == 0);
    for (side = 0; side < 2; ++side) EXPECT(pthread_join(threads[side], NULL) == 0);
    pthread_barrier_destroy(&barrier);
    for (side = 0; side < 2; ++side) {
      if (racers[side].status == TYPE_BRIDGE_STATUS_OK) {
        winners += racers[side].bought == 1;
      } else {
        report(racers[side].diagnostics);
        EXPECT(racers[side].status == TYPE_BRIDGE_STATUS_COMMIT_CONFLICT);
        EXPECT(is_stc2_conflict(racers[side].diagnostics, round));
        EXPECT(type_bridge_staged_transaction_rollback(racers[side].transaction) ==
               TYPE_BRIDGE_STATUS_OK);
        ++losers;
      }
    }
    for (side = 0; side < 2; ++side) {
      release(&racers[side]);
      memset(&racers[side], 0, sizeof(racers[side]));
    }
    EXPECT(winners == 1);
  }
  EXPECT(losers == 1);
  ok = 1;

cleanup:
  for (side = 0; side < 2; ++side) release(&racers[side]);
  for (side = 0; side < 2; ++side)
    if (databases[side]) ok &= type_bridge_database_close(&databases[side], &diagnostics) == TYPE_BRIDGE_STATUS_OK;
  if (package) ok &= type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK;
  if (runtime) ok &= type_bridge_runtime_close(&runtime, &diagnostics) == TYPE_BRIDGE_STATUS_OK;
  type_bridge_execution_diagnostics_close(&diagnostics);
  return ok ? 0 : 1;
}
