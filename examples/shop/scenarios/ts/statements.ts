import { Account, Drink, Listing, OrderLine, Store, plan } from "./index.js";

export function alice_cannot_afford_a_coke() {
  const coke = Drink.get("coke");
  const store = Store.get("b-bay");
  const shelf = Listing.where(
    Listing.seller.eq(store), Listing.product.eq(coke), Listing.stock.gt(0n),
  );
  const alice = Account.get("alice").where(Account.balance.ge(coke.price));
  return plan(
    shelf.set({ stock: shelf.stock.sub(1n) }),
    alice.set({ balance: alice.balance.sub(coke.price) }),
    OrderLine.insert({
      orderId: "alices-coke", placedAt: "2026-12-02T09:00:00", quantity: 1n,
      buyer: alice, product: coke, seller: store,
    }),
  );
}
