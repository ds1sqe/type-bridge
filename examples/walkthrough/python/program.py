"""A typed shop walkthrough; the runner owns schema setup and database cleanup."""

from __future__ import annotations

import json
import logging
import os
from typing import Any

from walkthrough_models import (
    Account,
    DirectConnectionPolicy,
    Document,
    Item,
    Memo,
    OrderLine,
    Report,
    connect,
    plan,
)

from type_bridge import debug
from type_bridge.steps import Plan


class Statements(logging.Handler):
    """Collect the documented provider TRACE events, which arrive asynchronously."""

    def __init__(self) -> None:
        super().__init__(level=5)
        self.events: list[dict[str, Any]] = []

    def emit(self, record: logging.LogRecord) -> None:
        event = json.loads(record.getMessage())
        if event.get("name") == "type_bridge.io.provider.statement":
            self.events.append(event["fields"])

    def finish(self) -> list[str]:
        debug.flush()
        events, self.events = self.events, []
        return [event["statement"] for event in events]


capture = Statements()
logger = logging.getLogger("type_bridge.io")
logger.setLevel(5)
logger.addHandler(capture)


def emit(name: str, step: str, value: object) -> None:
    print(json.dumps({"case": name, "step": step, "value": value}, sort_keys=True), flush=True)


def models(values: list[Any]) -> list[dict[str, Any]]:
    records = []
    for item in values:
        record = {"iid": str(item.iid), "deleted": item.deleted}
        if isinstance(item, Account):
            record.update(
                type="account",
                account_id=item.account_id.value,
                balance=item.balance.value if item.balance is not None else None,
            )
        elif isinstance(item, Item):
            record.update(
                type="item",
                sku=item.sku.value,
                price=item.price.value if item.price is not None else None,
                stock=item.stock.value if item.stock is not None else None,
            )
        elif isinstance(item, OrderLine):
            record.update(
                type="order-line",
                order_id=item.order_id.value if item.order_id is not None else None,
                quantity=item.quantity.value if item.quantity is not None else None,
                buyer={"type": "account", "iid": str(item.buyer.iid)} if item.buyer else None,
                item={"type": "item", "iid": str(item.item.iid)} if item.item else None,
            )
        else:
            assert isinstance(item, (Report, Memo))
            record.update(
                type="report" if isinstance(item, Report) else "memo",
                doc_id=item.doc_id.value,
                status=item.status.value,
            )
        records.append(record)
    return records


def plans(statements: tuple[Plan[Any], ...]) -> list[dict[str, Any]]:
    """Every plan the statements run, in order, without their transported rows."""
    shapes = [json.loads(plan) for statement in statements for plan in statement.plan_bytes()]
    for shape in shapes:
        shape.pop("given_rows", None)
    return shapes


def show(db: Any, name: str, call: str, *statements: Plan[Any], read: bool = False) -> list[Any]:
    """Print a case's plans, explanations and answers; return each statement's answer."""
    emit(name, "call", call)
    emit(name, "plan", plans(statements))
    explained = [str(statement.explain()) for statement in statements]
    emit(name, "explain", explained)
    with db.read() if read else db.write() as tx:
        pending = [tx.stage(statement) for statement in statements]
    assert capture.finish() == "\n\n".join(explained).split("\n\n")
    answers = [value.result() for value in pending]
    return answers


