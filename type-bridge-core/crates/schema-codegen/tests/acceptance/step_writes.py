"""Generated single writes and canonical relation create result types."""

from typing import assert_type

from input_models.models import (
    AlternateItem,
    AlternateItemRef,
    Basket,
    FinalItem,
    FinalItemRef,
    Item,
    ItemRef,
    Purchase,
    PurchaseDecodedCreate,
    PurchaseRef,
    Sample,
    Sku,
)

from type_bridge import steps


def check_writes(value: int | steps.IntegerExpr[object], wire: bytes) -> None:
    item = Item.get("A")
    purchase = Purchase.all()
    assert_type(Item.insert(sku="A", stock=1), steps.Inserted[Item])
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
    Item.insert(sku="A")  # E: insert_required:reportCallIssue
    Item.put(sku="A", stock="bad")  # E: put_domain:reportCallIssue,reportArgumentType
    Item.insert([Item(sku="A", stock=1)])  # E: bulk_unavailable:reportCallIssue
    Item.all().set(sku="other")  # E: key_update:reportCallIssue
    Item.all().set(stock=None)  # E: unset_unavailable:reportArgumentType
    Purchase.insert(product=Sample.all())  # E: insert_player:reportArgumentType
    Purchase.all().link(product=Sample.all())  # E: link_player:reportArgumentType
    Purchase.all().unlink(product=Item(sku="A", stock=1))  # E: unlink_instance:reportArgumentType
    ref = Purchase.decode_create(wire).product
    Purchase(product=ref)  # E: reference_is_not_complete:reportArgumentType
