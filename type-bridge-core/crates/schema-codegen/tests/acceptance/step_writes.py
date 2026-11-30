"""Generated single writes and canonical relation create result types."""

from typing import assert_type

from input_models.models import (
    AlternateItem,
    AlternateItemRef,
    Basket,
    FinalItem,
    FinalItemRef,
    Item,
    ItemQuery,
    ItemRef,
    Purchase,
    PurchaseDecodedCreate,
    PurchaseRef,
    Sample,
    Sku,
    Stock,
)

from type_bridge import model_values as mv
from type_bridge import steps


def check_writes(value: int | mv.Integer, wire: bytes) -> None:
    item = Item.get("A")
    assert_type(item, ItemQuery[Item | None])
    # The stub admits a model argument. Authored validation rejects the binding at runtime.
    assert_type(Purchase(product=item), Purchase)
    assert_type(item.stock, Stock)
    assert_type(Item.stock, Stock)
    assert_type(Item.all().stock, mv.Many[Stock])
    assert_type(Item.all().stock * 2, mv.Many[mv.Integer])
    assert_type(2 * Item.all().stock, mv.Many[mv.Integer])
    assert_type(item.stock - 1, mv.Integer)
    assert_type(item.stock - Item.all().stock, mv.Many[mv.Integer])
    sample = Sample.all()
    assert_type(sample.amount + item.stock, mv.Many[mv.Decimal])
    assert_type(item.stock + sample.reading, mv.Many[mv.Double])
    assert_type(sample.span == Sample.span, steps.Condition)
    assert_type(sample.day <= Sample.day, steps.Condition)
    assert_type(Item.all().sku.contains(item.sku), steps.Condition)
    assert_type(Item.all().sku.length(), mv.Many[mv.Integer])
    purchase = Purchase.all()
    assert_type(Item.insert(sku="A", stock=1), steps.Inserted[Item])
    loaded = Item(sku="L", stock=1)
    assert_type(Item.put(sku="B", stock=loaded.stock), steps.WriteRows[Item])
    assert_type(Item.put(sku="B", stock=loaded.stock.value), steps.Inserted[Item])
    assert_type(Item.put(sku="B", stock=Item.all().stock), steps.WriteRows[Item])
    assert_type(Item.all().set(stock=Item.stock * 2), steps.WriteRows[Item])
    assert_type(Item.put(sku="A", stock=value), steps.WriteRows[Item])
    assert_type(Item.put(sku=Sku("A"), stock=value), steps.WriteRows[Item])
    assert_type(Item.insert(sku="B", stock=item.stock), steps.WriteRows[Item])
    assert_type(Purchase.insert(product=item), steps.WriteRows[Purchase])
    assert_type(Purchase.put(product=item), steps.WriteRows[Purchase])
    assert_type(item.set(stock=item.stock - 1), steps.WriteRows[Item])
    assert_type(item.set(stock=Item.stock + 1), steps.WriteRows[Item])
    assert_type(item.delete(), steps.WriteRows[Item])
    assert_type(purchase.link(product=item), steps.WriteRows[Purchase])
    assert_type(purchase.unlink(product=item), steps.WriteRows[Purchase])

    decoded = assert_type(Purchase.decode_create(wire), PurchaseDecodedCreate)
    assert_type(decoded.product, AlternateItemRef | FinalItemRef | ItemRef)
    assert_type(decoded.product.sku, Sku | None)
    assert_type(decoded.alternatives, list[AlternateItemRef | FinalItemRef | ItemRef])
    assert_type(decoded.encode_create(), bytes)
    snapshot = Purchase.decode_snapshot(wire)
    assert_type(snapshot.product, AlternateItem | FinalItem | Item)
    assert_type(Basket(entry=PurchaseRef.decode_reference(wire)), Basket)
    assert_type(Basket.decode_create(wire), Basket)
    assert_type(Basket.decode_create(wire).entry, Purchase | PurchaseRef | None)


def rejected(wire: bytes) -> None:
    assert_type(Basket.insert(), steps.Inserted[Basket])  # E: no_literal:reportAssertTypeFailure
    Item.insert(sku="A")  # E: insert_required:reportCallIssue
    Item.put(sku="A", stock="bad")  # E: put_domain:reportCallIssue,reportArgumentType
    Item.insert([Item(sku="A", stock=1)])  # E: bulk_unavailable:reportCallIssue
    Item.all().set(sku="other")  # E: key_update:reportCallIssue
    Item.all().set(stock=None)  # E: unset_unavailable:reportArgumentType
    Purchase.insert(product=Sample.all())  # E: insert_player:reportArgumentType
    Purchase.all().link(product=Sample.all())  # E: link_player:reportArgumentType
    Purchase.all().unlink(product=Item(sku="A", stock=1))  # E: unlink_instance:reportArgumentType
    many = Item.all()
    many.unknown()  # E: query_member:reportUnknownMemberType,reportAttributeAccessIssue
    Item.get("L").set(stock=many.stock)  # E: set_many_value:reportArgumentType
    Item.get("L").set(stock=many.stock * 2)  # E: set_many_computation:reportArgumentType
    many.set(stock=many.stock * 2)  # E: set_own_many:reportArgumentType
    if many.stock > "x":  # E: many_integer_domain:reportOperatorIssue
        pass
    ref = Purchase.decode_create(wire).product
    Purchase(product=ref)  # E: reference_is_not_complete:reportArgumentType
