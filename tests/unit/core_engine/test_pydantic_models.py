"""Exercise both layouts against classes and canonical bytes from a real emitter."""

import copy
import importlib
import json
import math
import pickle
import shutil
import subprocess
from collections.abc import Iterator
from dataclasses import asdict
from datetime import UTC, date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path
from types import ModuleType
from typing import Any, Literal, cast
from unittest.mock import MagicMock

import pytest
from pydantic import ValidationError
from type_bridge_core import (
    Iid,
    PyRuntimeProjection,
    Transaction,
    TypeBridgeError,
    _ModelRegistry,
    _Step,
    _step_insert,
    _step_put,
    _step_select,
    _StepProgram,
    _StepThing,
    _StepValue,
)

from type_bridge import ExecutionProgramExplanation
from type_bridge import model_values as runtime
from type_bridge.steps import StagedTransaction, WriteMany, WriteRows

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


@pytest.fixture(scope="module")
def foreign(generated: ModuleType) -> ModuleType:
    """The same schema generated as a second package: its models are not `generated`'s."""
    assert generated.__file__ is not None
    package = Path(generated.__file__).parents[1]
    shutil.copytree(package, package.with_name("foreign_models"))
    return importlib.import_module("foreign_models.models")


def test_step_iid_literal_uses_core_pin(generated: ModuleType) -> None:
    item = generated.Item
    iid = Iid("0x1e00000000000000000000")
    step = item.where(item.iid == iid).explain().steps[0]
    assert step["kind"] == "bound"
    assert "query.pattern.iid" in step["plan"]["required_capabilities"]
    assert f"$item iid {iid};" in step["plan"]["statements"][0]
    with pytest.raises(TypeBridgeError, match="query_plan_invalid_iid"):
        item.where(item.iid == Iid("0xab")).explain()


def test_step_iid_set_is_an_or_of_pins_and_an_empty_set_sends_nothing(
    generated: ModuleType,
) -> None:
    item = generated.Item
    pen, coke = Iid("0x1e00000000000000000001"), Iid("0x1e00000000000000000002")
    # TypeQL: match $item isa item; { $item iid PEN; } or { $item iid COKE; };
    step = item.where(item.iid.in_([pen, coke])).explain().steps[0]
    statement = step["plan"]["statements"][0]
    assert f"{{ $item iid {pen}; }} or {{ $item iid {coke}; }}" in statement
    # TypeQL has no empty `or`: an empty set matches nothing and is not sent.
    assert item.where(item.iid.in_([])).explain().steps == []


def test_step_stock_equal_to_itself_reads_the_stock_twice(generated: ModuleType) -> None:
    item = generated.Item
    # Each side reads the stock independently, even for the same item.
    step = item.where(item.stock == item.stock).explain().steps[0]
    statement = step["plan"]["statements"][0]
    assert "$item has stock $item_stock; $item has stock $item_stock_2;" in statement
    assert "$item_stock_2 == $item_stock;" in statement


def test_step_comparing_a_number_with_text_is_refused_before_sending(
    generated: ModuleType,
) -> None:
    # TypeDB 3.16.0-rc0 refuses `$stock >= $sku` (INF6, no value type fits
    # both), so the step refuses it before sending; the type checker does too.
    item = generated.Item
    condition = item.stock >= item.sku  # pyright: ignore[reportOperatorIssue]
    with pytest.raises(TypeBridgeError) as refused:
        item.where(condition).explain()  # pyright: ignore[reportUnknownArgumentType]
    assert refused.value.code == "query_plan_value_type_mismatch"


def test_step_scalar_function_operands(generated: ModuleType) -> None:
    item = generated.Item.all()
    increment = generated.functions.increment
    previous = increment(1)
    importlib.reload(generated)
    with pytest.raises(TypeBridgeError, match="generated_token_package_mismatch"):
        item.where(item.stock < previous)
    for predicate in (increment(generated.Item.stock) > 0, increment(item.stock) <= item.stock):
        stmt = _StepProgram(item.where(predicate)._thing.step(), generated.Item.__tb_registry__)
        assert json.loads(stmt.explain_json())["steps"]


def test_staging_checks_read_kind_and_installed_package(generated: ModuleType) -> None:
    # Each refusal precedes native staging. A foreign registry can have the
    # same schema fingerprint while owning a different family of Python types.
    native = MagicMock(spec=Transaction)
    registry = generated.Item.__tb_registry__
    block = StagedTransaction[Literal["read"]](native, "read", registry)
    with pytest.raises(TypeError):
        block.stage(object())  # pyright: ignore[reportArgumentType]
    with pytest.raises(TypeBridgeError, match="staged_read_only"):
        block.stage(generated.Item.all().delete())
    importlib.reload(generated)
    with pytest.raises(TypeBridgeError, match="generated_token_package_mismatch"):
        block.stage(generated.Item.all())
    assert not native.mock_calls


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
    assert not hasattr(generated.AbstractItem, "exact")
    assert generated.AbstractItem.get("A")._thing.step()
    assert generated.FinalItem.exact()._thing.step()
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
    with pytest.raises(TypeBridgeError):
        m.Sample.model_validate_json(json.dumps(json.loads(encoded) | {"amount": "invalid"}))
    for wrapped in dict(sample).values():
        assert type(wrapped).decode_attribute(wrapped.encode_attribute()) == wrapped


def test_vector_json_round_trip(generated: ModuleType) -> None:
    image = generated.Image.model_validate_json('{"embedding":[1,0,0,0]}')
    assert image.embedding.value == (1.0, 0.0, 0.0, 0.0)
    assert generated.Image.model_validate_json(image.model_dump_json()) == image
    for vector in ("[]", "[1e40,0,0,0]"):
        with pytest.raises(TypeBridgeError) as refused:
            generated.Image.model_validate_json(f'{{"embedding":{vector}}}')
        assert refused.value.code == "json_value_invalid"


