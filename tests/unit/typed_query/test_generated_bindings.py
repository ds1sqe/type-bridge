"""Compile generated model predicates through the installed schema and real recorder."""

import importlib
import json
import subprocess
from collections.abc import Iterator
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path
from types import ModuleType
from zoneinfo import ZoneInfo

import pytest
from type_bridge_core import Iid, TypeBridgeError, _step_select, _StepProgram, _StepThing

ROOT = Path(__file__).resolve().parents[3]


@pytest.fixture(scope="module")
def models(tmp_path_factory: pytest.TempPathFactory) -> Iterator[ModuleType]:
    stage = tmp_path_factory.mktemp("step-bindings")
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
            str(ROOT / "type-bridge-core/crates/schema-codegen/tests/acceptance/schema.yaml"),
            str(stage / "binding_models"),
        ],
        check=True,
    )
    with pytest.MonkeyPatch.context() as patch:
        patch.syspath_prepend(str(stage))
        yield importlib.import_module("binding_models.models")


def test_roots_refinements_and_key(models: ModuleType) -> None:
    person = models.Person.get(models.Identifier("A"))
    other = models.Person.all()
    refined = other.where(models.Person.score >= person.score)
    assert refined._thing.same(other._thing)
    assert not other._thing.same(person._thing)
    assert not other._thing.same(models.Person.all()._thing)
    assert not hasattr(models.Actor, "exact")
    assert not hasattr(models.Person, "subtypes")
    assert not hasattr(models.Actor, "get")
    assert not hasattr(models.Counter, "get")

    selection = _step_select([("model", person._thing), ("model", refined._thing)])
    program = _StepProgram(selection, models.Person.__tb_registry__)
    assert json.loads(program.explain_json())["steps"]
    query = json.loads(program.plan_bytes()[0])
    patterns = query["pipeline"][0]["patterns"]
    roots = [p for p in patterns if p["kind"] == "isa"]
    assert len(roots) == 2 and all(p["include_subtypes"] for p in roots)
    assert query["given_rows"] == [[{"kind": "string", "value": "A"}]]
    assert {p["owner"] for p in patterns if p.get("attribute_id") == "score"} == {
        root["binding"] for root in roots
    }

    def patterns_of(thing: _StepThing) -> list[dict[str, object]]:
        stmt = _StepProgram(thing.step().count(), models.Person.__tb_registry__)
        return json.loads(stmt.plan_bytes()[0])["pipeline"][0]["patterns"]

    assert [
        p["include_subtypes"]
        for p in patterns_of(models.Person.exact()._thing)
        if p["kind"] == "isa"
    ] == [False]
    family = models.Actor.all()
    assert json.loads(
        _StepProgram(family._thing.step(), models.Person.__tb_registry__).explain_json()
    )["steps"]
    for condition, inclusive in (
        (family.is_(models.Person), True),
        (family.is_exact(models.Person), False),
    ):
        roots = [p for p in patterns_of(family.where(condition)._thing) if p["kind"] == "isa"]
        assert [(p["type_id"], p["include_subtypes"]) for p in roots] == [
            ({"kind": "entity", "label": "actor"}, True),
            ({"kind": "entity", "label": "person"}, inclusive),
        ]
    exact = models.Person.get_exact("A")
    assert [p["include_subtypes"] for p in patterns_of(exact._thing) if p["kind"] == "isa"] == [
        False
    ]
    assert not any(p.get("comparator") == "greater_or_equal" for p in patterns_of(other._thing))


