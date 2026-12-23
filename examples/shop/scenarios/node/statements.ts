import { Account, Book, Drink, Item, Listing, OrderLine, Store, collect, optional, plan, select } from "./index.js";

function cokeAtBBay() {
  const coke = Drink.get("coke");
  const store = Store.get("b-bay");
  const shelf = Listing.where(
    Listing.seller.eq(store), Listing.product.eq(coke), Listing.stock.gt(0n),
  );
  return { coke, store, shelf };
}

export function buys_a_coke(buyer: string) {
  const { coke, store, shelf } = cokeAtBBay();
  const account = Account.get(buyer).where(Account.balance.ge(coke.price));
  // The buyer who can pay is matched first: every condition comes before
  // the first write. The insert's key order is free: its fields and players
  // follow the schema, so it sends the other SDKs' plan.
  return plan(
    account,
    shelf.set({ stock: shelf.stock.sub(1n) }),
    account.set({ balance: account.balance.sub(coke.price) }),
    OrderLine.insert({
      seller: store, buyer: account, product: coke,
      quantity: 1n, placedAt: "2026-12-02T09:00:00", orderId: `${buyer}s-coke`,
    }),
  );
}

export function cancels_an_order(buyer: string) {
  return OrderLine.get(`${buyer}s-coke`).delete();
}

export function checks_out_a_coke(buyer: string) {
  const { coke, store, shelf } = cokeAtBBay();
  const account = Account.get(buyer);
  const funded = account.where(Account.balance.ge(coke.price));
  return {
    before: [
      funded.set({ balance: funded.balance.sub(coke.price) }).one(),
      shelf.set({ stock: shelf.stock.sub(1n) }).one(),
    ],
    answer: OrderLine.insert({
      orderId: buyer + "s-coke", placedAt: "2026-12-02T09:00:00", quantity: 1n,
      buyer: account, product: coke, seller: store,
    }),
  };
}

export function takes_the_oldest_open_order(_packer: string) {
  return OrderLine.all().sort(OrderLine.placedAt).limit(1).delete();
}

export function clears_its_sold_out_shelf(store: string) {
  const item = Item.all();
  const shelf = Listing.where(
    Listing.seller.eq(Store.get(store)), Listing.stock.eq(0n), Listing.product.eq(item),
  );
  return shelf.sort(item.price).limit(2).delete();
}

export function what_the_stores_sell(_reader: string) {
  const store = Store.all();
  const shelf = Listing.where(Listing.seller.eq(store));
  const product = Item.where(Item.price.lt(25n));
  const item = product.where(shelf.product.eq(product));
  const sale = OrderLine.where(OrderLine.product.eq(item), OrderLine.seller.eq(store));
  const account = Account.all();
  const buyer = account.where(sale.buyer.eq(account));
  return { inventory: select(store, optional(item), collect(buyer)).sort(store.storeName, item.price) };
}

export function drops_unstocked_items(_actor: string) {
  const item = Item.all();
  const listing = Listing.all();
  return item.where(listing.product.eq(item).not()).delete();
}

export function lists_each_drink_dearer_than_a_cheap_one(store: string) {
  // One row per pair (dearer, cheap): the insert runs once per row.
  const cheap = Drink.where(Drink.price.lt(10n));
  const dearer = Drink.where(Drink.price.gt(cheap.price));
  return Listing.insert({ stock: 0n, product: dearer, seller: Store.get(store) });
}

export function lists_each_dearer_drink_once(store: string) {
  const cheap = Drink.where(Drink.price.lt(10n));
  const dearer = Drink.where(Drink.price.gt(cheap.price));
  const listed = Listing.insert({ stock: 0n, product: dearer, seller: Store.get(store) });
  return plan(dearer, select(dearer).distinct(), listed);
}

export function puts_a_coke_listing(store: string) {
  return Listing.put({ stock: 0n, product: Drink.get("coke"), seller: Store.get(store) });
}

export function gives_the_first_customer_a_bonus(_store: string) {
  // The sort key binds the opening date: an account without one is not a row.
  const first = Account.all().sort(Account.openedAt).limit(1);
  return first.set({ balance: first.balance.add(5n) });
}

export function adds_a_paperback(_author: string) {
  return Book.insert({ sku: "paperback", price: 9n, author: "Noor Vale" });
}