def main() -> None:
    db = connect(
        DirectConnectionPolicy(
            os.environ["TYPEDB_ADDRESS"],
            os.environ["TYPE_BRIDGE_WALKTHROUGH_DATABASE"],
            os.environ.get("TYPEDB_USERNAME"),
            os.environ.get("TYPEDB_PASSWORD"),
            int(os.environ["TYPEDB_HTTP_PORT"]),
        )
    )
    with db.write() as tx:
        tx.stage(Account.insert(account_id="A1", balance=10))
        tx.stage(Item.insert(sku="I1", price=3, stock=5))
        tx.stage(Report.insert(doc_id="R1", status="archived"))
        tx.stage(Memo.insert(doc_id="M1", status="archived"))
    capture.finish()

    item = Item.get("I1").where(Item.stock > 0)
    buyer = Account.get("A1").where(Account.balance >= item.price)
    purchase = plan(
        buyer,
        item.set(stock=item.stock - 1),
        buyer.set(balance=buyer.balance - item.price),
        OrderLine.insert(order_id="O1", quantity=1, buyer=buyer, item=item),
    )
    [bought] = show(
        db,
        "purchase",
        """item = Item.get("I1").where(Item.stock > 0)
buyer = Account.get("A1").where(Account.balance >= item.price)
bought = db.write(plan(
    buyer,
    item.set(stock=item.stock - 1),
    buyer.set(balance=buyer.balance - item.price),
    OrderLine.insert(order_id="O1", quantity=1, buyer=buyer, item=item),
))""",
        purchase,
    )
    emit("purchase", "models", models(bought))
    assert len(bought) == 1 and bought[0].order_id.value == "O1"

    [removed] = show(
        db,
        "delete_subtypes",
        'removed = db.write(Document.where(Document.status == "archived").delete())',
        Document.where(Document.status == "archived").delete(),
    )
    emit("delete_subtypes", "models", models(removed))
    assert {type(value) for value in removed} == {Report, Memo}
    assert all(value.deleted for value in removed)

    [items] = show(
        db,
        "bulk_insert",
        'items = db.write(Item.insert([Item(sku=f"B{n}", price=3, stock=10) for n in range(10_000)]))',
        Item.insert([Item(sku=f"B{n}", price=3, stock=10) for n in range(10_000)]),
    )
    emit("bulk_insert", "models", models(items))
    assert [item.sku.value for item in items] == [f"B{n}" for n in range(10_000)]

    [made] = show(
        db,
        "insert",
        'made = db.write(Item.insert(sku="M1", price=3, stock=5))',
        Item.insert(sku="M1", price=3, stock=5),
    )
    emit("insert", "models", models(made))
    iid = made[0].iid

    [_, put] = show(
        db,
        "put",
        """with db.write() as tx:
    tx.stage(Item.put(sku="M1"))
    updated = tx.stage(Item.get("M1").set(price=3, stock=6))
items = updated.result()""",
        Item.put(sku="M1"),
        Item.get("M1").set(price=3, stock=6),
    )
    emit("put", "models", models(put))

    [found] = show(
        db,
        "typed_iid",
        "items = db.read(Item.where(Item.iid == iid))",
        Item.where(Item.iid == iid),
        read=True,
    )
    emit("typed_iid", "models", models(found))
    assert len(found) == 1 and found[0].iid == iid

    [fetched] = show(
        db,
        "filtered_fetch",
        'items = db.read(Item.where(Item.sku == "M1"))',
        Item.where(Item.sku == "M1"),
        read=True,
    )
    emit("filtered_fetch", "models", models(fetched))

    [updated] = show(
        db,
        "update",
        "updated = db.write(Item.where(Item.iid == iid).set(price=3, stock=8))",
        Item.where(Item.iid == iid).set(price=3, stock=8),
    )
    emit("update", "models", models(updated))
    assert updated[0].stock.value == 8

    [lines] = show(
        db,
        "insert_many",
        """lines = db.write(OrderLine.insert([
    OrderLine.insert(order_id=key, quantity=1, buyer=Account.get("A1"), item=Item.get("I1"))
    for key in ("L1", "L2")
]))""",
        OrderLine.insert(
            [
                OrderLine.insert(
                    order_id=key, quantity=1, buyer=Account.get("A1"), item=Item.get("I1")
                )
                for key in ("L1", "L2")
            ]
        ),
    )
    emit("insert_many", "models", models(lines))

    [deleted] = show(
        db,
        "delete_returning",
        "deleted = db.write(Item.where(Item.iid == iid).delete())",
        Item.where(Item.iid == iid).delete(),
    )
    emit("delete_returning", "models", models(deleted))
    assert deleted[0].deleted

    staged = show(
        db,
        "staged_transaction",
        """with db.write() as tx:
    account = tx.stage(Account.insert(account_id="A2", balance=20))
    item = tx.stage(Item.insert(sku="I2", price=4, stock=3))
    order = tx.stage(OrderLine.insert(
        order_id="O2", quantity=1, buyer=Account.get("A2"), item=Item.get("I2")
    ))
answers = account.result() + item.result() + order.result()""",
        Account.insert(account_id="A2", balance=20),
        Item.insert(sku="I2", price=4, stock=3),
        OrderLine.insert(order_id="O2", quantity=1, buyer=Account.get("A2"), item=Item.get("I2")),
    )
    values = [model for answer in staged for model in answer]
    emit("staged_transaction", "models", models(values))
    order = values[-1]
    assert isinstance(order, OrderLine) and order.buyer is not None and order.item is not None

    query = "match $x isa order-line; reduce $n = count;"
    emit(
        "raw_unchecked",
        "call",
        'with db.raw_transaction("read") as tx:\n    answer = tx.execute_query("match $x isa order-line; reduce $n = count;")',
    )
    emit("raw_unchecked", "unchecked", "no plan, no hydration")
    with db.raw_transaction("read") as tx:
        emit("raw_unchecked", "raw", tx.execute_query(query))


if __name__ == "__main__":
    main()
