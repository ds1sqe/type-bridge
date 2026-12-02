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


def checks_out_a_coke(buyer: str):
    coke = Drink.get("coke")
    store = Store.get("b-bay")
    account = Account.get(buyer)
    funded = account.where(Account.balance >= coke.price)
    shelf = Listing.where(Listing.seller == store, Listing.product == coke, Listing.stock > 0)
    return (
        funded.set(balance=funded.balance - coke.price).one(),
        shelf.set(stock=shelf.stock - 1).one(),
        OrderLine.insert(
            order_id=f"{buyer}s-coke",
            placed_at="2026-12-02T09:00:00",
            quantity=1,
            buyer=account,
            product=coke,
            seller=store,
        ),
    )


def takes_the_oldest_open_order():
    order = OrderLine.all()
    return order.sort(order.placed_at).limit(1).delete()
