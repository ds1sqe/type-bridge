import { Account, Drink, Listing, OrderLine, Store, plan } from "./index.js";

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
  return plan(
    shelf.set({ stock: shelf.stock.sub(1n) }),
    account.set({ balance: account.balance.sub(coke.price) }),
    OrderLine.insert({
      orderId: `${buyer}s-coke`, placedAt: "2026-12-02T09:00:00", quantity: 1n,
      buyer: account, product: coke, seller: store,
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