@pytest.mark.parametrize(
    "feed",
    [
        '{"sku":"I1","sku":"I2","stock":1}',
        '{"sku":"I1","stock":1,"model-dump":"a","model-dump":"b"}',
        '{"sku":"I1","stock":1,"field_model_dump":"a","model-dump":"b"}',
    ],
    ids=["a key twice", "a label twice", "a field name beside its label"],
)
def test_a_feed_that_names_a_field_twice_is_refused(generated: ModuleType, feed: str) -> None:
    """Keeping either value of a field named twice would drop the other, so
    the feed is refused with the core's code, as in every SDK; pydantic
    alone keeps the last value."""
    with pytest.raises(TypeBridgeError) as refused:
        generated.Item.model_validate_json(feed)
    assert refused.value.code == "record_json_malformed"


def test_text_nested_too_deeply_is_refused_by_pydantic(generated: ModuleType) -> None:
    """The key check reads the text before pydantic does; text nested past
    Python's recursion limit still gets pydantic's own refusal."""
    with pytest.raises(ValidationError) as refused:
        generated.Item.model_validate_json("[" * 200_000 + "]" * 200_000)
    assert refused.value.errors()[0]["type"] == "json_invalid"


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


def test_construction_and_registries(generated: ModuleType, foreign: ModuleType) -> None:
    m = generated
    item = m.Item(
        sku="abc", stock=2**63 - 1, tags=["a", "b"], get_="method", field_model_dump="value"
    )
    assert type(m.Item.sku) is m.Sku
    assert type(m.Item.get_) is runtime.Scalar
    assert m.Item.get_._attribute_type is m.Get
    assert type(item.get_) is m.Get and item.get_.value == "method"
    assert runtime.Key in m.Item.model_fields["sku"].metadata
    assert runtime.Card(0, 2) in m.Item.model_fields["tags"].metadata
    assert any(
        isinstance(marker, runtime.Role) for marker in m.Purchase.model_fields["product"].metadata
    )
    assert item.sku == m.Sku("abc") and item.tags == [m.Tags("a"), m.Tags("b")]
    assert item.model_dump()["field_model_dump"] == "value"
    assert m.Item(sku=m.Sku("def"), stock=-(2**63)).get_ is None
    purchase = m.Purchase(product=item)
    assert purchase.product is item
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
        dict(sku=foreign.Sku("a"), stock=1),
    ]:
        with pytest.raises(refused):
            m.Item(**bad_input)


def test_a_refused_host_value_names_its_field(generated: ModuleType) -> None:
    # A bool is no Integer, an int is no String, and a datetime (a date
    # subclass in Python) is no Date. Wherever such a value is given,
    # construction, a step write or a key lookup, it is one refusal:
    # wrong_scalar_domain, naming the field as an owner constraint's refusal
    # does. A tag breaking its attribute's own rule (tags are lower case) and
    # a colour breaking its ownership's (red, green or blue) name the field
    # too. The abstract parent declares these ownerships; the refusal names
    # the item, as TypeDB names the instance's own type.
    item = generated.Item(sku="a", stock=1)
    stock, sku, tags, colour = (
        {"attribute": attribute, "owner": {"kind": "entity", "label": "item"}}
        for attribute in ("stock", "sku", "tags", "colour")
    )
    sample = dict(
        flag=True,
        amount=Decimal("1.5"),
        reading=1.5,
        day=datetime(2024, 1, 2),
        stamp=datetime(2024, 1, 2, 3, 4),
        zoned=datetime(2024, 1, 2, tzinfo=UTC),
        span=timedelta(days=1),
    )
    day = {"attribute": "day", "owner": {"kind": "entity", "label": "sample"}}
    wrong, regex, values = (
        "wrong_scalar_domain",
        "regex_constraint_violation",
        "values_constraint_violation",
    )
    for field, code, write in (
        (stock, wrong, lambda: generated.Item(sku="b", stock=True)),
        (stock, wrong, lambda: setattr(item, "stock", True)),
        (stock, wrong, lambda: generated.Item.insert(sku="b", stock=True)),
        (stock, wrong, lambda: generated.Item.get("a").set(stock=True)),
        (sku, wrong, lambda: generated.Item.get(1)),
        (day, wrong, lambda: generated.Sample(**sample)),
        (day, wrong, lambda: generated.Sample.insert(**sample)),
        (tags, regex, lambda: generated.Item(sku="b", stock=1, tags=["Loud"])),
        (tags, regex, lambda: generated.Item.insert(sku="b", stock=1, tags=["Loud"])),
        (colour, values, lambda: generated.Item(sku="b", stock=1, colour="pink")),
        (colour, values, lambda: generated.Item.insert(sku="b", stock=1, colour="pink")),
        (colour, values, lambda: generated.Item.get("a").set(colour="pink")),
    ):
        with pytest.raises(TypeBridgeError) as refused:
            write()
        assert (refused.value.category, refused.value.code) == ("invalid_input", code)
        assert refused.value.path == [
            {"kind": "type", "value": field["owner"]},
            {"kind": "field", "value": field},
        ]
    assert item.stock == generated.Stock(1)
    # An attribute built alone has no field: its refusal names the attribute.
    for attribute, code, build in (
        ("tags", regex, lambda: generated.Tags("Loud")),
        ("reading", wrong, lambda: generated.Reading(float("nan"))),
    ):
        with pytest.raises(TypeBridgeError) as refused:
            build()
        assert (refused.value.code, refused.value.path) == (
            code,
            [{"kind": "type", "value": {"kind": "attribute", "label": attribute}}],
        )


