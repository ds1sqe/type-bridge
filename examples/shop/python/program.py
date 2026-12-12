"""The shop checkout of the `writes` SDK conformance suite, in Python.

A checkout takes a whole cart at once: every line must be in stock and the
account must cover the total, and then every stock, the balance and the
order lines change together. Read first and write later, and two buyers can
both see the last book; check in one query and write in the same query, and
the database decides. So a cart is one statement, and one statement is one
TypeQL query. If any check fails the match is empty, nothing is written,
and the statement counts 0 rows: check the answer.

Several statements staged in one transaction commit together, and each sees
the writes staged before it. A statement whose check fails does not stop the
others, so a check that must gate the whole cart belongs in the cart's own
statement.

When a live target is configured, the program runs the steps of
`tests/contracts/sdk_conformance/writes/shop/program.json` directly and over
the proxy, and prints one JSON report. The generated package is imported by
name, `shop_models` unless TYPE_BRIDGE_SDK_WRITES_PYTHON_PACKAGE names
another.
"""

from __future__ import annotations

import importlib
import json
import os
import sys
import threading
from collections.abc import Callable
from typing import Any

from type_bridge import TypeBridgeError

models: Any = importlib.import_module(
    os.environ.get("TYPE_BRIDGE_SDK_WRITES_PYTHON_PACKAGE", "shop_models")
)
Account, Item, OrderLine, plan = models.Account, models.Item, models.OrderLine, models.plan


def seed_accounts() -> Any:
    """Three accounts in one statement, counted."""
    rows = [("A1", 100), ("A2", 30), ("R1", 100)]
    return Account.insert(
        [Account.insert(account_id=key, balance=value) for key, value in rows]
    ).count()


def seed_items() -> Any:
    """Four items with a price and a stock in one statement, counted."""
    rows = [("pen", 3, 10), ("book", 40, 1), ("mug", 12, 5), ("lamp", 10, 1)]
    return Item.insert(
        [Item.insert(sku=key, price=cost, stock=count) for key, cost, count in rows]
    ).count()


# --8<-- [start:checkout]
def checkout(account_id: str, order_id: str, cart: list[tuple[str, int]]) -> Any:
    """The whole cart in one query: check every line and the total, then write."""
    lines = [(Item.get(sku).where(Item.stock >= quantity), quantity) for sku, quantity in cart]
    costs = [item.price * quantity for item, quantity in lines]
    total = sum(costs[1:], costs[0])
    # The buyer is matched first, so its match holds every check.
    buyer = Account.get(account_id).where(Account.balance >= total)
    return plan(
        buyer,
        *(item.set(stock=item.stock - quantity) for item, quantity in lines),
        buyer.set(balance=buyer.balance - total),
        *(
            OrderLine.insert(order_id=order_id, quantity=quantity, buyer=buyer, item=item)
            for item, quantity in lines
        ),
    ).count()


# --8<-- [end:checkout]


def balance_is(account_id: str, value: int) -> Callable[[], Any]:
    return lambda: Account.get(account_id).where(Account.balance == value).count()


def stock_is(sku: str, value: int) -> Callable[[], Any]:
    return lambda: Item.get(sku).where(Item.stock == value).count()


def lines() -> Any:
    return OrderLine.all().count()


def cart(account_id: str, order_id: str, *lines: tuple[str, int]) -> Callable[[], Any]:
    return lambda: checkout(account_id, order_id, list(lines))


