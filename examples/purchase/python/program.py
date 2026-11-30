"""The purchase program of the `writes` SDK conformance suite, in Python.

It builds every plan from the generated package's tokens and authority,
then, when a live target is configured, runs the same program directly and
over the proxy: seed, stage the purchase, a touch and a batch of 50 orders in
one transaction, commit, and read the state back; then the journeys (a put,
an update answering rows, an insert whose players it inserts, a delete) in
one transaction, and a second read; last, a plan staged and rolled back
before another is staged and committed in the same transaction. It prints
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
    os.environ.get("TYPE_BRIDGE_SDK_WRITES_PYTHON_PACKAGE", "purchase_models") + "._legacy"
)
Count = models._adapters.Count
Documents = models._adapters.Documents
Exists = models._adapters.Exists
Matched = models._adapters.Matched
Plan = models._adapters.Plan
PlanAnswer = models._adapters.PlanAnswer
Rows = models._adapters.Rows
Database = models._adapters.Database
ProxyConnection = models._adapters.ProxyConnection
Item, Account, Doctor, Purchase = models.Item, models.Account, models.Doctor, models.Purchase

BATCH_ORDERS = [f"B{number:02d}" for number in range(1, 51)]


def seed(authority: Any) -> Plan:
    """One item in stock, one funded account and one on-call doctor."""
    plan = Plan.builder()
    item_id = plan.input("item_id", "string")
    stock = plan.input("stock", "integer")
    price = plan.input("price", "integer")
    account_id = plan.input("account_id", "string")
    balance = plan.input("balance", "integer")
    doctor = plan.input("doctor", "string")
    on_call = plan.input("on_call", "boolean")
    (
        plan.insert(Item)
        .field(Item.item_id, item_id)
        .field(Item.stock, stock)
        .field(Item.price, price)
    )
    plan.insert(Account).field(Account.account_id, account_id).field(Account.balance, balance)
    plan.insert(Doctor).field(Doctor.name, doctor).field(Doctor.on_call, on_call)
    plan.row(
        [
            item_id.value("I1"),
            stock.value(1),
            price.value(40),
            account_id.value("A1"),
            balance.value(100),
            doctor.value("D1"),
            on_call.value(True),
        ]
    )
    return plan.build(authority)


# --8<-- [start:purchase]
def purchase(authority: Any) -> Plan:
    """Take one item and its price, then record the order."""
    with Plan() as plan:
        item = Item.match(item_id="I1").where(Item.stock > 0)
        buyer = Account.match(account_id="A1").where(item.price <= Account.balance)
        item.set(stock=item.stock - 1)
        buyer.set(balance=buyer.balance - item.price)
        Purchase.insert(order_id="O1", buyer=buyer, item=item)
    return plan


# --8<-- [end:purchase]


def touch(authority: Any) -> Plan:
    """Rewrite every doctor's on-call value with itself, taking its lock."""
    with Plan() as plan:
        doctor = Doctor.match()
        doctor.set(on_call=doctor.on_call)
    return plan


def batch(authority: Any) -> Plan:
    """Fifty orders of the item by the account, one given row each."""
    plan = Plan.builder()
    item = plan.exact(Item)
    buyer = plan.exact(Account)
    order_input = plan.input("order_id", "string")
    plan.where(plan.field(item, Item.item_id).eq("I1"))
    plan.where(plan.field(buyer, Account.account_id).eq("A1"))
    (
        plan.insert(Purchase)
        .field(Purchase.order_id, order_input)
        .player(Purchase.buyer, buyer)
        .player(Purchase.item, item)
    )
    for order in BATCH_ORDERS:
        plan.row([order_input.value(order)])
    return plan.build(authority)


def sold_out(authority: Any) -> Plan:
    plan = Plan.builder()
    item = plan.exact(Item)
    plan.where(plan.field(item, Item.item_id).eq("I1"))
    plan.where(plan.field(item, Item.stock).eq(0))
    return plan.count().build(authority)


def charged(authority: Any) -> Plan:
    plan = Plan.builder()
    account = plan.exact(Account)
    plan.where(plan.field(account, Account.account_id).eq("A1"))
    plan.where(plan.field(account, Account.balance).eq(60))
    return plan.count().build(authority)


def orders(authority: Any) -> Plan:
    plan = Plan.builder()
    plan.exact(Purchase)
    return plan.count().build(authority)


def on_call(authority: Any) -> Plan:
    plan = Plan.builder()
    doctor = plan.exact(Doctor)
    plan.where(plan.field(doctor, Doctor.on_call).eq(True))
    return plan.exists().build(authority)


def put_doctor(authority: Any) -> Plan:
    """Put a second doctor, off call: created, since none matches."""
    plan = Plan.builder()
    plan.put(Doctor).field(Doctor.name, "D2").field(Doctor.on_call, False)
    return plan.build(authority)


