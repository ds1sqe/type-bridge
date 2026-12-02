from shop_models import Account, Drink, Listing, OrderLine, Store, plan


def alice_cannot_afford_a_coke():
    coke = Drink.get("coke")
    store = Store.get("b-bay")
    shelf = Listing.where(Listing.seller == store, Listing.product == coke, Listing.stock > 0)
    alice = Account.get("alice").where(Account.balance >= coke.price)
    return plan(
        shelf.set(stock=Listing.stock - 1),
        alice.set(balance=alice.balance - coke.price),
        OrderLine.insert(
            order_id="alices-coke",
            placed_at="2026-12-02T09:00:00",
            quantity=1,
            buyer=alice,
            product=coke,
            seller=store,
        ),
    )
