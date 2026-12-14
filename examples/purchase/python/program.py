"""The purchase program of the `writes` SDK conformance suite, in Python.

Every plan is a step statement of the generated package. When a live target
is configured, the program runs them directly and over the proxy: seed, stage
the purchase, a touch and a batch of 50 orders in one transaction, commit,
and read the state back; then the journeys (a put, an update answering rows,
an insert whose players it inserts, a delete) in one transaction, and a
second read; last, a block that stages a doctor and is discarded by an
exception, then a block that stages another doctor and commits. It prints
one JSON report.

The generated package (see `tests/contracts/sdk_conformance/writes/purchase`)
is imported by name, `purchase_models` unless TYPE_BRIDGE_SDK_WRITES_PYTHON_PACKAGE
names another.
"""

from __future__ import annotations

import importlib
import json
import os
import sys
from dataclasses import asdict
from typing import Any

from type_bridge import Failure, TypeBridgeError

models: Any = importlib.import_module(
    os.environ.get("TYPE_BRIDGE_SDK_WRITES_PYTHON_PACKAGE", "purchase_models")
)
Item, Account, Doctor, Purchase, plan = (
    models.Item,
    models.Account,
    models.Doctor,
    models.Purchase,
    models.plan,
)

BATCH_ORDERS = [f"B{number:02d}" for number in range(1, 51)]


def seed() -> Any:
    """One item in stock, one funded account and one on-call doctor."""
    return plan(
        Item.insert(item_id="I1", stock=1, price=40),
        Account.insert(account_id="A1", balance=100),
        Doctor.insert(name="D1", on_call=True),
    ).count()


# --8<-- [start:purchase]
def purchase() -> Any:
    """The purchase as one statement: take one item at its price, record the order."""
    item = Item.where(Item.item_id == "I1", Item.stock > 0)
    buyer = Account.where(Account.account_id == "A1", Account.balance >= item.price)
    # The buyer is matched first, so its match holds both checks; an empty
    # match writes nothing and counts 0.
    return plan(
        buyer,
        item.set(stock=item.stock - 1),
        buyer.set(balance=buyer.balance - item.price),
        Purchase.insert(order_id="O1", buyer=buyer, item=item),
    ).count()


# --8<-- [end:purchase]


def touch() -> Any:
    """Rewrite every doctor's on-call value with itself, taking its lock."""
    doctor = Doctor.all()
    return doctor.set(on_call=doctor.on_call).count()


def batch() -> Any:
    """Fifty orders of the item by the account, in one statement."""
    item = Item.where(Item.item_id == "I1")
    buyer = Account.where(Account.account_id == "A1")
    return Purchase.insert(
        [Purchase.insert(order_id=order, buyer=buyer, item=item) for order in BATCH_ORDERS]
    ).count()


def sold_out() -> Any:
    return Item.where(Item.item_id == "I1", Item.stock == 0).count()


def charged() -> Any:
    return Account.where(Account.account_id == "A1", Account.balance == 60).count()


def orders() -> Any:
    return Purchase.all().count()


def on_call() -> Any:
    return Doctor.where(Doctor.on_call == True).exists()  # noqa: E712 - a step condition


def put_doctor() -> Any:
    """Put a second doctor, off call: created, since none matches."""
    return Doctor.put(name="D2", on_call=False).count()


def returns() -> Any:
    """Put the second doctor on call; the write answers the doctor it updated."""
    return Doctor.where(Doctor.name == "D2").set(on_call=True)


def refer() -> Any:
    """A purchase whose players are the item and account this write inserts."""
    # Each binding is matched where the plan first mentions it: after the
    # inserts, so it finds the new item and account.
    return plan(
        Item.insert(item_id="I2", stock=3, price=10),
        Account.insert(account_id="A2", balance=50),
        Purchase.insert(
            order_id="R1",
            buyer=Account.where(Account.account_id == "A2"),
            item=Item.where(Item.item_id == "I2"),
        ),
    ).count()


def remove() -> Any:
    """Delete the first purchase."""
    return Purchase.where(Purchase.order_id == "O1").delete().count()