def returns(authority: Any) -> Plan:
    """Put the second doctor on call and answer its name (`Write{returns}`)."""
    plan = Plan.builder()
    doctor = plan.exact(Doctor)
    name = plan.field(doctor, Doctor.name)
    plan.where(name.eq("D2"))
    plan.update(doctor, Doctor.on_call, True)
    return plan.returning([name]).build(authority)


def refer(authority: Any) -> Plan:
    """A purchase whose players are the item and account this write inserts."""
    plan = Plan.builder()
    item = plan.insert(Item).field(Item.item_id, "I2").field(Item.stock, 3).field(Item.price, 10)
    buyer = plan.insert(Account).field(Account.account_id, "A2").field(Account.balance, 50)
    (
        plan.insert(Purchase)
        .field(Purchase.order_id, "R1")
        .player(Purchase.buyer, buyer.thing())
        .player(Purchase.item, item.thing())
    )
    return plan.build(authority)


def remove(authority: Any) -> Plan:
    """Delete the first purchase."""
    plan = Plan.builder()
    order = plan.exact(Purchase)
    plan.where(plan.field(order, Purchase.order_id).eq("O1"))
    return plan.delete(order).build(authority)


# --8<-- [start:read_back]
def read_back(authority: Any) -> Plan:
    """Read the inserted purchase and both players from its committed answer."""
    plan = Plan.builder()  # PlanBuilder
    purchase = plan.exact(Purchase)  # PlanThing
    order_id = plan.input("order_id", "string")
    plan.where(plan.field(purchase, Purchase.order_id).eq(order_id))
    plan.fetch(purchase, [Purchase.buyer, Purchase.item])
    plan.row([order_id.value("R1")])
    return plan.build(authority)


# --8<-- [end:read_back]


def doctors_on_call(authority: Any) -> Plan:
    plan = Plan.builder()
    doctor = plan.exact(Doctor)
    plan.where(plan.field(doctor, Doctor.on_call).eq(True))
    return plan.count().build(authority)


def referred(authority: Any) -> Plan:
    plan = Plan.builder()
    order = plan.exact(Purchase)
    buyer = plan.exact(Account)
    plan.where(plan.field(order, Purchase.order_id).eq("R1"))
    plan.where(plan.field(buyer, Account.account_id).eq("A2"))
    plan.links(order, Purchase.buyer, buyer)
    return plan.count().build(authority)


def removed(authority: Any) -> Plan:
    plan = Plan.builder()
    order = plan.exact(Purchase)
    plan.where(plan.field(order, Purchase.order_id).eq("O1"))
    return plan.exists().build(authority)


def ghost(authority: Any) -> Plan:
    """A third doctor, on call: staged, then rolled back."""
    plan = Plan.builder()
    plan.insert(Doctor).field(Doctor.name, "D3").field(Doctor.on_call, True)
    return plan.build(authority)


def kept(authority: Any) -> Plan:
    """A fourth doctor, off call: staged after the rollback and committed."""
    plan = Plan.builder()
    plan.insert(Doctor).field(Doctor.name, "D4").field(Doctor.on_call, False)
    return plan.build(authority)


PURCHASE_STEPS = {
    "seed": ("seed",),
    "program": ("purchase", "touch", "batch"),
    "read": ("sold_out", "charged", "orders", "on_call"),
    "journeys": ("put_doctor", "returns", "refer", "remove"),
    "read_back": ("read_back",),
    "after": ("doctors_on_call", "referred", "removed"),
    "rollback": ("kept",),
}
# Plans a step stages and rolls back before staging its own.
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


def seed_doctor(authority: Any) -> Plan:
    with Plan() as plan:
        Doctor.insert(name="D1", on_call=True)
    return plan


def duplicate_doctor(authority: Any) -> Plan:
    with Plan() as plan:
        Doctor.insert(name="D1", on_call=False)
    return plan


def bought(authority: Any, buyer_id: str | None = None) -> Plan:
    """Purchases, rushes included, and their buyers (`buyer_id` alone if given)."""
    plan = Plan.builder()
    order = plan.subtypes(Purchase)
    buyer = plan.exact(Account)
    if buyer_id is not None:
        plan.where(plan.field(buyer, Account.account_id).eq(buyer_id))
    plan.links(order, Purchase.buyer, buyer)
    return plan.count().build(authority)


def bought_exactly(authority: Any) -> Plan:
    """Exact purchases and their buyers: no rush."""
    plan = Plan.builder()
    order = plan.exact(Purchase)
    buyer = plan.exact(Account)
    plan.links(order, Purchase.buyer, buyer)
    return plan.count().build(authority)


