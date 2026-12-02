from shop_models import Account, Drink, Listing, OrderLine, Store, plan


def buys_a_coke(buyer: str):
    coke = Drink.get("coke")
    store = Store.get("b-bay")
    shelf = Listing.where(Listing.seller == store, Listing.product == coke, Listing.stock > 0)
    account = Account.get(buyer).where(Account.balance >= coke.price)
    return plan(
        shelf.set(stock=shelf.stock - 1),
        account.set(balance=account.balance - coke.price),
        OrderLine.insert(
            order_id=f"{buyer}s-coke",
            placed_at="2026-12-02T09:00:00",
            quantity=1,
            buyer=account,
            product=coke,
            seller=store,
        ),
    )


def cancels_an_order(buyer: str):
    return OrderLine.get(f"{buyer}s-coke").delete()
