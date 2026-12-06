from shop_models import Account, Drink, Item, Listing, OrderLine, Store, plan


def coke_at_b_bay():
    coke = Drink.get("coke")
    store = Store.get("b-bay")
    shelf = Listing.where(Listing.seller == store, Listing.product == coke, Listing.stock > 0)
    return coke, store, shelf


def buys_a_coke(buyer: str):
    coke, store, shelf = coke_at_b_bay()
    account = Account.get(buyer).where(Account.balance >= coke.price)
    # The buyer who can pay is matched first: every condition comes before
    # the first write.
    return plan(
        account,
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
    coke, store, shelf = coke_at_b_bay()
    account = Account.get(buyer)
    funded = account.where(Account.balance >= coke.price)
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


def takes_the_oldest_open_order(_packer: str):
    order = OrderLine.all()
    return order.sort(order.placed_at).limit(1).delete()


def clears_its_sold_out_shelf(store: str):
    item = Item.all()
    shelf = Listing.where(
        Listing.seller == Store.get(store), Listing.stock == 0, Listing.product == item
    )
    return shelf.sort(item.price).limit(2).delete()


def drops_unstocked_items(_actor: str):
    item = Item.all()
    listing = Listing.all()
    return item.where(~(listing.product == item)).delete()
