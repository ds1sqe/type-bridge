"""The native step layer records the plan its builder calls stand for."""

from __future__ import annotations

import json
from pathlib import Path

import pytest
from type_bridge_core import (
    PlanAuthority,
    TypeBridgeError,
    _Step,
    _step_insert,
    _step_insert_many,
    _step_plan,
    _step_select,
    _StepProgram,
    _StepThing,
    _StepValue,
    plan_authority,
)

FIXTURE = json.loads(
    (Path(__file__).parents[2] / "fixtures" / "plan_builder" / "purchase.json").read_text()
)
ITEM = '{"kind":"entity","label":"item"}'
ACCOUNT = '{"kind":"entity","label":"account"}'
PURCHASE = '{"kind":"relation","label":"purchase"}'
BUYER = '{"declaring_relation":"purchase","label":"buyer"}'
ITEM_ROLE = '{"declaring_relation":"purchase","label":"item"}'


def _authority() -> PlanAuthority:
    return plan_authority(
        bytes.fromhex(FIXTURE["declared_hex"]), FIXTURE["scope"], FIXTURE["profile"]
    )


def _owns(owner: str, attribute: str) -> str:
    return json.dumps({"owner": json.loads(owner), "attribute": attribute})


def _text(value: str) -> _StepValue:
    return _StepValue.literal("string", value)


def _long(value: int) -> _StepValue:
    return _StepValue.literal("integer", value)


def step_purchase(order: str) -> _Step:
    """The design's purchase as three steps: take, charge, record."""
    item = _StepThing.get(ITEM, "item-id", _text("I1"))
    item = item.and_(item.field("stock").compare("greater", _long(0)))
    buyer = _StepThing.get(ACCOUNT, "account-id", _text("A1"))
    buyer = buyer.and_(item.field("price").compare("less_or_equal", buyer.field("balance")))
    take = item.set(
        [(_owns(ITEM, "stock"), _StepValue.arith("sub", item.field("stock"), _long(1)))]
    )
    charge = buyer.set(
        [
            (
                _owns(ACCOUNT, "balance"),
                _StepValue.arith("sub", buyer.field("balance"), item.field("price")),
            )
        ]
    )
    record, _ = _step_insert(
        PURCHASE,
        [(_owns(PURCHASE, "order-id"), _text(order))],
        [(BUYER, buyer), (ITEM_ROLE, item)],
    )
    return _step_plan([take, charge, record])


def test_the_counted_step_purchase_runs_its_stages_in_order() -> None:
    program = _StepProgram(step_purchase("O1").count(), _authority())
    [step] = json.loads(program.explain_json())["steps"]
    [statement] = step["plan"]["statements"]
    # The buyer is first mentioned by the charge, so it is matched after the
    # stock write, in a match of its own; each write runs once per row.
    stages = [
        part.split()[0]
        for part in statement.split("; ")
        if part.split()[0] in ("match", "update", "insert", "reduce")
    ]
    assert stages == ["match", "update", "match", "update", "insert", "reduce"], statement
    assert json.loads(program.result_json()) == {"kind": "count"}
    assert program.writes()


def test_a_step_program_explains_without_a_connection() -> None:
    explanation = json.loads(_StepProgram(step_purchase("O1").count(), _authority()).explain_json())
    [step] = explanation["steps"]
    [statement] = step["plan"]["statements"]
    # The server counts the written rows; no caller value is in the text.
    assert statement.endswith("reduce $PlanCount = count;")
    assert "O1" not in statement


def test_a_plan_authority_alone_refuses_a_statement_answering_models() -> None:
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(step_purchase("O1"), _authority())
    assert getattr(raised.value, "code", None) == "plan_returning_models_shape"


def test_get_by_a_field_that_is_no_key_counts_every_match() -> None:
    # TypeQL's `has` lookup answers every item of stock 1; fails if refused.
    step = _StepThing.get(ITEM, "stock", _long(1)).step().count()
    [plan] = json.loads(_StepProgram(step, _authority()).explain_json())["steps"]
    [statement] = plan["plan"]["statements"]
    assert "has stock" in statement
    assert statement.endswith("reduce $PlanCount = count;")


def test_identities_and_spellings_are_checked_at_once() -> None:
    with pytest.raises(TypeBridgeError) as raised:
        _StepThing.exact("not json")
    assert getattr(raised.value, "code", None) == "invalid_model_identity"
    with pytest.raises(TypeBridgeError):
        _long(1).compare("roughly", _long(2))


def test_a_collected_column_reaches_the_step_core_as_a_model_read_only_by_its_column() -> None:
    account = _StepThing.exact(ACCOUNT)
    purchase = _StepThing.exact(PURCHASE)
    purchase = purchase.and_(purchase.links(BUYER, account))
    collected = _step_select([("model", account), ("collect", purchase)]).limit(2)
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(collected, _authority())
    assert getattr(raised.value, "code", None) == "plan_returning_models_shape"
    twice = _step_select([("model", account), ("model", purchase), ("collect", purchase)])
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(twice, _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_collect_scope"


def test_a_step_program_explains_as_text_its_statements_in_order() -> None:
    program = _StepProgram(step_purchase("O1").count(), _authority())
    [step] = json.loads(program.explain_json())["steps"]
    assert program.explain_text() == "\n\n".join(step["plan"]["statements"])


def test_unset_removes_a_field_in_one_statement() -> None:
    item = _StepThing.get(ITEM, "item-id", _text("I1"))
    program = _StepProgram(item.unset([_owns(ITEM, "price")]).count(), _authority())
    [statement] = program.explain_text().split("\n\n")
    assert "delete" in statement and "price" in statement


def test_rows_hold_literals_alone_and_a_thing_is_only_a_function_argument() -> None:
    item = _StepThing.get(ITEM, "item-id", _text("I1"))
    read = _step_insert_many(ITEM, [([(_owns(ITEM, "stock"), item.field("stock"))], [])])
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(read, _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_rows_literal"
    rows = _step_insert_many(ITEM, [([(_owns(ITEM, "item-id"), _text("N1"))], [])])
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(rows.first(), _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_rows_alone"
    # Counted, the rows' statement ends in TypeDB's count of its rows.
    assert "reduce $PlanCount = count;" in _StepProgram(rows.count(), _authority()).explain_text()
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(_step_select([("value", _StepValue.thing(item))]), _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_thing_value"
