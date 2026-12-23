"""The Python plan builder forwards to the shared core builder."""

from __future__ import annotations

import json
from collections.abc import Mapping
from dataclasses import dataclass
from decimal import Decimal
from pathlib import Path
from typing import Any

import pytest
from type_bridge_core import PlanAuthority, TypeBridgeError, plan_authority

from type_bridge import Iid
from type_bridge import Plan as TopLevelPlan
from type_bridge.plan import (
    Count,
    Exists,
    Matched,
    Plan,
    PlanAnswer,
    PlanBuilder,
    PlanExpr,
    Rows,
    literal,
)

# Written and checked by the Rust test
# `python_purchase_fixture_is_the_rust_hand_built_purchase`: the Rust SDK's
# hand-built purchase and the declared schema it was built under.
FIXTURE = json.loads(
    (Path(__file__).parents[2] / "fixtures" / "plan_builder" / "purchase.json").read_text()
)


def _authority() -> PlanAuthority:
    return plan_authority(
        bytes.fromhex(FIXTURE["declared_hex"]), FIXTURE["scope"], FIXTURE["profile"]
    )


# The shapes a generated package's tokens carry (`Item`, `Item.stock`,
# `Purchase.buyer`).
class Item:
    __type_id__ = '{"kind":"entity","label":"item"}'


class Account:
    __type_id__ = '{"kind":"entity","label":"account"}'


class Purchase:
    __type_id__ = '{"kind":"relation","label":"purchase"}'


@dataclass(frozen=True)
class Token:
    owner: type[Any]
    fact: Mapping[str, object]


def field(owner: type[Any], attribute: str) -> Token:
    return Token(owner, {"id": {"owner": json.loads(owner.__type_id__), "attribute": attribute}})


def role(owner: type[Any], label: str) -> Token:
    relation = json.loads(owner.__type_id__)["label"]
    return Token(owner, {"role": {"declaring_relation": relation, "label": label}})


ITEM_ID, STOCK, PRICE = field(Item, "item-id"), field(Item, "stock"), field(Item, "price")
ACCOUNT_ID, BALANCE = field(Account, "account-id"), field(Account, "balance")
ORDER_ID = field(Purchase, "order-id")
BUYER, ITEM = role(Purchase, "buyer"), role(Purchase, "item")


def purchase(order: str, item_id: str, account_id: str) -> Plan:
    """The purchase as the guide writes it, in the Rust SDK's call order."""
    plan = Plan.builder()
    item = plan.exact(Item)
    buyer = plan.exact(Account)
    order_input = plan.input("order_id", "string")
    item_input = plan.input("item_id", "string")
    account_input = plan.input("account_id", "string")
    item_key = plan.field(item, ITEM_ID)
    buyer_key = plan.field(buyer, ACCOUNT_ID)
    stock = plan.field(item, STOCK)
    price = plan.field(item, PRICE)
    balance = plan.field(buyer, BALANCE)
    (
        plan.where(item_key.eq(item_input))
        .where(buyer_key.eq(account_input))
        .where(stock.gt(0))
        .where(balance.ge(price))
    )
    next_stock = plan.let("next_stock", stock - 1)
    next_balance = plan.let("next_balance", balance - price)
    plan.update(item, STOCK, next_stock).update(buyer, BALANCE, next_balance)
    (plan.insert(Purchase).field(ORDER_ID, order_input).player(BUYER, buyer).player(ITEM, item))
    plan.row([order_input.value(order), item_input.value(item_id), account_input.value(account_id)])
    return plan.build(_authority())


def test_the_python_purchase_equals_the_rust_hand_built_purchase_byte_for_byte() -> None:
    args = FIXTURE["purchase"]
    built = purchase(args["order"], args["item_id"], args["account_id"])
    assert built.canonical_bytes().hex() == FIXTURE["purchase_hex"]
    assert built.writes()
    assert len(built.fingerprint()) == 64
    assert isinstance(built, Plan) and TopLevelPlan is Plan
    other = purchase("O2", args["item_id"], args["account_id"])
    assert other.canonical_bytes().hex() != FIXTURE["purchase_hex"]


def _variables(plan: Plan) -> list[str]:
    program = json.loads(plan.canonical_bytes())
    return [binding["variable"] for binding in program["bindings"]]


