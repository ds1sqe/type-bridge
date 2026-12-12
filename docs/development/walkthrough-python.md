# Python walkthrough transcript calls

These are the Python calls of the walkthrough program. The walkthrough
comparator verifies them alongside the shared plans, statements and results
in [Worked examples](../guide/worked-examples.md).


## purchase

<!-- walkthrough:purchase:call:python -->
```python
item = Item.get("I1").where(Item.stock > 0)
buyer = Account.get("A1").where(Account.balance >= item.price)
bought = db.write(plan(
    buyer,
    item.set(stock=item.stock - 1),
    buyer.set(balance=buyer.balance - item.price),
    OrderLine.insert(order_id="O1", quantity=1, buyer=buyer, item=item),
))
```

## delete subtypes

<!-- walkthrough:delete_subtypes:call:python -->
```python
removed = db.write(Document.where(Document.status == "archived").delete())
```

## bulk insert

<!-- walkthrough:bulk_insert:call:python -->
```python
items = db.write(Item.insert([Item(sku=f"B{n}", price=3, stock=10) for n in range(10_000)]))
```

## insert

<!-- walkthrough:insert:call:python -->
```python
made = db.write(Item.insert(sku="M1", price=3, stock=5))
```

## put

<!-- walkthrough:put:call:python -->
```python
with db.write() as tx:
    tx.stage(Item.put(sku="M1"))
    updated = tx.stage(Item.get("M1").set(price=3, stock=6))
items = updated.result()
```

## typed iid

<!-- walkthrough:typed_iid:call:python -->
```python
items = db.read(Item.where(Item.iid == iid))
```

## filtered fetch

<!-- walkthrough:filtered_fetch:call:python -->
```python
items = db.read(Item.where(Item.sku == "M1"))
```

## update

<!-- walkthrough:update:call:python -->
```python
updated = db.write(Item.where(Item.iid == iid).set(price=3, stock=8))
```

## insert many

<!-- walkthrough:insert_many:call:python -->
```python
lines = db.write(OrderLine.insert([
    OrderLine.insert(order_id=key, quantity=1, buyer=Account.get("A1"), item=Item.get("I1"))
    for key in ("L1", "L2")
]))
```

## delete returning

<!-- walkthrough:delete_returning:call:python -->
```python
deleted = db.write(Item.where(Item.iid == iid).delete())
```

## staged transaction

<!-- walkthrough:staged_transaction:call:python -->
```python
with db.write() as tx:
    account = tx.stage(Account.insert(account_id="A2", balance=20))
    item = tx.stage(Item.insert(sku="I2", price=4, stock=3))
    order = tx.stage(OrderLine.insert(
        order_id="O2", quantity=1, buyer=Account.get("A2"), item=Item.get("I2")
    ))
answers = account.result() + item.result() + order.result()
```

## raw unchecked

<!-- walkthrough:raw_unchecked:call:python -->
```python
with db.raw_transaction("read") as tx:
    answer = tx.execute_query("match $x isa order-line; reduce $n = count;")
```
