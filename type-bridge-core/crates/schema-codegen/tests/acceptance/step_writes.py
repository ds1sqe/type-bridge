"""Generated single writes and role-player types."""

from typing import assert_type

from input_models.models import (
    AlternateItem,
    Basket,
    FinalItem,
    Item,
    ItemQuery,
    ItemRef,
    KeyedMeter,
    Purchase,
    PurchaseRef,
    Sample,
    Sku,
    Stock,
)

from type_bridge import model_values as mv
from type_bridge import steps


def check_writes(value: int | mv.Integer, wire: bytes) -> None:
    item = Item.get("A")
    # A scan and a lookup both read one scalar per row.
    answers: ItemQuery[list[Item]] = item
    assert_type(answers.one(), steps.ReadPlan[Item])
    # The stub admits a model argument. Authored validation rejects the binding at runtime.
    assert_type(Purchase(product=item), Purchase)
    assert_type(item.stock, Stock)
    assert_type(Item.stock, Stock)
    assert_type(answers.stock, Stock)
    shelf = Item.all()
    assert_type(shelf.set(stock=shelf.stock - 1), steps.WriteRows[Item])
    assert_type(Item.get("L").set(stock=shelf.stock), steps.WriteRows[Item])
    assert_type(Item.get("L").set(stock=shelf.stock * 2), steps.WriteRows[Item])
    assert_type(shelf.set(stock=shelf.stock * 2), steps.WriteRows[Item])
    assert_type(Item.all().stock, Stock)
    assert_type(Item.all().stock * 2, mv.Integer)
    assert_type(2 * Item.all().stock, mv.Integer)
    assert_type(item.stock - 1, mv.Integer)
    assert_type(item.stock - Item.all().stock, mv.Integer)
    sample = Sample.all()
    assert_type(sample.amount + item.stock, mv.Decimal)
    assert_type(item.stock + sample.reading, mv.Double)
    assert_type(sample.span == Sample.span, steps.Condition)
    assert_type(sample.day <= Sample.day, steps.Condition)
    assert_type(Item.all().sku.contains(item.sku), steps.Condition)
    assert_type(Item.all().sku.length(), mv.Integer)
    purchase = Purchase.all()
    # A literal insert answers its rows, as TypeDB does; one() narrows.
    assert_type(Item.insert(sku="A", stock=1), steps.WriteRows[Item])
    assert_type(Item.insert(sku="A", stock=1).one(), steps.Plan[Item])
    assert_type(KeyedMeter.insert([KeyedMeter(stock=2)]), steps.WriteMany[KeyedMeter])
    assert_type(KeyedMeter.insert([KeyedMeter(stock=2)]).count(), steps.Plan[int])
    assert_type(KeyedMeter.put([]), steps.WriteMany[KeyedMeter])
    loaded = Item(sku="L", stock=1)
    # A loaded or read entity is written whole.
    assert_type(Item.put(loaded), steps.WriteRows[Item])
    assert_type(KeyedMeter.insert(KeyedMeter(stock=2)), steps.WriteRows[KeyedMeter])
    assert_type(Item.put(sku="B", stock=loaded.stock), steps.WriteRows[Item])
    assert_type(Item.put(sku="B", stock=loaded.stock.value), steps.WriteRows[Item])
    assert_type(Item.put(sku="B", stock=Item.all().stock), steps.WriteRows[Item])
    assert_type(Item.all().set(stock=Item.stock * 2), steps.WriteRows[Item])
    assert_type(Item.put(sku="A", stock=value), steps.WriteRows[Item])
    assert_type(Item.put(sku=Sku("A"), stock=value), steps.WriteRows[Item])
    assert_type(Item.insert(sku="B", stock=item.stock), steps.WriteRows[Item])
    assert_type(Purchase.insert(product=item), steps.WriteRows[Purchase])
    assert_type(Purchase.put(product=item), steps.WriteRows[Purchase])
    assert_type(Purchase.insert(product=loaded), steps.WriteRows[Purchase])
    assert_type(Purchase.put(product=loaded), steps.WriteRows[Purchase])
    row = Purchase(product=loaded)
    assert_type(Purchase.insert(row), steps.WriteRows[Purchase])
    assert_type(Purchase.put([row]), steps.WriteMany[Purchase])
    assert_type(Purchase.put_exact(row), steps.WriteRows[Purchase])
    assert_type(row.to_json(), str)
    record = assert_type(Purchase.from_json(row.to_json()), steps.Record[Purchase])
    assert_type(Purchase.insert(record), steps.WriteRows[Purchase])
    assert_type(Purchase.put_exact([record]), steps.WriteMany[Purchase])
    assert_type(item.set(stock=item.stock - 1), steps.WriteRows[Item])
    assert_type(item.set(stock=Item.stock + 1), steps.WriteRows[Item])
    assert_type(item.set(get_=None, stock=0), steps.WriteRows[Item])
    assert_type(purchase.set(code=None), steps.WriteRows[Purchase])
    assert_type(item.delete(), steps.WriteRows[Item])
    assert_type(purchase.link(product=item), steps.WriteRows[Purchase])
    assert_type(purchase.unlink(product=item), steps.WriteRows[Purchase])

    snapshot = Purchase.decode_snapshot(wire)
    assert_type(snapshot.product, AlternateItem | FinalItem | Item)
    assert_type(Basket(entry=PurchaseRef.decode_reference(wire)), Basket)


def rejected(wire: bytes) -> None:
    Item.insert(sku="A")  # E: insert_required:reportCallIssue
    Item.put(sku="A", stock="bad")  # E: put_domain:reportArgumentType
    Item.insert([Item(sku="A", stock=1)])  # E: multi_field_bulk:reportArgumentType
    KeyedMeter.put([Item(sku="A", stock=1)])  # E: bulk_model:reportCallIssue,reportArgumentType
    Item.all().set(sku="other")  # E: key_update:reportCallIssue
    Item.all().set(stock=None)  # E: required_field_clear:reportArgumentType
    Purchase.insert(product=Sample.all())  # E: insert_player:reportArgumentType
    Purchase.all().link(product=Sample.all())  # E: link_player:reportArgumentType
    Purchase.put(product=KeyedMeter(stock=1))  # E: unrelated_model:reportArgumentType
    other = Basket.from_json("{}")
    Purchase.insert(other)  # E: unrelated_record:reportCallIssue,reportArgumentType
    Purchase.all().link(product=Item(sku="A", stock=1))  # E: link_instance:reportArgumentType
    Purchase.all().unlink(product=Item(sku="A", stock=1))  # E: unlink_instance:reportArgumentType
    many = Item.all()
    many.unknown()  # E: query_member:reportUnknownMemberType,reportAttributeAccessIssue
    if many.stock > "x":  # E: many_integer_domain:reportOperatorIssue
        pass
    ref = ItemRef.decode_reference(wire)
    Purchase(product=ref)  # E: reference_is_not_complete:reportArgumentType