# --8<-- [start:read_back]
def read_back() -> Any:
    """Read the inserted purchase; the model carries both players."""
    return Purchase.where(Purchase.order_id == "R1")


# --8<-- [end:read_back]


def doctors_on_call() -> Any:
    return Doctor.where(Doctor.on_call == True).count()  # noqa: E712 - a step condition


def referred() -> Any:
    buyer = Account.where(Account.account_id == "A2")
    return Purchase.where(Purchase.order_id == "R1", Purchase.buyer == buyer).count()


def removed() -> Any:
    return Purchase.where(Purchase.order_id == "O1").exists()


def ghost() -> Any:
    """A third doctor, on call: staged in a block that an exception discards."""
    return Doctor.insert(name="D3", on_call=True).count()


def kept() -> Any:
    """A fourth doctor, off call: staged after the discarded block and committed."""
    return Doctor.insert(name="D4", on_call=False).count()


PURCHASE_STEPS = {
    "seed": ("seed",),
    "program": ("purchase", "touch", "batch"),
    "read": ("sold_out", "charged", "orders", "on_call"),
    "journeys": ("put_doctor", "returns", "refer", "remove"),
    "read_back": ("read_back",),
    "after": ("doctors_on_call", "referred", "removed"),
    "rollback": ("kept",),
}
# Statements a step stages in a block it discards before its own block.
PURCHASE_ROLLED_BACK = {"rollback": ("ghost",)}
PURCHASE_READS = {"read", "after", "read_back"}
PURCHASE_BUILDERS = {
    "seed": seed,
    "purchase": purchase,
    "touch": touch,
    "batch": batch,
    "sold_out": sold_out,
    "charged": charged,
    "orders": orders,
    "on_call": on_call,
    "put_doctor": put_doctor,
    "returns": returns,
    "refer": refer,
    "remove": remove,
    "read_back": read_back,
    "doctors_on_call": doctors_on_call,
    "referred": referred,
    "removed": removed,
    "ghost": ghost,
    "kept": kept,
}


def seed_doctor() -> Any:
    return Doctor.insert(name="D1", on_call=True).count()


def duplicate_doctor() -> Any:
    return Doctor.insert(name="D1", on_call=False).count()


def bought(buyer_id: str | None = None) -> Any:
    """Purchases, rushes included, and their buyers (`buyer_id` alone if given)."""
    buyer = Account.all() if buyer_id is None else Account.where(Account.account_id == buyer_id)
    return Purchase.where(Purchase.buyer == buyer).count()


def bought_exactly() -> Any:
    """Exact purchases and their buyers: no rush."""
    return Purchase.exact().where(Purchase.buyer == Account.all()).count()


# The suite a run reports: its steps, discarded statements, reads and builders.
SUITES: dict[str, tuple[dict[str, tuple[str, ...]], dict[str, tuple[str, ...]], set[str], Any]] = {
    "purchase": (PURCHASE_STEPS, PURCHASE_ROLLED_BACK, PURCHASE_READS, PURCHASE_BUILDERS),
    "constraints": (
        {"seed": ("seed_doctor",), "reject": ("duplicate_doctor",)},
        {},
        set(),
        {"seed_doctor": seed_doctor, "duplicate_doctor": duplicate_doctor},
    ),
    # The provider seeds O1 bought by A1 and R1, a rush (a purchase subtype),
    # bought by A2.
    "subtypes": (
        {"read": ("bought", "bought_by_a2", "bought_exactly")},
        {},
        {"read"},
        {
            "bought": bought,
            "bought_by_a2": lambda: bought("A2"),
            "bought_exactly": bought_exactly,
        },
    ),
}
STEPS, ROLLED_BACK, READS, BUILDERS = SUITES[
    os.environ.get("TYPE_BRIDGE_SDK_WRITES_SUITE", "purchase")
]


def answer(value: Any) -> list[Any]:
    """One answer as [kind, value]: rows report their count, exists 0 or 1."""
    if isinstance(value, bool):
        return ["exists", int(value)]
    if isinstance(value, int):
        return ["count", value]
    return ["rows", len(value)]


