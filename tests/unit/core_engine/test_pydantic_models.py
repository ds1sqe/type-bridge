"""Exercise both layouts against classes and canonical bytes from a real emitter."""

import importlib
import json
import math
import subprocess
from collections.abc import Iterator
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path
from types import ModuleType

import pytest
from pydantic import ValidationError
from type_bridge_core import (
    PyRuntimeProjection,
    TypeBridgeError,
    _ModelRegistry,
    _step_select,
    _StepProgram,
    _StepThing,
)

from type_bridge import model_values as runtime

ROOT = Path(__file__).resolve().parents[3]


@pytest.fixture(scope="module")
def generated(tmp_path_factory: pytest.TempPathFactory) -> Iterator[ModuleType]:
    stage = tmp_path_factory.mktemp("pydantic-package")
    subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "--manifest-path",
            str(ROOT / "type-bridge-core/Cargo.toml"),
            "-p",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(Path(__file__).parent / "fixtures/pydantic-models.yaml"),
            str(stage / "input_models"),
        ],
        check=True,
    )
    with pytest.MonkeyPatch.context() as patch:
        patch.syspath_prepend(str(stage))
        yield importlib.import_module("input_models.models")


def test_step_scalar_function_operands(generated: ModuleType) -> None:
    item = generated.Item.all()
    increment = generated.functions.increment
    for predicate in (increment(generated.Item.stock) > 0, increment(item.stock) <= item.stock):
        stmt = _StepProgram(item.where(predicate)._thing.step(), generated.Item.__tb_registry__)
        assert json.loads(stmt.explain_json())["steps"]


def test_step_program_uses_installed_model_authority(generated: ModuleType) -> None:
    registry = generated.Item.__tb_registry__
    managed = importlib.import_module("input_models._runtime")._package_runtime_projection
    assert isinstance(registry, _ModelRegistry)
    assert isinstance(managed, PyRuntimeProjection)

    item = _StepThing.exact(generated.Item.__type_id__)
    purchase = _StepThing.exact(generated.Purchase.__type_id__)
    role = '{"declaring_relation":"purchase","label":"product"}'
    purchases = purchase.and_(purchase.links(role, item))
    selection = _step_select([("model", item), ("collect", purchases)])
    program = _StepProgram(selection, registry)
    legacy = _StepProgram(selection, managed)
    assert not program.writes()
    assert json.loads(program.result_json()) == {
        "kind": "rows",
        "columns": [
            {"kind": "model", "type": {"kind": "entity", "label": "item"}, "optional": False},
            {"kind": "collect", "type": {"kind": "relation", "label": "purchase"}},
        ],
    }
    assert program.plan_bytes() == legacy.plan_bytes()
    assert program.explain_json() == legacy.explain_json()
    assert json.loads(program.explain_json())["steps"]

    assert not hasattr(generated.AlternateItem, "get")
    assert not hasattr(generated.AbstractItem, "all")
    assert not hasattr(generated.AbstractItem, "get")
    assert generated.FinalItem.get("A")._thing.step()
    with pytest.raises(TypeBridgeError, match="field_value_attribute_mismatch"):
        generated.Item.get(generated.Code("A"))

    unknown = _StepThing.exact('{"kind":"entity","label":"uninstalled"}')
    with pytest.raises(TypeBridgeError) as caught:
        _StepProgram(unknown.step(), registry)
    assert getattr(caught.value, "code", None) == "query_plan_unknown_type"


@pytest.mark.parametrize(
    "zoned",
    ["2024-02-29T12:00:00.123456789+02:00", "2024-02-29T12:00:00.123456789+09:00[Asia/Seoul]"],
)
def test_scalar_round_trips(generated: ModuleType, zoned: str) -> None:
    m = generated
    values = dict(
        flag=True,
        reading=-0.0,
        amount=Decimal("0.0000001"),
        day=date(2024, 2, 29),
        stamp="2024-02-29T12:00:00.123456789",
        zoned=zoned,
        span="P1M",
    )
    sample = m.Sample(**values)
    assert sample == m.Sample.model_validate(dict(sample))
    assert sample.model_dump() == values
    assert m.Sample.model_validate(sample.model_dump()) == sample
    encoded = sample.model_dump_json()
    assert json.loads(encoded)["zoned"] == zoned
    assert math.copysign(1, json.loads(encoded)["reading"]) == -1
    assert m.Sample.model_validate_json(encoded) == sample
    assert m.Sample.decode_create(sample.encode_create()) == sample
    with pytest.raises(TypeBridgeError):
        m.Sample.model_validate_json(json.dumps(json.loads(encoded) | {"amount": "invalid"}))
    for wrapped in dict(sample).values():
        assert type(wrapped).decode_attribute(wrapped.encode_attribute()) == wrapped


