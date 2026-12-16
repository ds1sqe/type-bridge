"""Python-built plans staged directly and over the proxy on a live TypeDB.

Needs its own fresh instance of the server crate's
`sdk_staged_fixture_serves_until_stopped` fixture in
TB_STAGED_BUILDER_FIXTURE_DIR, separate from the one
test_proxy_staged_transaction.py consumes: every purchase here needs
unbought stock.
"""

from __future__ import annotations

import json
import os
import threading
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pytest
from type_bridge_core import (
    PlanAuthority,
    ProxyConnection,
    PyDatabase,
    TypeBridgeError,
    _step_insert,
    _step_plan,
    _StepProgram,
    _StepThing,
    _StepValue,
    plan_authority,
)

from type_bridge.plan import Matched, Plan, PlanAnswer

FIXTURE_DIR = os.environ.get("TB_STAGED_BUILDER_FIXTURE_DIR")

pytestmark = [
    pytest.mark.integration,
    pytest.mark.proxy,
    pytest.mark.skipif(not FIXTURE_DIR, reason="requires TB_STAGED_BUILDER_FIXTURE_DIR"),
]


@pytest.fixture(scope="module")
def live() -> dict[str, Any]:
    assert FIXTURE_DIR is not None
    return json.loads((Path(FIXTURE_DIR) / "fixture.json").read_text())


def _connect(database: str) -> PyDatabase:
    return PyDatabase.connect(
        os.environ.get("TYPEDB_ADDRESS", "localhost:1730"),
        database,
        http_port=int(os.environ.get("TYPEDB_HTTP_PORT", "8000")),
    )


def _authority(live: dict[str, Any]) -> PlanAuthority:
    return plan_authority(
        bytes.fromhex(live["declared_hex"]), live["proxies"]["purchase"]["scope"], live["profile"]
    )


# The generated token shapes for the race schema.
def _model(kind: str, label: str) -> type[Any]:
    return type(label.title(), (), {"__type_id__": json.dumps({"kind": kind, "label": label})})


Item = _model("entity", "item")
Account = _model("entity", "account")
Purchase = _model("relation", "purchase")


@dataclass(frozen=True)
class _Token:
    owner: type[Any]
    fact: Mapping[str, object]


def _field(owner: type[Any], attribute: str) -> _Token:
    return _Token(owner, {"id": {"owner": json.loads(owner.__type_id__), "attribute": attribute}})


def _role(owner: type[Any], label: str) -> _Token:
    return _Token(owner, {"role": {"declaring_relation": "purchase", "label": label}})


def _purchase(authority: PlanAuthority, order: str) -> Plan:
    plan = Plan.builder()
    item = plan.exact(Item)
    buyer = plan.exact(Account)
    order_input = plan.input("order_id", "string")
    item_input = plan.input("item_id", "string")
    account_input = plan.input("account_id", "string")
    item_key = plan.field(item, _field(Item, "item-id"))
    buyer_key = plan.field(buyer, _field(Account, "account-id"))
    stock = plan.field(item, _field(Item, "stock"))
    price = plan.field(item, _field(Item, "price"))
    balance = plan.field(buyer, _field(Account, "balance"))
    plan.where(item_key.eq(item_input)).where(buyer_key.eq(account_input))
    plan.where(stock.gt(0)).where(balance.ge(price))
    plan.update(item, _field(Item, "stock"), plan.let("next_stock", stock - 1))
    plan.update(buyer, _field(Account, "balance"), plan.let("next_balance", balance - price))
    (
        plan.insert(Purchase)
        .field(_field(Purchase, "order-id"), order_input)
        .player(_role(Purchase, "buyer"), buyer)
        .player(_role(Purchase, "item"), item)
    )
    plan.row([order_input.value(order), item_input.value("I1"), account_input.value("A1")])
    return plan.build(authority)


