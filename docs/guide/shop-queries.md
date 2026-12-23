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