def test_derived_names_follow_labels_and_take_a_suffix_on_collision() -> None:
    plan = PlanBuilder()
    left = plan.exact(Item)
    right = plan.exact(Item)
    left_stock = plan.field(left, STOCK)
    right_stock = plan.field(right, STOCK)
    # A read must connect its things.
    plan.where(left_stock.ge(right_stock))
    plan.returning([left_stock, right_stock])
    assert _variables(plan.build(_authority())) == ["item", "item_2", "item_stock", "item_2_stock"]


@pytest.mark.parametrize("terminal", ["rows", "count", "exists"])
def test_reads_answer_rows_count_or_exists_and_never_write(terminal: str) -> None:
    plan = PlanBuilder()
    item = plan.exact(Item)
    stock = plan.field(item, STOCK)
    plan.where(stock.ge(0))
    if terminal == "rows":
        plan.returning([item, stock])
    elif terminal == "count":
        plan.count()
    else:
        plan.exists()
    built = plan.build(_authority())
    assert not built.writes()


def test_expressions_and_typed_literals_build() -> None:
    plan = PlanBuilder()
    item = plan.exact(Item)
    stock = plan.field(item, STOCK)
    price = plan.field(item, PRICE)
    total = plan.let("total", PlanExpr.max(stock * price, literal("integer", 0)) % 7)
    plan.returning([total])
    assert "total" in _variables(plan.build(_authority()))


def test_untyped_caller_cannot_declare_long_input() -> None:
    plan = PlanBuilder()
    selector = json.loads('"long"')
    plan.input("quantity", selector)
    plan.count()
    with pytest.raises(TypeBridgeError) as raised:
        plan.build(_authority())
    assert raised.value.code == "query_builder_value_type"


def test_content_errors_surface_at_build_with_a_stable_code() -> None:
    plan = PlanBuilder()
    item = plan.exact(Item)
    plan.input("dup", "string")
    plan.input("dup", "string")
    plan.returning([item])
    with pytest.raises(TypeBridgeError) as raised:
        plan.build(_authority())
    assert getattr(raised.value, "code", None) == "query_plan_builder_duplicate_name"


def test_exists_on_a_write_is_refused_at_build() -> None:
    plan = PlanBuilder()
    item = plan.exact(Item)
    plan.delete(item).exists()
    with pytest.raises(TypeBridgeError) as raised:
        plan.build(_authority())
    assert getattr(raised.value, "code", None) == "query_plan_builder_write_operation"


def test_a_literal_of_the_wrong_host_type_is_refused_at_build() -> None:
    plan = PlanBuilder()
    item = plan.exact(Item)
    plan.where(plan.field(item, STOCK).gt(literal("integer", "zero")))
    with pytest.raises(TypeBridgeError):
        plan.build(_authority())


def test_handles_of_another_builder_and_foreign_tokens_raise_at_once() -> None:
    first, second = PlanBuilder(), PlanBuilder()
    item = first.exact(Item)
    with pytest.raises(TypeError):
        second.delete(item)
    with pytest.raises(TypeError):
        first.field(item, BALANCE)
    with pytest.raises(TypeError):
        first.exact(object)


def test_plan_answers_are_typed_values() -> None:
    assert Matched(1) == Matched(1)
    assert Matched(1) != Matched(0)
    assert Matched(1) != Count(1)
    assert isinstance(Exists(True), PlanAnswer)
    assert repr(Matched(2)) == "Matched(2)"
    assert repr(Exists(False)) == "Exists(False)"
    assert Rows([{"a": 1}]) == Rows([{"a": 1}])
    match Count(3):
        case Count(n):
            assert n == 3
        case _:
            pytest.fail("Count did not match")


@pytest.mark.parametrize("required", [False, True])
def test_fetch_bytes_equal_the_core_builder(required: bool) -> None:
    plan = Plan.builder()
    purchase = plan.exact(Purchase)
    key = plan.field(purchase, ORDER_ID)
    order = plan.input("order_id", "string")
    plan.where(key.eq(order)).links(purchase, BUYER, plan.exact(Account))
    if required:
        plan.links(purchase, ITEM, plan.exact(Item))
    plan.fetch(purchase, [BUYER, ITEM])
    plan.row([order.value("O1")])
    expected = FIXTURE["read_back_hex" if required else "read_back_optional_hex"]
    assert plan.build(_authority()).canonical_bytes().hex() == expected


@pytest.mark.parametrize("required", [False, True])
def test_fetch_refuses_a_legacy_role_flag(required: bool) -> None:
    plan = Plan.builder()
    purchase = plan.exact(Purchase)
    with pytest.raises(TypeError, match="generated role tokens"):
        plan.fetch(purchase, [(ITEM, required)])  # pyright: ignore[reportArgumentType]