def test_role_links_and_directed_path(models: ModuleType) -> None:
    a = models.Person.get("A")
    b = models.Person.all()
    role = models.Employment.employee
    relation = models.Employment.where(role == a)
    registry = models.Person.__tb_registry__
    query = json.loads(_StepProgram(relation._thing.step(), registry).plan_bytes()[0])
    links = [p for p in query["pipeline"][0]["patterns"] if p["kind"] == "links"]
    assert len(links) == 1 and links[0]["players"][0]["role"]["label"] == "employee"
    with pytest.raises(TypeBridgeError, match="step_binding_requires_loaded_model"):
        _ = relation.member
    assert not hasattr(models, "qualifying_score")
    assert not hasattr(models.functions, "find_events")

    edge = models.NetworkLink
    path = models.reachable(a, b, edge, edge.origin, edge.destination, minimum=1, maximum=3)
    program = _StepProgram(b.where(path)._thing.step(), registry)
    query = json.loads(program.plan_bytes()[0])
    (pat,) = [p for p in query["pipeline"][0]["patterns"] if p["kind"] == "reachable"]
    assert pat["role_from"]["label"] == "origin"
    assert pat["role_to"]["label"] == "destination"
    assert (pat["min_depth"], pat["max_depth"]) == (1, 3)

    with pytest.raises(TypeBridgeError, match="reachable_role_owner_mismatch"):
        models.reachable(a, b, edge, role, edge.destination, minimum=1, maximum=2)


def test_thing_function_operand(models: ModuleType) -> None:
    score = models.functions.qualifying_score
    one = models.Person.get("A")
    stmt = models.select(score(one, 3))
    step = stmt.explain().steps[0]
    assert step["kind"] == "bound"
    assert "qualifying-score($person," in step["plan"]["statements"][0]
    with pytest.raises(TypeError, match="Person binding"):
        score(models.Employment.all(), 3)


def test_conditions_and_scalar_domains(models: ModuleType) -> None:
    p = models.Person
    bound = p.all()
    score = p.score
    text = p.identifier
    decimal = p.val_decimal
    predicates = [
        (score > 0) | (score <= models.Score(3)),
        ~(score != 2),
        p.aliases.absent() & p.nickname.present(),
        p.iid == Iid("0x1e00000000000000000001"),
        bound.iid == bound.iid,
        text.contains("a"),
        text.starts_with("a"),
        text.ends_with("b"),
        text.like("a.*"),
        text.length() >= 0,
        p.val_bool == False,  # noqa: E712
        (score + decimal).abs() >= Decimal("1.23"),
        (score - 1) > 0,
        (10 - score) > 0,
        (decimal * p.val_double) < 3.0,
        (score / 2).floor() == 1,
        (score**2).ceil() < 4,
        (score % 3) >= 0,
        (decimal % 2).round() != 0,
        score.min(3) <= score.max(4),
        abs(decimal) > 0,
        p.val_date < date(2030, 1, 1),
        p.val_datetime >= datetime(2020, 1, 1),
        p.val_datetime_tz < datetime(2030, 1, 1, tzinfo=timezone(timedelta(hours=2))),
        p.val_duration == "P1M",
        p.val_duration != timedelta(days=1),
    ]
    for predicate in predicates:
        stmt = _StepProgram(bound.where(predicate)._thing.step(), p.__tb_registry__)
        assert json.loads(stmt.explain_json())["steps"]
    with pytest.raises(TypeBridgeError, match="query_plan_invalid_iid"):
        p.where(p.iid == Iid("0xa1")).explain()
    zoned = datetime(2025, 10, 26, 2, 15, fold=1, tzinfo=ZoneInfo("Europe/Paris"))
    native = p.where(p.val_datetime_tz == zoned)
    exact = p.where(p.val_datetime_tz == "2025-10-26T02:15:00+01:00[Europe/Paris]")
    assert (
        _StepProgram(native._thing.step(), p.__tb_registry__).plan_bytes()
        == _StepProgram(exact._thing.step(), p.__tb_registry__).plan_bytes()
    )
    with pytest.raises(TypeBridgeError, match="condition_used_as_bool"):
        bool(score > 0)
    with pytest.raises(TypeBridgeError, match="step_class_field_owner_mismatch"):
        p.where(models.Counter.counter_value > 1)
