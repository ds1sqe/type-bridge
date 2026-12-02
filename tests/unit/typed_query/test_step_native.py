"""The native step layer records the plan its builder calls stand for."""

from __future__ import annotations

import json
from pathlib import Path

import pytest
from type_bridge_core import (
    PlanAuthority,
    TypeBridgeError,
    _PlanBuilderCore,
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


def recorded_purchase(order: str) -> bytes:
    """The same purchase recorded call by call, values bound in place: each
    comparison reads its own field, and the writes share theirs."""
    core = _PlanBuilderCore()
    item = core.subtypes(ITEM)
    key = core.field(item, _owns(ITEM, "item-id"))
    core.compare(
        ("binding", key), "equal", ("input", core.bind_value(item, "item-id", "string", "I1"))
    )
    stock = core.field(item, _owns(ITEM, "stock"))
    core.compare(
        ("binding", stock), "greater", ("input", core.bind_value(item, "stock", "integer", 0))
    )
    buyer = core.subtypes(ACCOUNT)
    account = core.field(buyer, _owns(ACCOUNT, "account-id"))
    core.compare(
        ("binding", account),
        "equal",
        ("input", core.bind_value(buyer, "account-id", "string", "A1")),
    )
    price = core.field(item, _owns(ITEM, "price"))
    balance = core.field(buyer, _owns(ACCOUNT, "balance"))
    core.compare(("binding", price), "less_or_equal", ("binding", balance))
    stock = core.field_value(item, _owns(ITEM, "stock"))
    one = core.bind_value(item, "stock", "integer", 1)
    taken = core.expr_arith(
        "sub", core.expr_operand(("binding", stock)), core.expr_operand(("input", one))
    )
    core.update(item, _owns(ITEM, "stock"), ("binding", core.let_value(item, "stock", taken)))
    balance = core.field_value(buyer, _owns(ACCOUNT, "balance"))
    price = core.field_value(item, _owns(ITEM, "price"))
    charged = core.expr_arith(
        "sub", core.expr_operand(("binding", balance)), core.expr_operand(("binding", price))
    )
    core.update(
        buyer, _owns(ACCOUNT, "balance"), ("binding", core.let_value(buyer, "balance", charged))
    )
    value = core.bind_value(item, "order-id", "string", order)
    order_id = core.let_value(item, "order-id", core.expr_operand(("input", value)))
    record = core.insert(PURCHASE)
    core.thing_field(record, _owns(PURCHASE, "order-id"), ("binding", order_id))
    core.thing_player(record, BUYER, buyer)
    core.thing_player(record, ITEM_ROLE, item)
    return core.build(_authority()).canonical_bytes()


def _without_write_projection(plan_bytes: bytes) -> dict[str, object]:
    """The plan without the `select; distinct` its writes run over.

    The step list keeps one row per distinct match of what the writes read;
    the native builder records the rest of the same calls.
    """
    plan = json.loads(plan_bytes)
    kinds = [stage["kind"] for stage in plan["pipeline"]]
    assert kinds[1:3] == ["select", "distinct"], kinds
    assert len(plan["pipeline"][1]["bindings"]) == 5
    plan["pipeline"] = [plan["pipeline"][0], *plan["pipeline"][3:]]
    projection = {"query.stage.select", "query.stage.distinct", "query.pipeline.write-projection"}
    plan["required_capabilities"] = [
        capability for capability in plan["required_capabilities"] if capability not in projection
    ]
    return plan


def test_the_counted_step_purchase_records_the_same_calls() -> None:
    program = _StepProgram(step_purchase("O1").count(), _authority())
    [plan] = program.plan_bytes()
    assert _without_write_projection(plan) == json.loads(recorded_purchase("O1"))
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


def test_get_requires_a_key_on_the_declared_type() -> None:
    step = _StepThing.get(ITEM, "stock", _long(1)).step().count()
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(step, _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_get_non_key"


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
    read = _step_insert_many(ITEM, [[(_owns(ITEM, "stock"), item.field("stock"))]])
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(read, _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_rows_literal"
    rows = _step_insert_many(ITEM, [[(_owns(ITEM, "item-id"), _text("N1"))]])
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(rows.count(), _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_rows_alone"
    with pytest.raises(TypeBridgeError) as raised:
        _StepProgram(_step_select([("value", _StepValue.thing(item))]), _authority())
    assert getattr(raised.value, "code", None) == "query_plan_step_thing_value"