def test_the_python_purchase_commits_directly_and_over_the_proxy(live: dict[str, Any]) -> None:
    authority = _authority(live)
    plans = [_purchase(authority, "O1"), _purchase(authority, "O2")]
    db = _connect(live["direct_database"])
    try:
        direct = db.staged_transaction()
        direct_answers = [direct.stage(plan) for plan in plans]
        direct.commit()
        connection = ProxyConnection.connect(authority, live["proxies"]["purchase"]["endpoint"])
        remote = connection.transaction()
        remote_answers = [remote.stage(plan) for plan in plans]
        with pytest.raises(TypeBridgeError, match="transaction_not_committed"):
            remote_answers[0].result()
        remote.commit()
        expected = [Matched(1), Matched(0)]
        assert [answer.result() for answer in direct_answers] == expected
        assert [answer.result() for answer in remote_answers] == expected
        direct.close()
        remote.close()
        with pytest.raises(TypeBridgeError, match="transaction_closed"):
            direct.stage(plans[0])
    finally:
        db.close()


def test_with_discards_on_an_exception_and_commits_on_a_clean_exit(live: dict[str, Any]) -> None:
    authority = _authority(live)
    db = _connect(live["proxies"]["lost_reply"]["database"])
    try:
        tx = db.staged_transaction()
        discarded = tx.stage(_purchase(authority, "O-discarded"))
        with pytest.raises(LookupError), tx:
            raise LookupError("abandon")
        # The exit closed it without committing.
        with pytest.raises(TypeBridgeError, match="transaction_closed"):
            discarded.result()
        with db.staged_transaction(commit_on_exit=False) as tx:
            kept = tx.stage(_purchase(authority, "O-uncommitted"))
        with pytest.raises(TypeBridgeError, match="transaction_closed"):
            kept.result()
        # Nothing was bought: the next purchase still finds the stock.
        with db.staged_transaction("write") as tx:
            bought = tx.stage(_purchase(authority, "O-after"))
        assert bought.result() == Matched(1)
    finally:
        db.close()


def test_a_read_transaction_refuses_a_write_plan(live: dict[str, Any]) -> None:
    db = _connect(live["direct_database"])
    try:
        tx = db.staged_transaction("read")
        with pytest.raises(TypeBridgeError, match="transaction_read_only"):
            tx.stage(_purchase(_authority(live), "O-read"))
        tx.close()
    finally:
        db.close()


def test_two_python_transactions_race_for_the_last_item_and_buy_once(
    live: dict[str, Any],
) -> None:
    authority = _authority(live)
    # The refused proxy's database is seeded, and no test here writes to it.
    db = _connect(live["proxies"]["refused"]["database"])
    outcomes: dict[str, PlanAnswer | BaseException] = {}
    barrier = threading.Barrier(2)

    def racer(order: str) -> None:
        tx = db.staged_transaction()
        answer = tx.stage(_purchase(authority, order))
        barrier.wait()
        try:
            tx.commit()
            outcomes[order] = answer.result()
        except Exception as error:  # noqa: BLE001 - the loser's typed failure is the outcome
            outcomes[order] = error
        finally:
            tx.close()

    try:
        threads = [threading.Thread(target=racer, args=(order,)) for order in ("R1", "R2")]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
    finally:
        db.close()
    bought = [outcome for outcome in outcomes.values() if outcome == Matched(1)]
    assert len(bought) == 1, f"exactly one racer buys: {outcomes!r}"
    for outcome in outcomes.values():
        if isinstance(outcome, BaseException):
            assert getattr(outcome, "code", None), f"the loser carries a typed code: {outcome!r}"
        else:
            assert isinstance(outcome, Matched)


def _stocked_items(authority: PlanAuthority) -> Plan:
    plan = Plan.builder()
    item = plan.exact(Item)
    plan.where(plan.field(item, _field(Item, "stock")).ge(0))
    plan.count()
    return plan.build(authority)


def test_the_authority_is_fetched_on_demand_and_builds_plans_without_a_package(
    live: dict[str, Any],
) -> None:
    declared = _authority(live)
    connection = ProxyConnection.connect(declared, live["proxies"]["purchase"]["endpoint"])
    fingerprint = connection.authority_fingerprint()
    downloaded = PlanAuthority.from_schema_authority(connection.schema_authority(), fingerprint)
    assert downloaded.authority_fingerprint == fingerprint
    built = _stocked_items(downloaded)
    assert built.canonical_bytes() == _stocked_items(declared).canonical_bytes()
    answers = []
    for plan in (_stocked_items(declared), built):
        with connection.transaction("read") as tx:
            answers.append(tx.stage(plan))
    assert answers[0].result() == answers[1].result()


