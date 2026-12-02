#include <tb_writes/models.h>

typedef struct {
  tb_step_t pay, take, order;
} coke_purchase_t;

static type_bridge_status_t purchase_steps(type_bridge_plan_builder_t *plan, const char *buyer,
                                           int staged, coke_purchase_t *steps) {
  tb_writes_store_handle_t store;
  tb_writes_drink_handle_t coke;
  tb_writes_listing_handle_t shelf;
  tb_writes_account_handle_t account;
  tb_writes_order_line_handle_t order;
  TRY(tb_writes_store_get(plan, "b-bay", &store));
  TRY(tb_writes_drink_get(plan, "coke", &coke));
  TRY(tb_writes_listing_all(plan, &shelf));
  tb_writes_listing_plan_product_player_t product = {.drink = coke};
  TRY(tb_writes_listing_where(plan, &shelf, tb_writes_listing_links_seller(plan, shelf, store)));
  TRY(tb_writes_listing_where(plan, &shelf, tb_writes_listing_links_product(plan, shelf, product)));
  tb_integer_64_t stock = tb_writes_listing_plan_stock(plan, shelf);
  TRY(tb_writes_listing_where(plan, &shelf, tb_integer_64_gt(stock, tb_integer_64(0))));
  TRY(tb_writes_account_get(plan, buyer, &account));
  tb_integer_64_t balance = tb_writes_account_plan_balance(plan, account);
  tb_integer_64_t price = tb_writes_drink_plan_price(plan, coke);
  tb_writes_account_handle_t payer = account;
  TRY(tb_writes_account_where(plan, &account, tb_integer_64_ge(balance, price)));

  tb_writes_listing_set_t take = {
      .stock = tb_integer_64_sub(tb_writes_listing_plan_stock(plan, shelf), tb_integer_64(1))};
  tb_writes_account_set_t pay = {
      .balance = tb_integer_64_sub(tb_writes_account_plan_balance(plan, account), price)};
  char order_id[strlen(buyer) + sizeof("s-coke")];
  snprintf(order_id, sizeof(order_id), "%ss-coke", buyer);
  tb_writes_order_line_values_t purchase = {.order_id = order_id,
                                            .placed_at = "2026-12-02T09:00:00",
                                            .quantity = 1,
                                            .buyer = staged ? payer : account,
                                            .product = {.drink = coke},
                                            .seller = store};
  TRY(tb_writes_listing_set(plan, shelf, &take, &steps->take));
  TRY(tb_writes_account_set(plan, account, &pay, &steps->pay));
  TRY(tb_writes_order_line_insert(plan, &purchase, &steps->order, &order));
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t buys_a_coke(type_bridge_plan_builder_t *plan, const char *buyer,
                                        tb_step_t *steps, size_t *count) {
  coke_purchase_t purchase;
  TRY(purchase_steps(plan, buyer, 0, &purchase));
  steps[0] = purchase.take;
  steps[1] = purchase.pay;
  steps[2] = purchase.order;
  *count = 3;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t checks_out_a_coke(type_bridge_plan_builder_t *plan, const char *buyer,
                                              tb_step_t *steps, size_t *count) {
  coke_purchase_t purchase;
  TRY(purchase_steps(plan, buyer, 1, &purchase));
  steps[0] = purchase.pay;
  steps[1] = purchase.take;
  steps[2] = purchase.order;
  *count = 3;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t cancels_an_order(type_bridge_plan_builder_t *plan, const char *buyer,
                                            tb_step_t *steps, size_t *count) {
  char order_id[strlen(buyer) + sizeof("s-coke")];
  snprintf(order_id, sizeof(order_id), "%ss-coke", buyer);
  tb_writes_order_line_handle_t order;
  TRY(tb_writes_order_line_get(plan, order_id, &order));
  TRY(tb_writes_order_line_delete(plan, order, &steps[0]));
  *count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t takes_the_oldest_open_order(type_bridge_plan_builder_t *plan,
                                                         tb_step_t *steps, size_t *count) {
  tb_writes_order_line_handle_t order;
  uint32_t placed_at, ascending = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
  TRY(tb_writes_order_line_all(plan, &order));
  TRY(tb_writes_order_line_rows(plan, order, &steps[0]));
  TRY(type_bridge_plan_datetime_step_value(plan, tb_writes_order_line_plan_placed_at(plan, order),
                                           &placed_at));
  TRY(type_bridge_plan_step_sort(plan, steps[0], &placed_at, &ascending, 1, &steps[0]));
  TRY(type_bridge_plan_step_limit(plan, steps[0], 1, &steps[0]));
  TRY(tb_writes_order_line_delete(plan, order, &steps[1]));
  *count = 2;
  return TYPE_BRIDGE_STATUS_OK;
}
