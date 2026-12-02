#include <tb_writes/models.h>

static type_bridge_status_t alice_cannot_afford_a_coke(type_bridge_plan_builder_t *plan,
                                                       tb_step_t *steps, size_t *count) {
  tb_writes_store_handle_t store;
  tb_writes_drink_handle_t coke;
  tb_writes_listing_handle_t shelf;
  tb_writes_account_handle_t alice;
  tb_writes_order_line_handle_t order;
  TRY(tb_writes_store_get(plan, "b-bay", &store));
  TRY(tb_writes_drink_get(plan, "coke", &coke));
  TRY(tb_writes_listing_all(plan, &shelf));
  tb_writes_listing_plan_product_player_t product = {.drink = coke};
  TRY(tb_writes_listing_where(plan, &shelf, tb_writes_listing_links_seller(plan, shelf, store)));
  TRY(tb_writes_listing_where(plan, &shelf, tb_writes_listing_links_product(plan, shelf, product)));
  tb_integer_64_t stock = tb_writes_listing_plan_stock(plan, shelf);
  TRY(tb_writes_listing_where(plan, &shelf, tb_integer_64_gt(stock, tb_integer_64(0))));
  TRY(tb_writes_account_get(plan, "alice", &alice));
  tb_integer_64_t balance = tb_writes_account_plan_balance(plan, alice);
  tb_integer_64_t price = tb_writes_drink_plan_price(plan, coke);
  TRY(tb_writes_account_where(plan, &alice, tb_integer_64_ge(balance, price)));

  tb_writes_listing_set_t take = {
      .stock = tb_integer_64_sub(tb_writes_listing_plan_stock(plan, shelf), tb_integer_64(1))};
  tb_writes_account_set_t pay = {
      .balance = tb_integer_64_sub(tb_writes_account_plan_balance(plan, alice), price)};
  tb_writes_order_line_values_t purchase = {.order_id = "alices-coke",
                                            .placed_at = "2026-12-02T09:00:00",
                                            .quantity = 1,
                                            .buyer = alice,
                                            .product = {.drink = coke},
                                            .seller = store};
  TRY(tb_writes_listing_set(plan, shelf, &take, &steps[0]));
  TRY(tb_writes_account_set(plan, alice, &pay, &steps[1]));
  TRY(tb_writes_order_line_insert(plan, &purchase, &steps[2], &order));
  *count = 3;
  return TYPE_BRIDGE_STATUS_OK;
}