@pytest.mark.parametrize("attribute", ["code", "day", "stamp", "zoned", "span"])
def test_text_that_is_no_unicode_is_refused_with_its_field(
    generated: ModuleType, attribute: str
) -> None:
    # A lone surrogate has no UTF-8 form. The text of a date, datetime,
    # datetime-tz or duration is refused as a string's is, never with
    # Python's own UnicodeEncodeError.
    text = "\ud800"
    values = dict(
        flag=True,
        amount=Decimal("1.5"),
        reading=1.5,
        day="2024-01-02",
        stamp="2024-01-02T03:04:05",
        zoned="2024-01-02T03:04:05Z",
        span="P1D",
    )
    model, kind = (
        (generated.Purchase, "relation") if attribute == "code" else (generated.Sample, "entity")
    )
    if attribute == "code":
        values = {"product": generated.Item(sku="a", stock=1)}
    owner = {"kind": kind, "label": model.__name__.lower()}
    field = [
        {"kind": "type", "value": owner},
        {"kind": "field", "value": {"attribute": attribute, "owner": owner}},
    ]
    alone = [{"kind": "type", "value": {"kind": "attribute", "label": attribute}}]
    given = {**values, attribute: text}
    for expected, refuse in (
        (("wrong_scalar_domain", field), lambda: model(**given)),
        (("wrong_scalar_domain", field), lambda: model.insert(**given)),
        (("wrong_scalar_domain", field), lambda: model.all().set(**{attribute: text})),
        (("wrong_scalar_domain", alone), lambda: getattr(generated, attribute.capitalize())(text)),
        (
            ("query_builder_scalar_unicode", field),
            lambda: model.where(getattr(model, attribute) == text),
        ),
    ):
        with pytest.raises(TypeBridgeError) as refused:
            refuse()
        assert (refused.value.code, refused.value.path) == expected


def test_a_refused_comparison_literal_names_its_field(generated: ModuleType) -> None:
    # A filter checks its literal as a value, not as the field's: a length-3
    # vector is well formed and the plan refuses the comparison; an empty,
    # non-finite or 65,536-element one is refused by the core's vector check,
    # naming the compared field on the model and on a bound query alike.
    image_type = {"kind": "entity", "label": "image"}
    field = [
        {"kind": "type", "value": image_type},
        {"kind": "field", "value": {"attribute": "embedding", "owner": image_type}},
    ]
    image, images = generated.Image, generated.Image.all()
    for vector, expected in (
        ([], ("invalid_canonical_scalar", field)),
        ([float("nan"), 0.0, 0.0, 0.0], ("invalid_canonical_scalar", field)),
        ([0.0] * 65536, ("invalid_canonical_scalar", field)),
        ([1.0, 0.0, 0.0], "query_plan_value_type_mismatch"),
    ):
        for filtered in (
            lambda: image.where(image.embedding == vector).explain(),
            lambda: image.where(image.embedding != vector).explain(),
            lambda: images.where(images.embedding == vector).explain(),
            lambda: images.where(images.embedding != vector).explain(),
        ):
            with pytest.raises(TypeBridgeError) as refused:
                filtered()
            if isinstance(expected, str):
                assert refused.value.code == expected
            else:
                assert (refused.value.code, refused.value.path) == expected
    assert images.where(images.embedding == [1, 0, 0, 0]).explain().steps
    # Any refused literal names the compared field, not only a vector.
    item, items = generated.Item, generated.Item.all()
    with pytest.raises(TypeBridgeError) as refused:
        items.where(items.sku == "x" * 1_048_577)
    item_type = {"kind": "entity", "label": "item"}
    assert refused.value.code == "canonical_string_limit_exceeded"
    assert refused.value.path == [
        {"kind": "type", "value": item_type},
        {"kind": "field", "value": {"attribute": "sku", "owner": item_type}},
    ]
    # A literal refused inside another operand is not the compared one: its
    # refusal keeps its own path.
    for filtered in (
        lambda: item.where(item.stock == item.stock + "x"),
        lambda: items.where(items.stock == items.stock + "x"),
    ):
        with pytest.raises(TypeBridgeError) as refused:
            filtered()
        assert (refused.value.code, refused.value.path) == ("query_builder_scalar_host_type", [])


def test_a_foreign_package_player_is_refused_with_its_code(
    generated: ModuleType, foreign: ModuleType
) -> None:
    # One schema generated twice is two packages: a player of one is refused
    # by the other with the code every binding reports for a foreign token.
    with pytest.raises(TypeBridgeError) as player:
        generated.Purchase(product=foreign.Item(sku="a", stock=1))
    assert player.value.category == "integrity"
    assert player.value.code == "generated_token_package_mismatch"


@pytest.mark.parametrize("direct", [True, False], ids=["direct", "model_construct"])
def test_fill_skips_validation(
    generated: ModuleType, monkeypatch: pytest.MonkeyPatch, direct: bool
) -> None:
    if direct and not runtime._supports_direct_fill():
        pytest.skip("installed Pydantic uses the public model_construct layout")
    monkeypatch.setattr(runtime, "_supports_direct_fill", lambda: direct)
    m = generated
    expected = m.Item(sku="abc", stock=7, tags=["tested"], get_="a", field_model_dump="b")
    stored = expected.model_copy()
    stored._iid = Iid("0xab")
    wire = stored.encode_snapshot()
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
        actual = m.Item.decode_snapshot(wire)
    importlib.reload(m)
    assert calls == ([] if direct else ["construct"])
    assert actual == stored
    assert actual.model_dump() == expected.model_dump()
    assert actual.model_copy(deep=True) == actual
    assert actual.model_fields_set is not expected.model_fields_set
    assert m.Item.model_validate(actual.model_dump()) == expected
    assert m.Item.model_validate_json(actual.model_dump_json()) == expected


def test_relation_create_player_forms(generated: ModuleType) -> None:
    m = generated
    with pytest.raises(ValidationError):
        m.ItemRef()
    p = m.Purchase(product=m.Item(sku="a", stock=1))
    p._iid = Iid("0xa1")
    assert m.Basket(entry=p).encode_create() != m.Basket(entry=p, entries=[]).encode_create()
    with pytest.raises((ValidationError, TypeBridgeError)):
        m.Purchase(product=m.ItemRef(sku="a"))
    # A basket with no player is a value, written as TypeDB runs `insert $b
    # isa basket;` (it answers the row and drops the basket at commit).
    # Fails if the model refuses it.
    assert "insert" in str(m.Basket.insert(m.Basket()).explain())