STATEMENTS = {
    "seed_accounts": seed_accounts,
    "seed_items": seed_items,
    "checkout_a1": cart("A1", "O1", ("pen", 2), ("book", 1)),
    "a1_paid": balance_is("A1", 54),
    "book_sold_out": stock_is("book", 0),
    "pens_left": stock_is("pen", 8),
    "lines": lines,
    "checkout_a2": cart("A2", "O2", ("mug", 1), ("book", 1)),
    "checkout_short": cart("A2", "O3", ("mug", 3)),
    "mugs_kept": stock_is("mug", 5),
    "a2_kept": balance_is("A2", 30),
    "checkout_a2_mug": cart("A2", "O4", ("mug", 1)),
    "checkout_a2_pens": cart("A2", "O5", ("pen", 6)),
    "a2_spent": balance_is("A2", 0),
    "pens_final": stock_is("pen", 2),
    "mugs_final": stock_is("mug", 4),
    "race_lamp": cart("R1", "L1", ("lamp", 1)),
    "lamp_sold_out": stock_is("lamp", 0),
    "r1_paid_once": balance_is("R1", 90),
}
STEPS = {
    "seed": ("seed_accounts", "seed_items"),
    "checkout": ("checkout_a1",),
    "checked_out": ("a1_paid", "book_sold_out", "pens_left", "lines"),
    "sold_out": ("checkout_a2",),
    "short": ("checkout_short",),
    "unchanged": ("mugs_kept", "a2_kept", "lines"),
    "two_carts": ("checkout_a2_mug", "checkout_a2_pens"),
    "final": ("a2_spent", "pens_final", "mugs_final", "lines"),
    "race": ("race_lamp",),
    "raced": ("lamp_sold_out", "r1_paid_once", "lines"),
}
READS = {"checked_out", "unchanged", "final", "raced"}
# The race step: this many buyers commit its one statement at once.
BUYERS = 8
ATTEMPTS = 20


# --8<-- [start:stage]
def run(db: Any, kind: str, statements: dict[str, Any], names: tuple[str, ...]) -> dict[str, Any]:
    """Stage `names` in one transaction, commit once, and read their counts."""
    with db.write() if kind == "write" else db.read() as tx:
        pending = {name: tx.stage(statements[name]) for name in names}
    # The block committed; each answer is known only now.
    return {name: ["count", item.result()] for name, item in pending.items()}


# --8<-- [end:stage]


def lost_race(error: TypeBridgeError) -> bool:
    """True for a retry-safe conflict: another commit won and nothing was stored."""
    conflict = error.failure is not None and error.failure.reason == "conflict"
    return conflict and error.retry_safe


# --8<-- [start:race]
def race(db: Any, statement: Any) -> list[Any]:
    """BUYERS buyers commit `statement` at once; answer the sum of their counts.

    Each buyer stages the statement in its own transaction and waits until
    every buyer has staged, so the commits overlap. A buyer that loses the race
    gets a retry-safe conflict and nothing it staged is stored; it runs the
    whole transaction again on a fresh snapshot, where the lamp is gone.
    """
    ready = threading.Barrier(BUYERS, timeout=120)
    bought = [0] * BUYERS
    errors: list[BaseException] = []
    conflicts: list[int] = []

    def buyer(index: int) -> None:
        try:
            for attempt in range(ATTEMPTS):
                try:
                    with db.write() as tx:
                        pending = tx.stage(statement)
                        if attempt == 0:
                            ready.wait()
                    bought[index] = pending.result()
                    return
                except TypeBridgeError as error:
                    # A lost race is a typed conflict: CommitConflict at commit,
                    # or the same failure on a statement the commit was running.
                    if not lost_race(error) or attempt + 1 == ATTEMPTS:
                        raise
                    conflicts.append(index)
        except BaseException as error:  # reported by the main thread
            errors.append(error)
            ready.abort()

    threads = [threading.Thread(target=buyer, args=(index,)) for index in range(BUYERS)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    if errors:
        raise errors[0]
    # Diagnostic only: how many commits lost and were retried varies by run.
    print(f"race: {len(conflicts)} conflicts retried", file=sys.stderr)
    return ["count", sum(bought)]


# --8<-- [end:race]


def steps(db: Any, statements: dict[str, Any]) -> dict[str, Any]:
    """Run every step; the race step runs its statement once per buyer at once."""
    results: dict[str, Any] = {}
    for step, names in STEPS.items():
        if step == "race":
            (name,) = names
            results[step] = {name: race(db, statements[name])}
        else:
            kind = "read" if step in READS else "write"
            results[step] = run(db, kind, statements, names)
    return results


def plan_hex(statement: Any) -> str:
    """The statement's one plan, from the plan bytes accessor."""
    (plan_bytes,) = statement.plan_bytes()
    return plan_bytes.hex()


def main() -> int:
    statements = {name: build() for name, build in STATEMENTS.items()}
    report: dict[str, Any] = {
        "binding": "python",
        "plans": {name: plan_hex(statement) for name, statement in statements.items()},
        "results": {},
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
        report["results"]["direct"] = steps(models.connect(policy), statements)
    if endpoint:
        report["results"]["proxy"] = steps(models.connect_proxy(endpoint), statements)
    json.dump(report, sys.stdout, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