# The native step layer: the design's purchase as three steps.
_ITEM_JSON, _ACCOUNT_JSON = Item.__type_id__, Account.__type_id__
_PURCHASE_JSON = Purchase.__type_id__


def _owns_json(owner: type[Any], attribute: str) -> str:
    return json.dumps({"owner": json.loads(owner.__type_id__), "attribute": attribute})


def _role_json(label: str) -> str:
    return json.dumps({"declaring_relation": "purchase", "label": label})


def _item(item_id: str) -> _StepThing:
    return _StepThing.get(_ITEM_JSON, "item-id", _StepValue.literal("string", item_id))


def _step_purchase(
    authority: PlanAuthority, order: str, item_id: str, account_id: str
) -> _StepProgram:
    item = _item(item_id)
    item = item.and_(item.field("stock").compare("greater", _StepValue.literal("integer", 0)))
    buyer = _StepThing.get(_ACCOUNT_JSON, "account-id", _StepValue.literal("string", account_id))
    buyer = buyer.and_(item.field("price").compare("less_or_equal", buyer.field("balance")))
    one = _StepValue.literal("integer", 1)
    take = item.set(
        [(_owns_json(Item, "stock"), _StepValue.arith("sub", item.field("stock"), one))]
    )
    charge = buyer.set(
        [
            (
                _owns_json(Account, "balance"),
                _StepValue.arith("sub", buyer.field("balance"), item.field("price")),
            )
        ]
    )
    record, _ = _step_insert(
        _PURCHASE_JSON,
        [(_owns_json(Purchase, "order-id"), _StepValue.literal("string", order))],
        [(_role_json("buyer"), buyer), (_role_json("item"), item)],
    )
    return _StepProgram(_step_plan([take, charge, record]).count(), authority)


def _sold_out(authority: PlanAuthority, item_id: str) -> _StepProgram:
    item = _item(item_id)
    item = item.and_(item.field("stock").compare("equal", _StepValue.literal("integer", 0)))
    return _StepProgram(item.step().count(), authority)


def test_the_step_purchase_explains_stages_and_fires_directly_and_over_the_proxy(
    live: dict[str, Any],
) -> None:
    authority = _authority(live)
    # Its own stock, so the builder purchases above leave it untouched.
    seed = 'insert $i isa item, has item-id "I-step", has stock 1, has price 40; $a isa account, has account-id "A-step", has balance 100;'
    first = _step_purchase(authority, "O-step-1", "I-step", "A-step")
    second = _step_purchase(authority, "O-step-2", "I-step", "A-step")
    [step] = json.loads(first.explain_json())["steps"]
    assert step["plan"]["statements"][0].endswith("reduce $PlanCount = count;")
    counted = [{"kind": "count", "value": 1}, {"kind": "count", "value": 0}]
    sold_out = {"kind": "count", "value": 1}

    db = _connect(live["direct_database"])
    proxied = _connect(live["proxies"]["purchase"]["database"])
    try:
        db.execute_query(seed, "write")
        proxied.execute_query(seed, "write")
        direct = db.staged_transaction()
        answers = [first.stage(direct), second.stage(direct)]
        direct.commit()
        assert [json.loads(answer.outcome_json()) for answer in answers] == counted
        read = db.staged_transaction("read")
        check = _sold_out(authority, "I-step").stage(read)
        read.commit()
        assert json.loads(check.outcome_json()) == sold_out
        direct.close()
        read.close()

        connection = ProxyConnection.connect(authority, live["proxies"]["purchase"]["endpoint"])
        remote = connection.transaction()
        answers = [first.stage(remote), second.stage(remote)]
        with pytest.raises(TypeBridgeError):
            answers[0].outcome_json()
        remote.commit()
        assert [json.loads(answer.outcome_json()) for answer in answers] == counted
        remote.close()
        with connection.transaction("read") as tx:
            check = _sold_out(authority, "I-step").stage(tx)
        assert json.loads(check.outcome_json()) == sold_out
    finally:
        db.close()
        proxied.close()
