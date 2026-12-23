"""Buy two pens and the last book in a fresh local shop."""

import os
from contextlib import closing

from shop import Account, DirectConnectionPolicy, Item, OrderLine, connect, plan

from type_bridge.steps import StepConnection


def checkout(db: StepConnection) -> int:
    pen_qty, book_qty = 2, 1
    pens = Item.get("pen").where(Item.stock >= pen_qty)
    books = Item.get("book").where(Item.stock >= book_qty)
    cost = pens.price * pen_qty + books.price * book_qty
    buyer = Account.get("A1").where(Account.balance >= cost)

    cart = plan(
        buyer,  # Check both stocks and the full balance before the first update.
        pens.set(stock=pens.stock - pen_qty),
        books.set(stock=books.stock - book_qty),
        buyer.set(balance=buyer.balance - cost),
        OrderLine.insert(order_id="O1", quantity=pen_qty, buyer=buyer, item=pens),
        OrderLine.insert(order_id="O1", quantity=book_qty, buyer=buyer, item=books),
    ).count()
    return db.write(cart)


def main() -> None:
    policy = DirectConnectionPolicy(
        "localhost:1729",
        "typebridge-shop",
        username=os.environ["TYPEDB_USERNAME"],
        password=os.environ["TYPEDB_PASSWORD"],
    )
    with closing(connect(policy)) as db:
        with db.write() as tx:
            tx.stage(Account.insert(account_id="A1", balance=100))
            tx.stage(Item.insert(sku="pen", price=3, stock=10))
            tx.stage(Item.insert(sku="book", price=40, stock=1))

        print("Carts bought", checkout(db))
        print("Carts bought after sellout", checkout(db))
        balance = db.read(Account.get("A1").one()).balance
        pens = db.read(Item.get("pen").one()).stock
        books = db.read(Item.get("book").one()).stock
        assert balance is not None and pens is not None and books is not None
        print("Balance", balance.value)
        print("Pens left", pens.value)
        print("Books left", books.value)
        print("Order lines", db.read(OrderLine.all().count()))


if __name__ == "__main__":
    main()
