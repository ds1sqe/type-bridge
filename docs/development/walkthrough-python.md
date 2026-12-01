# Python walkthrough transcript calls

These are the recorded calls from the private Python conformance producer.
The walkthrough comparator verifies them alongside the shared plans,
statements and results in [Worked examples](../guide/worked-examples.md).


## purchase

<!-- walkthrough:purchase:call:python -->
```python
with Plan():
    item = Item.match("I1").where(Item.stock > 0)
    buyer = Account.match("A1")
    balance = buyer.balance
    buyer = buyer.where(balance >= item.price)
    item.set(stock=item.stock - 1)
    buyer.set(balance=buyer.balance - item.price)
    order = OrderLine.insert(order_id="O1", quantity=1, buyer=buyer, item=item)
```

## delete subtypes

<!-- walkthrough:delete_subtypes:call:python -->
```python
with Plan():
    gone = Document.subtypes().where(Document.status == "archived").delete_returning()
```

## bulk insert

<!-- walkthrough:bulk_insert:call:python -->
```python
with Plan():
    batch = Item.insert_many(Item.Values(sku=f"B{n}", price=3, stock=10) for n in range(10_000))
```

## insert

<!-- walkthrough:insert:call:python -->
```python
Item.manager(db).insert(Item(sku=Sku("M1"), price=Price(3), stock=Stock(5)))
```

## put

<!-- walkthrough:put:call:python -->
```python
Item.manager(db).put(Item(sku=Sku("M1"), price=Price(3), stock=Stock(6)))
```

## typed iid

<!-- walkthrough:typed_iid:call:python -->
```python
Item.manager(db).filter(iid=iid).all()
```

## filtered fetch

<!-- walkthrough:filtered_fetch:call:python -->
```python
Item.manager(db).filter(sku=Sku("M1")).all()
```

## update

<!-- walkthrough:update:call:python -->
```python
Item.manager(db).filter(iid=iid).update(Item(sku=Sku("M1"), price=Price(3), stock=Stock(8)))
```

## insert many

<!-- walkthrough:insert_many:call:python -->
```python
OrderLine.manager(db).insert_many([OrderLine(order_id=OrderId(key), quantity=Quantity(1), buyer=bought[0].buyer, item=bought[0].item) for key in ("L1", "L2")])
```

## delete returning

<!-- walkthrough:delete_returning:call:python -->
```python
Item.manager(db).delete_returning(updated[0])
```

## staged transaction

<!-- walkthrough:staged_transaction:call:python -->
```python
with Plan():
    new_account = Account.insert(account_id="A2", balance=20)
with Plan():
    new_item = Item.insert(sku="I2", price=4, stock=3)
with Plan():
    buyer = Account.match("A2")
    item = Item.match("I2")
    new_order = OrderLine.insert(order_id="O2", quantity=1, buyer=buyer, item=item)
with db.staged_transaction() as tx:
    pending = [tx.stage(plan) for plan in (new_account, new_item, new_order)]
```

## raw unchecked

<!-- walkthrough:raw_unchecked:call:python -->
```python
db.execute_query("match $x isa order-line; reduce $n = count;")
```