# The suite a run reports: its steps, rolled-back plans, reads and builders.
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
            "bought_by_a2": lambda authority: bought(authority, "A2"),
            "bought_exactly": bought_exactly,
        },
    ),
}
STEPS, ROLLED_BACK, READS, BUILDERS = SUITES[
    os.environ.get("TYPE_BRIDGE_SDK_WRITES_SUITE", "purchase")
]


def answer(value: PlanAnswer) -> list[Any]:
    """One answer as [kind, value]; rows report their count, exists 0 or 1."""
    match value:
        case Matched(count):
            return ["matched", count]
        case Count(count):
            return ["count", count]
        case Exists(exists):
            return ["exists", int(exists)]
        case Rows(rows):
            return ["rows", len(rows)]
        case Documents(documents):
            return ["documents", len(documents)]
    raise TypeError(f"unknown answer {value!r}")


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


def run(
    transaction: Any,
    plans: dict[str, Plan],
    names: tuple[str, ...],
    discarded: tuple[str, ...],
    snapshot: dict[str, Any],
) -> dict[str, Any]:
    """Stage `names` in one transaction, commit, and read their answers.

    `discarded` plans are staged first and rolled back; the transaction stays
    usable for `names`. A rejected commit answers every plan with its failure.
    """
    try:
        with transaction as tx:
            for name in discarded:
                tx.stage(plans[name])
            if discarded:
                tx.rollback()
            pending = {name: tx.stage(plans[name]) for name in names}
    except TypeBridgeError as error:
        # A commit-phase rejection raises CommitRejected; one at query phase,
        # while the commit runs the staged plans, a TypeBridgeError. Both
        # carry the typed failure; any other error propagates.
        if error.failure is None:
            raise
        return {name: failure(error, error.failure) for name in names}
    if "read_back" in pending:
        value = pending["read_back"].result()
        assert isinstance(value, Documents) and len(value.documents) == 1
        doc = value.documents[0]

        def scalar(attributes: Any, key: str) -> Any:
            value = attributes[key]
            return value[0] if isinstance(value, list) else value

        snapshot.update(
            type=doc["_type"],
            order_id=scalar(doc["attributes"], "order-id"),
            buyer=scalar(doc["_role_0_attributes"], "account-id"),
            item=scalar(doc["_role_1_attributes"], "item-id"),
        )
        assert doc["_role_0_type"] == "account" and doc["_role_1_type"] == "item"
        assert snapshot == {"type": "purchase", "order_id": "R1", "buyer": "A2", "item": "I2"}
    return {name: answer(item.result()) for name, item in pending.items()}


def main() -> int:
    import program_explicit

    authority = models.schema_authority()
    plans = {name: build(authority) for name, build in BUILDERS.items()}
    explicit = {
        "purchase": program_explicit.purchase(models, authority),
        "touch": program_explicit.touch(models, authority),
        "seed_doctor": program_explicit.doctor(models, authority, True),
        "duplicate_doctor": program_explicit.doctor(models, authority, False),
    }
    # Only a plan without caller values has one spelling: an explicit column
    # keeps the caller's name, while a bound value is a parameter named after
    # its attribute. The other explicit oracles only build.
    for name, oracle in explicit.items():
        if name == "touch" and name in plans:
            assert plans[name].canonical_bytes() == oracle.canonical_bytes(), name

    report: dict[str, Any] = {
        "binding": "python",
        "plans": {name: plan.canonical_bytes().hex() for name, plan in plans.items()},
        "results": {},
    }
    snapshots: dict[str, Any] = {}
    if "purchase" in plans:
        report["explanation"] = asdict(plans["purchase"].explain())
    database = os.environ.get("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE")
    endpoint = os.environ.get("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT")
    if database:
        db = Database(
            address=os.environ.get("TYPEDB_ADDRESS", "localhost:1729"),
            database=database,
            username=os.environ.get("TYPEDB_USERNAME"),
            password=os.environ.get("TYPEDB_PASSWORD"),
            http_port=int(os.environ.get("TYPEDB_HTTP_PORT", "8000")),
        )
        db.connect()
        try:
            snapshots["direct"] = {}
            report["results"]["direct"] = {
                step: run(
                    db.staged_transaction("read" if step in READS else "write"),
                    plans,
                    names,
                    ROLLED_BACK.get(step, ()),
                    snapshots["direct"],
                )
                for step, names in STEPS.items()
            }
        finally:
            db.close()
    if endpoint:
        proxy = ProxyConnection.connect(authority, endpoint)
        snapshots["proxy"] = {}
        report["results"]["proxy"] = {
            step: run(
                proxy.transaction("read" if step in READS else "write"),
                plans,
                names,
                ROLLED_BACK.get(step, ()),
                snapshots["proxy"],
            )
            for step, names in STEPS.items()
        }
    if "read_back" in BUILDERS:
        report["read_back"] = snapshots
    json.dump(report, sys.stdout, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