def test_bulk_write_inputs(generated: ModuleType, foreign: ModuleType) -> None:
    m = generated
    meter = m.KeyedMeter(stock=1)
    named = m.NamedMeter(stock=2, code="different")
    foreign_meter = foreign.KeyedMeter(stock=1)
    for write, write_named in (
        (m.KeyedMeter.insert, m.NamedMeter.insert),
        (m.KeyedMeter.put, m.NamedMeter.put),
    ):
        with pytest.raises(TypeBridgeError, match="query_plan_step_rows_alone"):
            m.plan(m.KeyedMeter.get(1), write([meter])).explain()
        with pytest.raises(TypeBridgeError, match="step_binding_requires_loaded_model"):
            write([m.KeyedMeter.get(1)])
        for row in (named, {"stock": 2}, "wrong"):
            with pytest.raises(
                TypeError, match=f"row 1 must be exactly KeyedMeter, got {type(row).__name__}$"
            ):
                write([meter, row])
        with pytest.raises(TypeError, match="row 0 must be exactly NamedMeter, got KeyedMeter"):
            write_named([meter])
        with pytest.raises(TypeBridgeError, match="generated_token_package_mismatch") as wrong:
            write([meter, foreign_meter])
        assert wrong.value.path == [{"kind": "index", "value": 1}]
        with pytest.raises(TypeBridgeError):
            write([meter.model_copy(update={"stock": m.Code("wrong domain")})])
        for args, kwargs in [(([meter],), {"stock": 2}), (([], []), {}), (((meter,),), {})]:
            with pytest.raises(TypeError):
                write(*args, **kwargs)
    # The core rows form takes scalar entities, and relations' own writes.
    for model in (m.Item, m.FinalItem):
        with pytest.raises(TypeError):
            model.insert([])
    assert isinstance(m.Purchase.insert([]), WriteMany)


def test_generated_writes_compile(generated: ModuleType) -> None:
    m = generated
    i = m.Item.get("abc")
    p = m.Purchase.all()

    def check(write: object, expected: _Step, kind: str) -> None:
        registry = m.Item.__tb_registry__
        actual = _StepProgram(getattr(write, "_step"), registry)
        assert actual.writes() and json.loads(actual.result_json())["kind"] == kind
        assert actual.plan_bytes() == _StepProgram(expected, registry).plan_bytes()

    def owns(name: str) -> str:
        return json.dumps({"owner": json.loads(m.AbstractItem.__type_id__), "attribute": name})

    def text(value: str) -> _StepValue:
        return _StepValue.literal("string", value)

    four = _StepValue.literal("integer", 4)
    role = '{"declaring_relation":"purchase","label":"product"}'
    for make, native in [(m.Item.insert, _step_insert), (m.Item.put, _step_put)]:
        fields = [
            (owns("get"), text("x")),
            (owns("sku"), text("new")),
            (owns("stock"), four),
            (owns("tags"), text("a")),
            (owns("tags"), text("b")),
        ]
        step, _ = native(m.Item.__type_id__, fields, [])
        # A literal insert or put answers its rows, as TypeDB does.
        check(make(sku="new", stock=4, get_="x", tags=["a", "b"]), step, "rows")
        loaded = m.Item(sku="loaded", stock=4)
        rows = make(sku="new", stock=loaded.stock, get_="x", tags=["a", "b"])
        assert isinstance(rows, WriteRows)
        check(rows, step, "rows")
        assert isinstance(make(sku="new", stock=loaded.stock.value), WriteRows)
        step, _ = native(
            m.Item.__type_id__,
            [(owns("sku"), text("new")), (owns("stock"), i._thing.field("stock"))],
            [],
        )
        check(make(sku="new", stock=i.stock), step, "rows")
    for computed in (
        m.Item.insert(sku="new", stock=m.functions.increment(1)),
        m.Item.put(sku="new", stock=m.functions.increment(i.stock)),
    ):
        assert isinstance(computed, WriteRows)
        # TypeDB accepts a schema function in a written value.
        computed.explain()
    check(p.link(product=i), p._thing.step().link(p._thing, role, i._thing), "rows")
    check(p.unlink(product=i), p._thing.step().link(p._thing, role, i._thing, True), "rows")
    created, _ = _step_insert(m.Purchase.__type_id__, [], [(role, i._thing)])
    check(m.Purchase.insert(product=i), created, "rows")
    update = _StepValue.arith("sub", i._thing.field("stock"), _StepValue.literal("integer", 1))
    check(i.set(stock=i.stock - 1), i._thing.set([(owns("stock"), update)]), "rows")
    # A key is written like any field, as TypeDB writes it.
    check(i.set(sku="other"), i._thing.set([(owns("sku"), text("other"))]), "rows")
    check(
        i.set(get_=None, field_model_dump=None),
        i._thing.unset([owns("get"), owns("model-dump")]),
        "rows",
    )
    check(
        i.set(get_=None, stock=i.stock - 1),
        i._thing.set([(owns("stock"), update)]).unset(i._thing, [owns("get")]),
        "rows",
    )
    check(i.delete(), i._thing.delete(), "rows")
    for invalid in [m.Purchase.insert(product=m.Sample.all()), p.link(product=m.Sample.all())]:
        with pytest.raises(TypeBridgeError, match="query_plan_undeclared_plays"):
            _StepProgram(invalid._step, m.Item.__tb_registry__)
    assert m.NamedMeter.all().set(code="name")
    assert hasattr(m.MeterQuery, "set") and not hasattr(m.KeyedMeterQuery, "set")
    assert not hasattr(m.AbstractItem, "insert") and not hasattr(m.AbstractItem, "put")
    for operation in (
        lambda: m.Item.insert(stock=1, sku="x", tags="bad"),
        lambda: p.link(),
        lambda: p.link(product=i, alternatives=i),
    ):
        with pytest.raises(TypeError):
            operation()
    for operation, code in [
        (lambda: i.set(tags=["other"]), "query_plan_update_cardinality"),
        (lambda: i.set(tags=None), "query_plan_update_cardinality"),
        (lambda: i.set(get_=None, tags=None), "query_plan_update_cardinality"),
        (lambda: i.set(), "query_plan_write_empty"),
        (lambda: i.set(stock=None).explain(), "query_plan_required_field_delete"),
        (lambda: i.set(stock=m.Reading(1.0)), "field_value_attribute_mismatch"),
        (lambda: p.link(missing=i), "unknown_role"),
        (lambda: m.Purchase.insert(), "missing_required_role"),
        (lambda: p.set(code="outside"), "values_constraint_violation"),
        (
            lambda: m.Purchase.insert(code=m.Code("outside"), product=i),
            "values_constraint_violation",
        ),
        (lambda: m.Item.insert(sku="x", stock=m.Item.stock), "step_class_field_owner_mismatch"),
        (lambda: m.Item.insert(sku="x"), "missing_required_field"),
    ]:
        with pytest.raises(TypeBridgeError, match=code):
            operation()


