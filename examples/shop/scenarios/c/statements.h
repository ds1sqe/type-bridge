#include <tb_writes/models.h>

static type_bridge_status_t buys_a_coke(type_bridge_plan_builder_t *plan, const char *buyer,
                                        tb_step_t *steps, size_t *count) {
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
                                            .buyer = account,
                                            .product = {.drink = coke},
                                            .seller = store};
  TRY(tb_writes_listing_set(plan, shelf, &take, &steps[0]));
  TRY(tb_writes_account_set(plan, account, &pay, &steps[1]));
  TRY(tb_writes_order_line_insert(plan, &purchase, &steps[2], &order));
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