@pytest.mark.parametrize("terminal", ["returning", "count", "exists", "fetch"])
@pytest.mark.parametrize("fetch_first", [False, True])
def test_fetch_terminal_errors_surface_from_the_core(terminal: str, fetch_first: bool) -> None:
    plan = Plan.builder()
    thing = plan.exact(Purchase)
    if fetch_first:
        plan.fetch(thing)
    if terminal == "fetch":
        plan.fetch(thing)
    elif terminal == "returning":
        plan.returning([])
    elif terminal == "count":
        plan.count()
    else:
        plan.exists()
    if not fetch_first:
        plan.fetch(thing)
    with pytest.raises(TypeBridgeError) as caught:
        plan.build(_authority())
    expected = "fetch_once" if terminal == "fetch" else "terminal_conflict"
    assert caught.value.code == f"query_plan_builder_{expected}"


def test_plan_build_reaches_python_logging(caplog: pytest.LogCaptureFixture) -> None:
    import logging

    from type_bridge import debug

    with caplog.at_level(logging.DEBUG, logger="type_bridge.plan"):
        purchase("LOG_SECRET", "I1", "A1").canonical_bytes()
        debug.flush()
    assert any("type_bridge.plan.build" in record.message for record in caplog.records)
    assert all("LOG_SECRET" not in record.message for record in caplog.records)


def test_rust_log_fallback_reaches_stderr() -> None:
    import os
    import subprocess
    import sys

    code = (
        f"import runpy; from type_bridge import debug; ns=runpy.run_path({str(Path(__file__).resolve())!r}); "
        "ns['purchase']('FALLBACK_SECRET','I1','A1').canonical_bytes(); debug.flush()"
    )
    result = subprocess.run(
        [sys.executable, "-c", code],
        env=os.environ | {"RUST_LOG": "type_bridge=debug"},
        capture_output=True,
        text=True,
        check=True,
    )
    assert "type_bridge.plan.build" in result.stderr
    assert "FALLBACK_SECRET" not in result.stderr


def test_explanation_matches_plan_and_omits_given_values() -> None:
    from dataclasses import asdict

    plan = purchase("EXPLAIN_SECRET", "I1", "A1")
    explanation = plan.explain()
    assert explanation.fingerprint["digest"] != plan.fingerprint()
    assert explanation.fingerprint["domain"] == "typebridge.query.plan-shape"
    assert explanation.fingerprint == purchase("OTHER_SECRET", "I2", "A2").explain().fingerprint
    assert explanation.given["row_count"] == 1
    assert explanation.read_statements == 0
    assert explanation.write_statements == 1
    assert len(explanation.statements) == 1
    assert "EXPLAIN_SECRET" not in json.dumps(asdict(explanation))
    assert asdict(explanation) == json.loads(plan.explain_json())


def test_explain_program_wraps_every_staged_plan_through_the_core_lowerer() -> None:
    from dataclasses import asdict

    from type_bridge import ExecutionProgramExplanation
    from type_bridge.plan import ExecutionProgramExplanation as RecorderExplanation

    assert RecorderExplanation is ExecutionProgramExplanation

    plan = purchase("PROGRAM_SECRET", "I1", "A1")
    program = plan.explain_program()
    assert isinstance(program, ExecutionProgramExplanation)
    assert program.format == "typebridge.execution-program-explanation/v1"
    assert program.provisional is None
    [step] = program.steps
    assert step["kind"] == "bound"
    # The step carries the single-plan explanation unchanged.
    assert step["plan"] == asdict(plan.explain())
    assert program.write_statements == {"min": 1, "max": 1}
    assert program.read_statements == {"min": 0, "max": 0}
    # Absent optional members decode to None.
    assert asdict(program) == {
        "provisional": None,
        "possible_statement_limit_refusal": None,
        "lints": None,
        **json.loads(plan.explain_program_json()),
    }
    assert "PROGRAM_SECRET" not in plan.explain_program_json()


def test_staged_builder_keeps_typed_iid_references_and_rejects_invalid_templates() -> None:
    from type_bridge.plan import StagedResultRef

    builder = PlanBuilder()
    iid = builder.input("target_iid", "iid")
    item = builder.exact(Item)
    builder.by_iid_input(item, iid).returning([item])
    reference = StagedResultRef(iid, 0, 0, [Item])
    staged = builder.build_staged(_authority(), [[iid.absent()]] * 3, [reference])
    assert json.loads(staged.result_refs_json()) == [
        {
            "input": 0,
            "source_plan": 0,
            "source_column": 0,
            "expected_types": [{"kind": "entity", "label": "item"}],
        }
    ]
    with pytest.raises(TypeBridgeError) as error:
        builder.build_staged(_authority(), [[iid.value(Iid("0x10"))]], [reference])
    assert error.value.code == "query_stage_result_ref_template"
    foreign = PlanBuilder().input("foreign", "string")
    with pytest.raises(TypeError, match="does not belong"):
        builder.build_staged(_authority(), [[foreign.absent()]], [reference])