def test_native_temporal_inputs(generated: ModuleType) -> None:
    naive = datetime(2024, 2, 29, 13, 45, 10, 123456)
    zoned = naive.replace(tzinfo=timezone(timedelta(hours=-3, minutes=-30)))
    values = dict(
        flag=True,
        reading=1.5,
        amount=Decimal("12.50"),
        day=naive.date(),
        stamp=naive,
        zoned=zoned,
        span=timedelta(days=2, seconds=3, microseconds=4),
    )
    sample = generated.Sample.model_validate(values)
    dumped = sample.model_dump()
    assert dumped == values
    # Datetime equality alone would also admit a normalized UTC timestamp.
    assert dumped["zoned"].isoformat() == zoned.isoformat()
    assert generated.Sample.model_validate_json(sample.model_dump_json()).model_dump() == values
    with pytest.raises((TypeBridgeError, ValidationError)):
        generated.Sample.model_validate(values | {"day": "+300000-01-01"})


def test_construction_and_registries(generated: ModuleType) -> None:
    m = generated
    legacy = importlib.import_module("input_models")
    item = m.Item(
        sku="abc", stock=2**63 - 1, tags=["a", "b"], get_="method", field_model_dump="value"
    )
    assert m.Item.sku.name == "sku" and m.Item.sku.owner is m.Item
    assert m.Item.get_.name == "get"
    assert runtime.Key in m.Item.model_fields["sku"].metadata
    assert runtime.Card(0, 2) in m.Item.model_fields["tags"].metadata
    assert any(
        isinstance(marker, runtime.Role) for marker in m.Purchase.model_fields["product"].metadata
    )
    assert item.sku == m.Sku("abc") and item.tags == [m.Tags("a"), m.Tags("b")]
    assert item.model_dump()["field_model_dump"] == "value"
    assert m.Item.decode_create(item.encode_create()) == item
    assert legacy.Item.decode_create(item.encode_create()).encode_create() == item.encode_create()
    assert m.Item(sku=m.Sku("def"), stock=-(2**63)).get_ is None
    purchase = m.Purchase(product=item)
    assert purchase.product is item
    detached = legacy.Purchase.decode_create(purchase.encode_create())
    assert type(detached.product) is legacy.ItemRef
    assert detached.product.sku.value == item.sku.value
    refused = (ValidationError, ValueError, TypeError, OverflowError, TypeBridgeError)
    for bad in [True, "1", 2**63, -(2**63) - 1]:
        with pytest.raises(refused):
            m.Item(sku="x", stock=bad)
    with pytest.raises(refused):
        item.tags = ["a", "b", "c"]
    assert item.tags == [m.Tags("a"), m.Tags("b")]
    for exact in (1, 2**54):
        assert type(m.Reading(exact).value) is float
        assert m.Reading(exact).value == exact
    for bad_double in (float("nan"), float("inf"), -float("inf"), 2**54 + 1, 10**400, True):
        with pytest.raises(refused):
            m.Reading(bad_double)
    for bad_input in [
        dict(stock=1),
        dict(sku="a", stock=2, tags=["a", "b", "c"]),
        dict(sku="a", stock=2, tags=[7]),
        dict(sku=legacy.Sku("a"), stock=1),
    ]:
        with pytest.raises(refused):
            m.Item(**bad_input)
    with pytest.raises(refused):
        m.Purchase(product=legacy.Item(sku="a", stock=1))
    with pytest.raises(refused):
        legacy.Purchase(product=item).encode_create()


@pytest.mark.parametrize("direct", [True, False], ids=["direct", "model_construct"])
def test_fill_skips_validation(
    generated: ModuleType, monkeypatch: pytest.MonkeyPatch, direct: bool
) -> None:
    if direct and not runtime._supports_direct_fill():
        pytest.skip("installed Pydantic uses the public model_construct layout")
    monkeypatch.setattr(runtime, "_supports_direct_fill", lambda: direct)
    m = generated
    expected = m.Item(sku="abc", stock=7, tags=["tested"], get_="a", field_model_dump="b")
    wire = expected.encode_create()
    calls: list[str] = []
    construct = m.Item.model_construct

    def fallback(**values: object) -> object:
        calls.append("construct")
        return construct(**values)

    def reject(*args: object, **kwargs: object) -> None:
        pytest.fail("hydration called an input validator or resolved a constructor after install")

    with monkeypatch.context() as p:
        p.setattr(m.Item, "model_construct", fallback)
        importlib.reload(m)
        p.setattr(m.Item, "model_construct", reject)
        p.setattr(m.Sku, "__init__", reject)
        actual = m.Item.decode_create(wire)
    importlib.reload(m)
    assert calls == ([] if direct else ["construct"])
    assert actual == expected
    assert actual.model_dump() == expected.model_dump()
    assert actual.model_copy(deep=True) == actual
    assert actual.model_fields_set is not expected.model_fields_set
    assert m.Item.model_validate(actual.model_dump()) == actual
    assert m.Item.model_validate_json(actual.model_dump_json()) == actual