def test_full_documents_preserve_the_type_of_each_player(generated: ModuleType) -> None:
    m = generated
    parent = m.Item(sku="I1", stock=2)
    child = m.FinalItem(sku="I2", stock=1)
    # Same fields, different query targets. Do not guess from the union's order.
    for player in (parent, child):
        row = m.Purchase(product=player, alternatives=[child, parent])
        text = row.model_dump_json(by_alias=True)
        assert [p["$type"] for p in json.loads(text)["alternatives"]] == ["final-item", "item"]
        for loaded in (
            m.Purchase.model_validate_json(text),
            m.Purchase.model_validate(row.model_dump()),
        ):
            assert type(loaded.product) is type(player)
            assert list(map(type, loaded.alternatives)) == [m.FinalItem, m.Item]
            assert loaded.product.sku.value == player.sku.value
        for label in (None, "shop"):
            obj = json.loads(text)
            if label is None:
                obj["product"].pop("$type")
            else:
                obj["product"]["$type"] = label
            with pytest.raises(ValidationError, match=r"\$type"):
                m.Purchase.model_validate_json(json.dumps(obj))
    for mode in ("validation", "serialization"):
        fields = m.Purchase.model_json_schema(mode=mode)["properties"]
        for role in [fields["product"], fields["alternatives"]["items"]]:
            variants = role["anyOf"]
            assert {v["properties"]["$type"]["const"] for v in variants} == {
                "item",
                "alternate-item",
                "final-item",
            }
            assert all("$type" in v["required"] for v in variants)
    assert "$type" not in m.Item.model_json_schema()["properties"]
    assert "$type" not in parent.model_dump()


def test_relation_writes_match_the_visible_key_of_a_player_model(
    generated: ModuleType, foreign: ModuleType
) -> None:
    m = generated
    registry = m.Purchase.__tb_registry__
    item = m.Item(sku="I1", stock=2)
    stored = item.model_copy()
    stored._iid = Iid("0xab")
    read = m.Item.decode_snapshot(stored.encode_snapshot())
    row = m.Purchase(product=item)
    document = '{"product":{"$type":"item","sku":"I1"}}'
    assert row.to_json() == document
    # A full Pydantic document still holds stock. The compact document holds one key.
    full = m.Purchase.model_validate_json(row.model_dump_json(by_alias=True))
    assert full.product.stock.value == 2
    loaded = m.Purchase.from_json(document)

    def recorded(write: object) -> list[bytes]:
        return _StepProgram(getattr(write, "_step"), registry).plan_bytes()

    for write in (m.Purchase.insert, m.Purchase.put, m.Purchase.put_exact):
        expected = recorded(write(product=m.Item.get("I1")))
        for player in [item, read, m.Item(sku="I1", stock=99)]:
            assert recorded(write(product=player)) == expected
        for relation in (row, full, loaded):
            assert recorded(write(relation)) == expected
            assert recorded(write([relation])) == recorded(write([write(product=m.Item.get("I1"))]))
        # A populated ordered role keeps its provider refusal.
        with pytest.raises(TypeBridgeError, match="query_plan_ordered_collection_unsupported"):
            recorded(write(product=m.Item.get("I1"), alternatives=[item]))
        with pytest.raises(TypeBridgeError, match="generated_token_package_mismatch"):
            write(product=foreign.Item(sku="I1", stock=2))
        with pytest.raises(TypeBridgeError, match="incompatible_role_player"):
            write(product=m.AlternateItem(sku="I1", stock=3, code="p"))
        with pytest.raises(TypeBridgeError, match="query_plan_undeclared_plays"):
            recorded(write(product=m.KeyedMeter(stock=7)))
    for text, code in [
        ('{"product":{"sku":"I1"}}', "incompatible_role_player"),
        ('{"product":{"$type":"item","sku":"I1","sku":"I2"}}', "record_json_malformed"),
        ('{"product":{"$type":"item","sku":7}}', "json_value_invalid"),
        ("{}", "missing_required_role"),
    ]:
        with pytest.raises(TypeBridgeError, match=code):
            m.Purchase.from_json(text)


def test_loaded_players_still_need_explicit_bindings_for_edges_and_conditions(
    generated: ModuleType,
) -> None:
    m = generated
    item = m.Item(sku="I1", stock=2)
    bound = m.Item.get("I1")
    purchase = m.Purchase.all()
    roles = (m.Purchase, m.Purchase.product, m.Purchase.alternatives)
    for operation in (
        lambda: purchase.link(product=item),
        lambda: purchase.unlink(product=item),
        lambda: m.Purchase.product == item,
        lambda: purchase.product == item,
        lambda: m.reachable(item, bound, *roles, minimum=1, maximum=1),
        lambda: m.reachable(bound, item, *roles, minimum=1, maximum=1),
    ):
        with pytest.raises(TypeBridgeError, match="pass a binding") as caught:
            operation()
        assert caught.value.code == "incompatible_role_player"


