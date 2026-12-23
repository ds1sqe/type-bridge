#include <tb_writes/models.h>

typedef struct {
  tb_step_t steps[4];
  size_t count;
  uint32_t shape;
} statement_t;

typedef struct {
  statement_t statements[3];
  size_t count;
  bool read_only;
} statements_t;

#define MODEL_ROWS(...)                                                                            \
  (statement_t) {                                                                                  \
    .steps = {__VA_ARGS__}, .count = sizeof((tb_step_t[]){__VA_ARGS__}) / sizeof(tb_step_t),       \
    .shape = TYPE_BRIDGE_PLAN_STEP_ROWS                                                            \
  }

static statement_t exactly_one(tb_step_t step) {
  return (statement_t){.steps = {step}, .count = 1, .shape = TYPE_BRIDGE_PLAN_STEP_ONE};
}

typedef struct {
  tb_step_t funded_rows, pay, take;
  tb_writes_account_handle_t account, funded;
  tb_writes_drink_handle_t coke;
  tb_writes_store_handle_t store;
} coke_at_b_bay_t;

static type_bridge_status_t coke_at_b_bay(type_bridge_plan_builder_t *plan, const char *buyer,
                                          coke_at_b_bay_t *shop) {
  tb_writes_store_handle_t store;
  tb_writes_drink_handle_t coke;
  tb_writes_listing_handle_t shelf;
  tb_writes_account_handle_t account;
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
  shop->account = account;
  TRY(tb_writes_account_where(plan, &account, tb_integer_64_ge(balance, price)));

  tb_writes_listing_set_t take = {
      .stock = tb_integer_64_sub(tb_writes_listing_plan_stock(plan, shelf), tb_integer_64(1))};
  // The payment reads the price with a new handle, as the other SDKs do:
  // reusing `price` would be the condition's variable.
  tb_writes_account_set_t pay = {
      .balance = tb_integer_64_sub(tb_writes_account_plan_balance(plan, account),
                                   tb_writes_drink_plan_price(plan, coke))};
  TRY(tb_writes_listing_set(plan, shelf, &take, &shop->take));
  TRY(tb_writes_account_set(plan, account, &pay, &shop->pay));
  shop->funded = account;
  TRY(tb_writes_account_rows(plan, account, &shop->funded_rows));
  shop->coke = coke;
  shop->store = store;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t write_order(type_bridge_plan_builder_t *plan, const char *buyer,
                                        tb_writes_account_handle_t account, coke_at_b_bay_t shop,
                                        tb_step_t *step) {
  char order_id[strlen(buyer) + sizeof("s-coke")];
  snprintf(order_id, sizeof(order_id), "%ss-coke", buyer);
  tb_writes_order_line_handle_t order;
  tb_writes_order_line_values_t purchase = {.order_id = order_id,
                                            .placed_at = "2026-12-02T09:00:00",
                                            .quantity = 1,
                                            .buyer = account,
                                            .product = {.drink = shop.coke},
                                            .seller = shop.store};
  return tb_writes_order_line_insert(plan, &purchase, step, &order);
}

static type_bridge_status_t buys_a_coke(type_bridge_plan_builder_t *plan, const char *buyer,
                                        statements_t *out) {
  coke_at_b_bay_t shop;
  tb_step_t order;
  TRY(coke_at_b_bay(plan, buyer, &shop));
  TRY(write_order(plan, buyer, shop.funded, shop, &order));
  /* The buyer who can pay is matched first: every condition comes before
     the first write. */
  out->statements[0] = MODEL_ROWS(shop.funded_rows, shop.take, shop.pay, order);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t checks_out_a_coke(type_bridge_plan_builder_t *plan, const char *buyer,
                                              statements_t *out) {
  coke_at_b_bay_t shop;
  tb_step_t order;
  TRY(coke_at_b_bay(plan, buyer, &shop));
  TRY(write_order(plan, buyer, shop.account, shop, &order));
  out->statements[0] = exactly_one(shop.pay);
  out->statements[1] = exactly_one(shop.take);
  out->statements[2] = MODEL_ROWS(order);
  out->count = 3;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t cancels_an_order(type_bridge_plan_builder_t *plan, const char *buyer,
                                             statements_t *out) {
  char order_id[strlen(buyer) + sizeof("s-coke")];
  snprintf(order_id, sizeof(order_id), "%ss-coke", buyer);
  tb_writes_order_line_handle_t order;
  TRY(tb_writes_order_line_get(plan, order_id, &order));
  tb_step_t cancel;
  TRY(tb_writes_order_line_delete(plan, order, &cancel));
  out->statements[0] = MODEL_ROWS(cancel);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t takes_the_oldest_open_order(type_bridge_plan_builder_t *plan,
                                                        const char *packer, statements_t *out) {
  (void)packer;
  tb_step_t oldest, claim;
  tb_writes_order_line_handle_t order;
  uint32_t placed_at, ascending = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
  TRY(tb_writes_order_line_all(plan, &order));
  TRY(tb_writes_order_line_rows(plan, order, &oldest));
  TRY(type_bridge_plan_datetime_step_value(plan, tb_writes_order_line_plan_placed_at(plan, order),
                                           &placed_at));
  TRY(type_bridge_plan_step_sort(plan, oldest, &placed_at, &ascending, 1, &oldest));
  TRY(type_bridge_plan_step_limit(plan, oldest, 1, &oldest));
  TRY(tb_writes_order_line_delete(plan, order, &claim));
  out->statements[0] = MODEL_ROWS(oldest, claim);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t what_the_stores_sell(type_bridge_plan_builder_t *plan,
                                                  const char *reader, statements_t *out) {
  (void)reader;
  tb_writes_store_handle_t store;
  tb_writes_listing_handle_t shelf;
  tb_writes_item_handle_t item;
  tb_writes_order_line_handle_t sale;
  tb_writes_account_handle_t buyer;
  TRY(tb_writes_store_all(plan, &store));
  TRY(tb_writes_listing_all(plan, &shelf));
  TRY(tb_writes_listing_where(plan, &shelf, tb_writes_listing_links_seller(plan, shelf, store)));
  TRY(tb_writes_item_all(plan, &item));
  TRY(tb_writes_item_where(plan, &item,
                           tb_integer_64_lt(tb_writes_item_plan_price(plan, item), tb_integer_64(25))));
  tb_writes_listing_plan_product_player_t listed = {.item = item};
  TRY(tb_writes_item_where(plan, &item, tb_writes_listing_links_product(plan, shelf, listed)));

  TRY(tb_writes_order_line_all(plan, &sale));
  tb_writes_order_line_plan_product_player_t sold = {.item = item};
  TRY(tb_writes_order_line_where(plan, &sale, tb_writes_order_line_links_product(plan, sale, sold)));
  TRY(tb_writes_order_line_where(plan, &sale, tb_writes_order_line_links_seller(plan, sale, store)));
  TRY(tb_writes_account_all(plan, &buyer));
  TRY(tb_writes_account_where(plan, &buyer, tb_writes_order_line_links_buyer(plan, sale, buyer)));

  const uint32_t kinds[] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL,
                            TYPE_BRIDGE_PLAN_STEP_COLUMN_OPTIONAL,
                            TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT};
  const uint32_t columns[] = {store.binding, item.binding, buyer.binding};
  const uint32_t directions[] = {TYPE_BRIDGE_PLAN_STEP_ASCENDING, TYPE_BRIDGE_PLAN_STEP_ASCENDING};
  uint32_t keys[2];
  tb_step_t inventory;
  TRY(type_bridge_plan_step_select(plan, kinds, columns, 3, &inventory));
  TRY(type_bridge_plan_string_step_value(plan, tb_writes_store_plan_store_name(plan, store), &keys[0]));
  TRY(type_bridge_plan_integer_64_step_value(plan, tb_writes_item_plan_price(plan, item), &keys[1]));
  TRY(type_bridge_plan_step_sort(plan, inventory, keys, directions, 2, &inventory));
  out->statements[0] = MODEL_ROWS(inventory);
  out->count = 1;
  out->read_only = true;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t drops_unstocked_items(type_bridge_plan_builder_t *plan,
                                                  const char *actor, statements_t *out) {
  (void)actor;
  tb_writes_item_handle_t item;
  tb_writes_listing_handle_t listing;
  TRY(tb_writes_item_all(plan, &item));
  TRY(tb_writes_listing_all(plan, &listing));
  tb_writes_listing_plan_product_player_t product = {.item = item};
  TRY(tb_writes_item_where(
      plan, &item,
      type_bridge_plan_step_not(plan, tb_writes_listing_links_product(plan, listing, product))));
  tb_step_t drop;
  TRY(tb_writes_item_delete(plan, item, &drop));
  out->statements[0] = MODEL_ROWS(drop);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t clears_its_sold_out_shelf(type_bridge_plan_builder_t *plan,
                                                      const char *store_name, statements_t *out) {
  tb_writes_item_handle_t item;
  tb_writes_store_handle_t store;
  tb_writes_listing_handle_t shelf;
  TRY(tb_writes_item_all(plan, &item));
  TRY(tb_writes_store_get(plan, store_name, &store));
  TRY(tb_writes_listing_all(plan, &shelf));
  tb_writes_listing_plan_product_player_t product = {.item = item};
  TRY(tb_writes_listing_where(plan, &shelf, tb_writes_listing_links_seller(plan, shelf, store)));
  TRY(tb_writes_listing_where(
      plan, &shelf, tb_integer_64_eq(tb_writes_listing_plan_stock(plan, shelf), tb_integer_64(0))));
  TRY(tb_writes_listing_where(plan, &shelf, tb_writes_listing_links_product(plan, shelf, product)));
  tb_step_t cheapest, clear;
  uint32_t price, ascending = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
  TRY(tb_writes_listing_rows(plan, shelf, &cheapest));
  TRY(type_bridge_plan_integer_64_step_value(plan, tb_writes_item_plan_price(plan, item), &price));
  TRY(type_bridge_plan_step_sort(plan, cheapest, &price, &ascending, 1, &cheapest));
  TRY(type_bridge_plan_step_limit(plan, cheapest, 2, &cheapest));
  TRY(tb_writes_listing_delete(plan, shelf, &clear));
  out->statements[0] = MODEL_ROWS(cheapest, clear);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t list_dearer_drinks(type_bridge_plan_builder_t *plan,
                                                const char *store_name, statements_t *out,
                                                int once) {
  tb_writes_drink_handle_t cheap, dearer;
  tb_writes_store_handle_t store;
  TRY(tb_writes_drink_all(plan, &cheap));
  TRY(tb_writes_drink_where(
      plan, &cheap, tb_integer_64_lt(tb_writes_drink_plan_price(plan, cheap), tb_integer_64(10))));
  TRY(tb_writes_drink_all(plan, &dearer));
  TRY(tb_writes_drink_where(plan, &dearer,
                            tb_integer_64_gt(tb_writes_drink_plan_price(plan, dearer),
                                             tb_writes_drink_plan_price(plan, cheap))));
  TRY(tb_writes_store_get(plan, store_name, &store));
  tb_writes_listing_values_t listing = {.stock = 0, .product = {.drink = dearer}, .seller = store};
  tb_step_t listed;
  TRY(tb_writes_listing_insert(plan, &listing, &listed, NULL));
  if (once) {
    tb_step_t pairs, selected, unique;
    uint32_t kind = TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL;
    TRY(tb_writes_drink_rows(plan, dearer, &pairs));
    TRY(type_bridge_plan_step_select(plan, &kind, &dearer.binding, 1, &selected));
    TRY(type_bridge_plan_step_distinct(plan, selected, &unique));
    out->statements[0] = MODEL_ROWS(pairs, unique, listed);
  } else {
    /* One insert per pair of drinks. */
    out->statements[0] = MODEL_ROWS(listed);
  }
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t lists_each_drink_dearer_than_a_cheap_one(
    type_bridge_plan_builder_t *plan, const char *store_name, statements_t *out) {
  return list_dearer_drinks(plan, store_name, out, 0);
}

static type_bridge_status_t lists_each_dearer_drink_once(type_bridge_plan_builder_t *plan,
                                                         const char *store_name, statements_t *out) {
  return list_dearer_drinks(plan, store_name, out, 1);
}

static type_bridge_status_t puts_a_coke_listing(type_bridge_plan_builder_t *plan,
                                                const char *store_name, statements_t *out) {
  tb_writes_drink_handle_t coke;
  tb_writes_store_handle_t store;
  TRY(tb_writes_drink_get(plan, "coke", &coke));
  TRY(tb_writes_store_get(plan, store_name, &store));
  tb_writes_listing_values_t listing = {.stock = 0, .product = {.drink = coke}, .seller = store};
  tb_step_t put;
  TRY(tb_writes_listing_put(plan, &listing, &put, NULL));
  out->statements[0] = MODEL_ROWS(put);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t gives_the_first_customer_a_bonus(type_bridge_plan_builder_t *plan,
                                                             const char *store_name,
                                                             statements_t *out) {
  (void)store_name;
  /* The sort key binds the opening date: an account without one is not a row. */
  tb_step_t first, bonus;
  tb_writes_account_handle_t account;
  uint32_t opened_at, ascending = TYPE_BRIDGE_PLAN_STEP_ASCENDING;
  TRY(tb_writes_account_all(plan, &account));
  TRY(tb_writes_account_rows(plan, account, &first));
  TRY(type_bridge_plan_datetime_step_value(plan, tb_writes_account_plan_opened_at(plan, account),
                                           &opened_at));
  TRY(type_bridge_plan_step_sort(plan, first, &opened_at, &ascending, 1, &first));
  TRY(type_bridge_plan_step_limit(plan, first, 1, &first));
  tb_writes_account_set_t raise = {
      .balance = tb_integer_64_add(tb_writes_account_plan_balance(plan, account), tb_integer_64(5))};
  TRY(tb_writes_account_set(plan, account, &raise, &bonus));
  out->statements[0] = MODEL_ROWS(first, bonus);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}

static type_bridge_status_t adds_a_paperback(type_bridge_plan_builder_t *plan, const char *author,
                                             statements_t *out) {
  (void)author;
  tb_writes_book_values_t book = {.sku = "paperback", .price = 9, .author = "Noor Vale"};
  tb_step_t insert;
  TRY(tb_writes_book_insert(plan, &book, &insert, NULL));
  out->statements[0] = MODEL_ROWS(insert);
  out->count = 1;
  return TYPE_BRIDGE_STATUS_OK;
}
