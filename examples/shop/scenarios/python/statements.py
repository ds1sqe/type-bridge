from shop_models import (
    Account,
    Book,
    Drink,
    Item,
    Listing,
    OrderLine,
    Store,
    collect,
    optional,
    plan,
    select,
)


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
        shelf.set(stock=Listing.stock - 1),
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
        shelf.set(stock=Listing.stock - 1).one(),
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


def what_the_stores_sell(_reader: str):
    store = Store.all()
    shelf = Listing.where(Listing.seller == store)
    item = Item.where(Item.price < 25)
    item = item.where(shelf.product == item)
    sale = OrderLine.where(OrderLine.product == item, OrderLine.seller == store)
    buyer = Account.all()
    buyer = buyer.where(sale.buyer == buyer)
    return select(store, optional(item), collect(buyer)).sort(store.store_name, item.price)


def drops_unstocked_items(_actor: str):
    item = Item.all()
    listing = Listing.all()
    return item.where(~(listing.product == item)).delete()


def lists_each_drink_dearer_than_a_cheap_one(store: str):
    # One row per pair (dearer, cheap): the insert runs once per row.
    cheap = Drink.where(Drink.price < 10)
    dearer = Drink.where(Drink.price > cheap.price)
    return Listing.insert(stock=0, product=dearer, seller=Store.get(store))


def lists_each_dearer_drink_once(store: str):
    cheap = Drink.where(Drink.price < 10)
    dearer = Drink.where(Drink.price > cheap.price)
    listed = Listing.insert(stock=0, product=dearer, seller=Store.get(store))
    return plan(dearer, select(dearer).distinct(), listed)


def puts_a_coke_listing(store: str):
    return Listing.put(stock=0, product=Drink.get("coke"), seller=Store.get(store))


def gives_the_first_customer_a_bonus(_store: str):
    # The sort key binds the opening date: an account without one is not a row.
    account = Account.all()
    first = account.sort(account.opened_at).limit(1)
    return first.set(balance=Account.balance + 5)


def adds_a_paperback(_author: str):
    return Book.insert(sku="paperback", price=9, author="Noor Vale")