def test_reachable_bounds_are_the_cores(generated: ModuleType) -> None:
    # The core refuses a reversed range, as in every SDK; only a hop count
    # no plan can hold is refused as the condition lowers.
    m = generated
    bound, other = m.Item.get("I1"), m.Item.all()
    roles = (m.Purchase, m.Purchase.product, m.Purchase.alternatives)

    def explain(minimum: int, maximum: int) -> object:
        hop = m.reachable(bound, other, *roles, minimum=minimum, maximum=maximum)
        return m.select(bound, other.where(hop)).explain()

    for (minimum, maximum), code in (
        ((2, 1), "query_plan_reachable_bounds"),
        ((0, 256), "plan_builder_expr_invalid"),
        ((-1, 1), "plan_builder_expr_invalid"),
    ):
        with pytest.raises(TypeBridgeError) as caught:
            explain(minimum, maximum)
        assert caught.value.code == code
    assert "(product: $item, alternatives: " in str(explain(1, 1))


def test_selected_multi_values_follow_the_minimum(generated: ModuleType) -> None:
    m = generated
    for model, kind, nullable in (
        (m.Item, runtime.Many, True),
        (m.Tagged, runtime.RequiredMany, False),
    ):
        row = model.all()
        assert type(row.tags) is kind
        for field in (row.tags, row.tags.length()):
            for columns in ((field,), (row, field)):
                program = m.select(*columns)._program()
                assert json.loads(program.result_json())["columns"][-1]["optional"] is nullable


def test_query_and_loaded_scalar_values(generated: ModuleType) -> None:
    m = generated
    query = m.Item.get("x")
    loaded = m.Item(sku="x", stock=4)
    assert m.Purchase.product.card == runtime.Card(1, 1)
    assert type(query) is m.ItemQuery and not isinstance(query, m.Item)
    # A key lookup and a scan both read one scalar per row.
    assert type(m.Item.stock) is type(query.stock) is type(loaded.stock) is m.Stock
    many = m.Item.all().where(m.Item.stock > 0)
    assert type(m.Item.tags) is type(query.tags) is type(many.tags) is runtime.Many
    assert type(m.Item.tags.length()) is type(query.tags.length()) is runtime.Scalar
    assert type(loaded.tags) is list
    assert type(many.stock) is m.Stock
    assert type(query.where(m.Item.stock > 0).stock) is m.Stock
    assert type(query.stock - many.stock) is type(many.stock * 2) is runtime.Integer
    assert type(m.functions.increment(many.stock)) is runtime.Scalar
    assert type(m.functions.increment(query.stock)) is runtime.Scalar
    assert not getattr(m.Stock, "__parameters__", ())
    assert loaded.stock > 0 and not (loaded.stock < 0)
    assert type(loaded.stock - 1) is runtime.Integer and (loaded.stock - 1).value == 3
    assert loaded == loaded.model_copy(deep=True)
    assert loaded == m.Item.model_validate(loaded.model_dump())


def test_loaded_attribute_keys_and_display(generated: ModuleType) -> None:
    m = generated
    stock = m.Item(sku="I1", stock=3).stock
    assert str(stock) == "3" and repr(stock) == "Stock(3)"
    assert {stock: "found"}[m.Reading(3.0)] == {3: "found"}[stock]
    assert len({stock, m.Amount(Decimal("3.0")), 3}) == 1
    assert repr(stock - 1) == "Integer(2)" and hash(stock - 1) == hash(2)
    assert str(m.Sku("I1")) == "I1" and repr(m.Sku("I1")) == "Sku('I1')"
    assert repr(m.Flag(False)) == "Flag(False)"
    assert repr(m.Reading(-0.0)) == "Reading(-0.0)"
    amount = m.Amount(Decimal("2.5"))
    assert repr(amount) == "Amount(2.5)" and repr(amount + 0) == "Decimal(2.5)"
    for attr in (
        m.Day("2024-01-01"),
        m.Stamp("2024-01-01T00:00:00.000000001"),
        m.Zoned("2024-01-01T09:00:00+09:00[Asia/Seoul]"),
        m.Span("P1M"),
    ):
        assert str(attr) == attr.canonical
        assert repr(attr) == f"{type(attr).__name__}({attr.canonical!r})"
    for field in (m.Item.stock, m.Item.get("I1").stock, m.Item.all().stock, m.Item.stock - 1):
        with pytest.raises(TypeError, match="unhashable"):
            hash(field)


@pytest.mark.parametrize(
    ("name", "text", "native"),
    [
        ("Day", "2024-01-01", date(2024, 1, 1)),
        ("Stamp", "2024-01-01T00:00:00.123456", datetime(2024, 1, 1, microsecond=123456)),
        (
            "Zoned",
            "2024-01-01T09:00:00+09:00[Asia/Seoul]",
            datetime(2024, 1, 1, tzinfo=UTC),
        ),
        ("Span", "PT1.000001S", timedelta(seconds=1, microseconds=1)),
    ],
)
def test_native_temporal_keys(generated: ModuleType, name: str, text: str, native: object) -> None:
    wrap = getattr(generated, name)
    key = wrap(text)
    assert key == native and native == key and key == wrap(native)
    assert hash(key) == hash(native) == hash(wrap(native))
    assert {key: 1}[native] == {native: 1}[key]
    assert key != text and text != key


@pytest.mark.parametrize(
    ("name", "left", "right", "different"),
    [
        ("Day", "+10000-01-01", "+10000-01-01", "+10000-01-02"),
        (
            "Stamp",
            "2024-01-01T00:00:00.000000001",
            "2024-01-01T00:00:00.000000001",
            "2024-01-01T00:00:00",
        ),
        (
            "Zoned",
            "2024-01-01T00:00:00.000000001Z",
            "2024-01-01T09:00:00.000000001+09:00",
            "2024-01-01T09:00:00.000000002+09:00",
        ),
        (
            "Zoned",
            "+10000-01-02T03:00:00Z",
            "+10000-01-02T01:00:00-02:00",
            "+10000-01-02T03:00:01Z",
        ),
        ("Span", "P1M", "P1M", "P30D"),
        ("Span", "PT0.000000001S", "PT0.000000001S", "PT0.000000002S"),
    ],
)
def test_lossless_only_temporal_keys(
    generated: ModuleType, name: str, left: str, right: str, different: str
) -> None:
    wrap = getattr(generated, name)
    a, b = wrap(left), wrap(right)
    with pytest.raises(ValueError):
        _ = a.value
    assert a == b and b == a and hash(a) == hash(b)
    assert {a: 1}[b] == 1
    assert a != wrap(different) and a != left and left != a


