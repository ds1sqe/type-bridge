"""Python half of ``tests/contracts/diagnostic-json.json``.

A ``TypeBridgeError`` carries one attribute per key of the core's error
form, so the attributes rebuild that form (each case's ``error``) exactly as
Node's native error message gives it. Two marshalling steps: integer detail
values (``count``, ``byte_count``, ``signed``, ``long``) are Python ``int``
on the exception and decimal strings in the JSON form, and ``failure`` is a
``Failure`` instance.
"""

import dataclasses
import json
from collections.abc import Mapping
from pathlib import Path

import pytest
from type_bridge_core import (
    JsonValue,
    MatchSessionHandle,
    PlanAuthority,
    TypeBridgeError,
    canonical_enum_spelling,
)

from tests.unit.typed_query.test_diagnostic_golden import _registry

GOLDEN = json.loads(
    (Path(__file__).parents[3] / "tests" / "contracts" / "diagnostic-json.json").read_text()
)
ERROR_KEYS = ("category", "code", "message", "path", "details", "failure", "retry_safe")
INTEGER_DETAIL_KINDS = frozenset({"count", "byte_count", "signed", "long"})


def _expected(case_id: str) -> dict[str, object]:
    case = next(case for case in GOLDEN["cases"] if case["id"] == case_id)
    return {key: case["error"][key] for key in ERROR_KEYS}


def _json_details(details: Mapping[str, Mapping[str, JsonValue]]) -> dict[str, object]:
    """Rebuild the JSON form of exception ``details``: integers become decimal strings."""
    form: dict[str, object] = {}
    for name, detail in details.items():
        if detail["kind"] in INTEGER_DETAIL_KINDS:
            assert type(detail["value"]) is int, (name, detail)
            detail = {**detail, "value": str(detail["value"])}
        form[name] = detail
    return form


def _form(error: TypeBridgeError) -> dict[str, object]:
    form: dict[str, object] = {key: getattr(error, key) for key in ERROR_KEYS}
    form["details"] = _json_details(error.details)
    form["failure"] = None if error.failure is None else dataclasses.asdict(error.failure)
    return form


def test_group_key_cap_is_the_golden_error_form() -> None:
    session = MatchSessionHandle(_registry())
    person = session.exact("person")
    query = session.query(session.positional([person.one()]))
    with pytest.raises(TypeBridgeError) as raised:
        query.check_group_fields([person.field("name")] * 17)
    assert _form(raised.value) == _expected("group_keys.seventeen")


def test_unknown_enum_value_is_the_golden_error_form() -> None:
    with pytest.raises(TypeBridgeError) as raised:
        canonical_enum_spelling("sort_direction", "sideways")
    assert _form(raised.value) == _expected("unknown_enum_value.sort_direction")


def test_malformed_schema_authority_is_the_golden_error_form() -> None:
    with pytest.raises(TypeBridgeError) as raised:
        PlanAuthority(b"{", "scope", "profile")
    assert _form(raised.value) == _expected("contract.malformed_canonical_json")