def failure(error: TypeBridgeError, value: Failure) -> list[Any]:
    """A rejected commit as ["failure", {phase, reason, code, retry_safe}]."""
    return [
        "failure",
        {
            "phase": value.phase,
            "reason": value.reason,
            "code": value.code,
            "retry_safe": error.retry_safe,
        },
    ]


class DiscardError(Exception):
    """Raised in a block to leave it without committing."""


def discard(db: Any, statements: dict[str, Any], names: tuple[str, ...]) -> None:
    """Stage `names` in a write block and leave it with an exception.

    The block rolls back: nothing is sent, and each staged result answers
    `transaction_rolled_back`.
    """
    if not names:
        return
    staged = []
    try:
        with db.write() as tx:
            staged = [tx.stage(statements[name]) for name in names]
            raise DiscardError
    except DiscardError:
        pass
    for item in staged:
        try:
            item.result()
        except TypeBridgeError as error:
            assert error.code == "transaction_rolled_back", error.code
        else:
            raise AssertionError("a discarded statement answered")


def run(
    db: Any,
    kind: str,
    statements: dict[str, Any],
    names: tuple[str, ...],
    snapshot: dict[str, Any],
) -> dict[str, Any]:
    """Stage `names` in one block, commit, and read their answers.

    A rejected commit answers every statement with its failure.
    """
    try:
        with db.write() if kind == "write" else db.read() as tx:
            pending = {name: tx.stage(statements[name]) for name in names}
    except TypeBridgeError as error:
        # A commit-phase rejection raises CommitRejected; one at query phase,
        # while the commit runs the staged statements, a TypeBridgeError. Both
        # carry the typed failure; any other error propagates.
        if error.failure is None:
            raise
        return {name: failure(error, error.failure) for name in names}
    if "read_back" in pending:
        (order,) = pending["read_back"].result()
        snapshot.update(
            type=json.loads(type(order).__type_id__)["label"],
            order_id=order.order_id.value,
            buyer=order.buyer.account_id.value,
            item=order.item.item_id.value,
        )
        assert snapshot == {"type": "purchase", "order_id": "R1", "buyer": "A2", "item": "I2"}
    return {name: answer(item.result()) for name, item in pending.items()}


def steps(db: Any, statements: dict[str, Any], snapshot: dict[str, Any]) -> dict[str, Any]:
    results: dict[str, Any] = {}
    for step, names in STEPS.items():
        discard(db, statements, ROLLED_BACK.get(step, ()))
        kind = "read" if step in READS else "write"
        results[step] = run(db, kind, statements, names, snapshot)
    return results


def plan_hex(statement: Any) -> list[str]:
    """The statement's plans in execution order, from the plan bytes accessor.

    A relation read runs two: the models, then their players.
    """
    return [plan_bytes.hex() for plan_bytes in statement.plan_bytes()]


def main() -> int:
    statements = {name: build() for name, build in BUILDERS.items()}
    report: dict[str, Any] = {
        "binding": "python",
        "plans": {name: plan_hex(statement) for name, statement in statements.items()},
        "results": {},
    }
    snapshots: dict[str, Any] = {}
    if "purchase" in statements:
        # The canonical explanation omits absent members.
        explanation = asdict(statements["purchase"].explain())
        report["explanation"] = {
            key: value for key, value in explanation.items() if value is not None
        }
    database = os.environ.get("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE")
    endpoint = os.environ.get("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT")
    if database:
        policy = models.DirectConnectionPolicy(
            os.environ.get("TYPEDB_ADDRESS", "localhost:1729"),
            database,
            os.environ.get("TYPEDB_USERNAME"),
            os.environ.get("TYPEDB_PASSWORD"),
            int(os.environ.get("TYPEDB_HTTP_PORT", "8000")),
        )
        snapshots["direct"] = {}
        report["results"]["direct"] = steps(models.connect(policy), statements, snapshots["direct"])
    if endpoint:
        snapshots["proxy"] = {}
        report["results"]["proxy"] = steps(
            models.connect_proxy(endpoint), statements, snapshots["proxy"]
        )
    if "read_back" in BUILDERS:
        report["read_back"] = snapshots
    json.dump(report, sys.stdout, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