def test_zoned_key_across_python_year_boundary(generated: ModuleType) -> None:
    outside = generated.Zoned("+10000-01-01T01:00:00+02:00")
    native = datetime(9999, 12, 31, 23, tzinfo=UTC)
    assert outside == generated.Zoned(native) and outside == native
    assert hash(outside) == hash(native)


def test_plan_field_rejects_value_access(generated: ModuleType) -> None:
    with pytest.raises(TypeBridgeError, match="step_field_has_no_value"):
        _ = generated.Item.get("x").stock.value


def test_plan_condition_rejects_truth_testing(generated: ModuleType) -> None:
    with pytest.raises(TypeBridgeError, match="condition_used_as_bool"):
        bool(generated.Item.get("x").stock > 0)


def test_class_field_requires_its_owner(generated: ModuleType) -> None:
    with pytest.raises(TypeBridgeError, match="step_class_field_owner_mismatch"):
        generated.Item.where(generated.Meter.stock > 0)


def test_query_rejected_where_loaded_model_required(generated: ModuleType) -> None:
    m = generated
    query = m.Item.get("x")
    loaded = m.Item(sku="x", stock=4)
    with pytest.raises(TypeError):
        len(query)
    for use in (
        lambda: bool(query),
        lambda: list(iter(m.Item.all())),
        lambda: query.model_dump(),
        lambda: query.model_dump_json(),
        lambda: query.encode_create(),
        lambda: query.encode_snapshot(),
        lambda: query.model_fields_set,
        lambda: query.deleted,
        lambda: query.unknown,
        lambda: query.runtime_values(),
        lambda: vars(query),
        lambda: dict(query),
        lambda: loaded == query,
        lambda: query == query,
        lambda: hash(query),
        lambda: copy.copy(query),
        lambda: copy.deepcopy(query),
        lambda: pickle.dumps(query),
        lambda: query.model_copy(),
        lambda: setattr(query, "stock", loaded.stock),
        lambda: delattr(query, "stock"),
        lambda: m.Purchase(product=query),
        lambda: m.Basket(entries=[query]),
        lambda: m.Item.model_validate(query),
        lambda: m.Item.__tb_registry__.validate_create(m.Item, query),
        lambda: m.Item.__tb_registry__.encode("snapshot", query),
    ):
        with pytest.raises(TypeBridgeError) as refused:
            use()
        assert refused.value.code == "step_binding_requires_loaded_model"


def test_binding_display(generated: ModuleType) -> None:
    m = generated
    item = m.Item.get("I1")
    for operand, expected in (
        (item, "<binding Item>"),
        (m.Item.get(m.Sku("I1")), "<binding Item>"),
        (m.Item.all(), "<binding Item>"),
        (m.FinalItem.exact(), "<binding FinalItem>"),
        (m.Item.where(m.Item.stock > 0).limit(1), "<binding Item>"),
        (m.Item.stock, "<plan field Item.stock>"),
        (item.stock, "<plan field Item.stock>"),
        (item.iid, "<plan field Item.iid>"),
        (m.Item.all().stock, "<plan field Item.stock>"),
        (m.Purchase.all().product, "<plan field Purchase.product>"),
        (item.stock - 1, "<plan expression integer>"),
    ):
        assert repr(operand) == str(operand) == format(operand) == expected
        assert f"{operand:>40}" == expected.rjust(40)
        assert format(operand, "d") == expected


def test_constant_groups_and_counts_use_native_values(
    generated: ModuleType, foreign: ModuleType
) -> None:
    m = generated
    items = m.Item.all()
    for key in (
        True,
        5,
        1.5,
        Decimal("3.75"),
        "one",
        date(2026, 1, 3),
        datetime(2026, 1, 3, 4, 5),
        datetime(2026, 1, 3, 4, 5, tzinfo=UTC),
        timedelta(seconds=5),
        Iid("0x1e00000000000000000000"),
        m.Stock(5),
    ):
        step = items.group_by(key).reduce(m.count(), m.count(items.colour))
        assert json.loads(step._program().result_json()) == {
            "kind": "values",
            "groups": 1,
            "reducers": ["count", "count"],
        }
        text = str(step.explain())
        assert " groupby " in text and "try {" in text
        assert "= count, " in text and "= count(" in text
    for value in (None, {"bad": 5}, [5]):
        with pytest.raises(TypeBridgeError) as caught:
            items.group_by(value).reduce(m.count())
        assert caught.value.code == "query_plan_step_value_unbound"
    for field in ("stock", m.Stock(1)):
        with pytest.raises(TypeBridgeError) as caught:
            items.reduce(m.count(field))
        assert caught.value.code == "query_plan_step_value_unbound"
    for key in (foreign.Stock(5), foreign.Item.all().stock):
        with pytest.raises(TypeBridgeError) as mismatch:
            items.group_by(key).reduce(m.count())
        assert mismatch.value.code == "generated_token_package_mismatch"
    with pytest.raises(TypeBridgeError) as mismatch:
        items.reduce(m.count(foreign.Item.all().stock))
    assert mismatch.value.code == "generated_token_package_mismatch"


