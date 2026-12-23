# Shop listings

A write runs once for every row that reaches it. A shop listing
makes the difference visible. Coke costs more than two cheaper
drinks. How many times should a store list it?

Use a disposable empty database with the
[shop schema](https://github.com/ds1sqe/type-bridge/blob/master/tests/contracts/sdk_conformance/writes/scenarios/schema/fragments/shelf.yaml).
The examples use `shop_models` as the generated Python package and
`db` as its connection. Run the blocks in order.

```python
from shop_models import Drink, Listing, Store, plan, select

db.write(Store.insert(store_name="night-owl"))
db.write(Drink.insert(sku="water", price=2, volume=500))
db.write(Drink.insert(sku="iced-tea", price=5, volume=500))
db.write(Drink.insert(sku="coke", price=19, volume=330))
```

## Stores and their buyers

B-bay lists three products. Jack bought the Coke. Nobody bought
the paperback, and Night Owl has yet to list its first item.

```python
from shop_models import Account, Book, Item, OrderLine, collect, optional

db.write(Store.insert(store_name="b-bay"))
db.write(Book.insert(sku="paperback", price=9, author="Noor Vale"))
db.write(Book.insert(sku="hardback", price=25, author="Noor Vale"))
db.write(Account.insert(account_id="jack", balance=81))

bay = Store.get("b-bay")
for sku in ("coke", "paperback", "hardback"):
    db.write(Listing.insert(stock=4, seller=bay, product=Item.get(sku)))

db.write(OrderLine.insert(
    order_id="jacks-coke",
    placed_at="2026-12-02T09:00:00",
    quantity=1,
    seller=bay,
    product=Drink.get("coke"),
    buyer=Account.get("jack"),
))
```

Read every store. Within a store, show products under 25, cheapest
first. For each product, show only the people who bought it **at
that store**. The sale must match both the product and its seller.

```python
store = Store.all()
shelf = Listing.where(Listing.seller == store)
item = Item.where(Item.price < 25)
item = item.where(shelf.product == item)
sale = OrderLine.where(OrderLine.product == item, OrderLine.seller == store)
buyer = Account.all()
buyer = buyer.where(sale.buyer == buyer)
inventory = select(store, optional(item), collect(buyer)).sort(store.store_name, item.price)
rows = db.read(inventory)
```

| Store | Item | Price | Buyers |
| --- | --- | ---: | --- |
| B-bay | Paperback by Noor Vale | 9 | `[]` |
| B-bay | Coke, 330 ml | 19 | Jack |
| Night Owl | `None` | | `[]` |

The paperback comes back as a `Book` with an author. The Coke is
a `Drink` with a volume. The hardback is right at the cutoff.
`optional(item)` keeps Night Owl in the result. `collect(buyer)`
gives the paperback an empty list.

To present one list per store, group the adjacent rows. The query
already put them in order. A missing item contributes no entry.

```python
from itertools import groupby

shelves = {}
for name, group in groupby(rows, key=lambda row: row[0].store_name.value):
    shelves[name] = [
        (product.sku.value, [customer.account_id.value for customer in customers])
        for _, product, customers in group if product is not None
    ]
assert shelves["b-bay"] == [("paperback", []), ("coke", ["jack"])]
assert shelves["night-owl"] == []
```

The application makes one `db.read` call. This schema and query
produce six native plans to retrieve the rows, models and collected
buyers. [Checkout](checkout.md) shows how to guard a mutation
with a single statement.

## One write per drink

Night Owl wants one listing for each drink that costs more than
some drink under 10. Three pairs qualify.

| Cheaper drink | Dearer drink |
| --- | --- |
| water | iced tea |
| water | Coke |
| iced tea | Coke |

Keep just the dearer drink, then remove duplicate rows before
inserting. Order matters here. Applying `distinct()` while both
drinks are in scope would keep all three pairs.

```python
cheap = Drink.where(Drink.price < 10)
dearer = Drink.where(Drink.price > cheap.price)
listed = Listing.insert(stock=0, product=dearer, seller=Store.get("night-owl"))
listings = db.write(plan(dearer, select(dearer).distinct(), listed))
assert len(listings) == 2
```

The write returns two listings. Night Owl has listed one Coke and
one iced tea at zero stock. `distinct()` compares the rows in this
statement. Running the statement again can insert two more listings.

See [what stays in scope](../reference/query-plan.md#select-and-distinct)
and the [four SDK programs](https://github.com/ds1sqe/type-bridge/tree/master/examples/shop/scenarios).