@pytest.mark.parametrize("optional", [False, True])
def test_nominal_iid_input_preserves_string_wire_bytes(optional: bool) -> None:
    builder = PlanBuilder()
    declare = builder.optional_input if optional else builder.input
    target = declare("target_iid", "iid")
    item = builder.exact(Item)
    builder.by_iid_input(item, target).returning([item])
    builder.row([target.value(Iid("0xAb12"))])
    actual = builder.build(_authority())

    from type_bridge_core import _PlanBuilderCore

    legacy = _PlanBuilderCore()
    text = legacy.input("target_iid", "string", optional)
    legacy_item = legacy.exact(Item.__type_id__)
    legacy.by_iid_input(legacy_item, text)
    legacy.returning([legacy_item])
    legacy.row([(text, legacy.literal("string", "0xAb12"))])
    assert actual.canonical_bytes() == legacy.build(_authority()).canonical_bytes()


@pytest.mark.parametrize("value", ["0xAb12", "invalid", literal("string", "0xAb12")])
def test_iid_input_refuses_plain_strings_before_build(value: Any) -> None:
    builder = PlanBuilder()
    target = builder.input("target_iid", "iid")
    item = builder.exact(Item)
    builder.by_iid_input(item, target).count()
    with pytest.raises(TypeError, match="IID input values require Iid"):
        builder.row([target.value(value)])
    with pytest.raises(TypeError, match="IID input values require Iid"):
        builder.build_staged(_authority(), [[target.value(value)]])


def test_iid_predicates_and_result_references_refuse_string_columns() -> None:
    from type_bridge.plan import StagedResultRef

    builder = PlanBuilder()
    text: Any = builder.input("target_iid", "string")
    item = builder.exact(Item)
    with pytest.raises(TypeError, match="IID predicates require an IID input column"):
        builder.by_iid_input(item, text)
    with pytest.raises(TypeError, match="staged IID result references require an IID input column"):
        StagedResultRef(text, 0, 0, [Item])


@pytest.mark.parametrize("wrapped", [False, True])
def test_iid_literals_keep_the_shared_string_value_encoding(wrapped: bool) -> None:
    builder = PlanBuilder()
    item = builder.exact(Item)
    value = Iid("0xAb12")
    operand = literal("iid", value) if wrapped else value
    builder.where(builder.field(item, ITEM_ID).eq(operand)).count()
    typed = builder.build(_authority())

    old = PlanBuilder()
    old_item = old.exact(Item)
    old.where(old.field(old_item, ITEM_ID).eq("0xAb12")).count()
    assert typed.canonical_bytes() == old.build(_authority()).canonical_bytes()


def test_iid_literal_refuses_a_string_payload() -> None:
    builder = PlanBuilder()
    item = builder.exact(Item)
    with pytest.raises(TypeError, match="IID input values require Iid"):
        builder.where(builder.field(item, ITEM_ID).eq(literal("iid", "0xAb12")))


@pytest.mark.parametrize("text, expected", [("1E-7", "0.0000001"), ("1E+2", "100")])
def test_decimal_plan_literals_use_bounded_native_conversion(text: str, expected: str) -> None:
    builder = Plan.builder()
    builder.exact(Item)
    value = builder.let("decimal_value", Decimal(text))
    builder.returning([value])
    assert expected in builder.build(_authority()).canonical_bytes().decode()


def test_huge_decimal_plan_exponents_fail_before_expansion() -> None:
    builder = Plan.builder()
    builder.exact(Item)
    value = builder.let("decimal_value", Decimal("1E+1000000000"))
    builder.returning([value])
    with pytest.raises(TypeBridgeError):
        builder.build(_authority())


def test_staged_reads_run_on_their_own_literal_rows() -> None:
    builder = PlanBuilder()
    item = builder.exact(Item)
    stock = builder.field(item, STOCK)
    builder.where(stock.ge(1))
    builder.returning([item])
    # No caller rows: the literal travels in the plan's own given row.
    builder.build_staged(_authority(), [])