def test_composed_steps_use_the_native_program(generated: ModuleType) -> None:
    m = generated
    item = m.Item.get("A")
    items = m.Item.all()
    purchases = m.Purchase.where(m.Purchase.product == item)
    select = m.select
    # A key lookup answers TypeDB's rows; only first() and one() narrow.
    assert json.loads(item._program().result_json())["kind"] == "rows"
    assert json.loads(select(item)._program().result_json())["kind"] == "rows"
    assert json.loads(item.first()._program().result_json())["kind"] == "optional"
    assert json.loads(item.one()._program().result_json())["kind"] == "one"
    for selection in (select(item), select(items), m.plan(items, select(item))):
        assert not hasattr(selection, "reduce")
    for step, kind in (
        (items.first(), "optional"),
        (items.one(), "one"),
        # A literal insert answers its rows, also behind a match.
        (m.plan(items, m.Item.insert(sku="new", stock=1)), "rows"),
        (m.Item.insert(sku="a", stock=1), "rows"),
        (m.Item.insert(sku="a", stock=1).one(), "one"),
        (m.Item.put(sku="b", stock=2), "rows"),
        (select(items.set(stock=0)), "rows"),
        (select(items.set(stock=0)).count(), "count"),
        (select(item, items).count(), "count"),
        (select(items).distinct().exists(), "exists"),
        (items.set(stock=3).count(), "count"),
        (select(items.stock + 1), "rows"),
        (select(items), "rows"),
        (m.plan(item, select(item)), "rows"),
        (select(item, m.optional(purchases)), "rows"),
        (item.exists(), "exists"),
        (item.reduce(m.count()), "values"),
        (select(item.limit(1), m.collect(purchases)), "rows"),
        (item.limit(1).count(), "count"),
        (m.cross(items, m.Meter.all()), "rows"),
    ):
        program = step._program()
        assert json.loads(program.result_json())["kind"] == kind
        explanation = step.explain()
        assert isinstance(explanation, ExecutionProgramExplanation)
        assert str(explanation) == program.explain_text()
        assert asdict(explanation) == {
            "provisional": None,
            "possible_statement_limit_refusal": None,
            "lints": None,
            **json.loads(program.explain_json()),
        }

    # The items named again after the insert are the rows' items, still in
    # scope: matched once, the insert once per item row, and `$item`
    # fetched after it, as TypeDB keeps `$item` across the insert.
    reread = m.plan(items, m.Item.insert(sku="new", stock=1), items)
    assert json.loads(reread._program().result_json())["kind"] == "rows"
    statement = str(reread.explain()).split("\n\n")[0]
    assert statement.count("isa item;") == 1, statement
    assert statement.index("insert $item_2") < statement.index("fetch"), statement

    hydrated = m.plan(item, select(item, purchases))
    program = hydrated._program()
    text = str(hydrated.explain())
    assert "\n\n{hydration_iids}" in text
    assert text == program.explain_text()
    assert str(ExecutionProgramExplanation.from_json(program.explain_json())) == text

    optional_value = select(item, m.optional(purchases), purchases.code)
    assert json.loads(optional_value._program().result_json())["columns"][-1] == {
        "kind": "value",
        "optional": True,
    }
    assert json.loads(
        items.group_by(items.sku).reduce(m.sum_(items.stock), m.count())._program().result_json()
    ) == {"kind": "values", "groups": 1, "reducers": ["sum", "count"]}
    assert json.loads(items.reduce(m.mean(items.stock))._program().result_json())["groups"] == 0
    # A binding key groups by the thing, TypeQL's `groupby $item`: the core
    # answers rows of the item and its reductions, and the layout says how
    # many leading cells are keys.
    by_item = items.group_by(items, items.sku).reduce(m.count())
    assert [
        column["kind"] for column in json.loads(by_item._program().result_json())["columns"]
    ] == ["model", "value", "value"]
    keys, (item_slot, sku_slot, count_slot) = cast(Any, by_item._layout)
    assert (keys, item_slot, sku_slot[0], count_slot) == (2, None, "string", ("count", int))
    assert "groupby $item" in str(items.group_by(items).reduce(m.count()).explain())
    page = items.sort(m.Item.sku.desc()).offset(1).limit(2)
    assert select(page.stock + 1)._program().plan_bytes() == (
        m.plan(page, select(items.stock + 1))._program().plan_bytes()
    )
    filtered = page.where(items.stock > 0)
    native = (
        filtered._thing.step()
        .sort([(filtered._thing.field("sku"), "descending")])
        .offset(1)
        .limit(2)
    )
    assert (
        filtered._program().plan_bytes()
        == _StepProgram(native, m.Item.__tb_registry__).plan_bytes()
    )
    assert (
        filtered.delete()._program().plan_bytes()
        == _StepProgram(native.delete(filtered._thing), m.Item.__tb_registry__).plan_bytes()
    )

    # A written column contributes its stage once, including when the caller
    # explicitly puts that same write in the prefix.
    write = items.set(stock=0)
    projected = m.select(write)
    assert m.plan(write, projected)._prefix == projected._prefix == (write._step,)


def test_composed_steps_report_invalid_scopes(generated: ModuleType) -> None:
    m = generated
    items = m.Item.all()
    purchases = m.Purchase.where(m.Purchase.product == items)
    for make in (
        lambda: m.Item.where(5),
        lambda: items.where(items.stock > 0, True),
        lambda: items.sort("stock"),
        lambda: items.reduce("count"),
        lambda: m.select("bad"),
        lambda: m.plan(items, items.stock),
        lambda: m.plan(12, items),
        lambda: m.optional(m.Item(sku="a", stock=1)),
    ):
        with pytest.raises(TypeError):
            make()
    for make, code in (
        (lambda: m.plan(items.exists(), items).explain(), "query_plan_step_result_early"),
        (lambda: m.plan(items.first(), items).explain(), "query_plan_step_narrowed_early"),
        (lambda: m.select(), "query_plan_output_limit"),
        (lambda: items.limit("3"), "step_window_range"),
        (lambda: items.limit(-1), "step_window_range"),
        (lambda: items.offset(1 << 64), "step_window_range"),
        (lambda: m.collect(purchases.limit(1)), "step_scoped_column_window"),
        (
            lambda: m.select(items, m.collect(purchases), m.collect(purchases)).explain(),
            "query_plan_step_collect_scope",
        ),
        (
            lambda: m.select(items, m.collect(purchases), purchases.iid).explain(),
            "query_plan_step_collect_scope",
        ),
        (lambda: m.select(m.Item.stock), "query_plan_step_value_unbound"),
    ):
        with pytest.raises(TypeBridgeError) as caught:
            make()
        assert caught.value.code == code
    # Items beside meters that nothing relates are every pair, as TypeDB
    # answers them: a lint, not a refusal.
    lints = m.select(items, m.Meter.all()).explain().lints or []
    assert [lint["code"] for lint in lints] == ["lint_disconnected"]
