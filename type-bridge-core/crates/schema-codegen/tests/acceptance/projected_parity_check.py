#!/usr/bin/env python3
"""Produce Python's provider-free Projected projected parity report."""

from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import stat
import struct
import sys
from collections.abc import Mapping, Sequence
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from pathlib import Path
from typing import Any

REPORT_FORMAT = "typebridge.projected-parity-report/v1"
# The models TypeDB version matrix: the report's profile and the semantic
# fingerprint the local package must carry.
PROFILE_MATRIX_RELATIVE = "scripts/ci/sdk_profile_matrix.py"
OUTPUT_ENV = "TYPE_BRIDGE_PROJECTED_PARITY_REPORT"
PACKAGE_ROOT_ENV = "TYPE_BRIDGE_PROJECTED_PYTHON_PACKAGE_ROOT"
REPOSITORY_ROOT_ENV = "TYPE_BRIDGE_PROJECTED_REPOSITORY_ROOT"
MAX_REPORT_BYTES = 256 * 1024
MAX_AUTHORITY_BYTES = 1024 * 1024
SCHEMA_RELATIVE = "tests/contracts/sdk_conformance/models/schema.yaml"
JOURNEY_RELATIVE = "tests/contracts/sdk_conformance/models/journey.json"


class ProducerError(RuntimeError):
    """A stable fail-closed producer rejection."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code


def _canonical_json(value: object) -> bytes:
    try:
        text = json.dumps(
            value,
            allow_nan=False,
            ensure_ascii=False,
            separators=(",", ":"),
            sort_keys=True,
        )
    except (RecursionError, TypeError, ValueError) as error:
        raise ProducerError("invalid_report_value", "report cannot be canonicalized") from error
    return text.encode()


def _canonical(value: object) -> bytes:
    return _canonical_json(value) + b"\n"


def _bounded_regular_bytes(path: Path, label: str) -> bytes:
    try:
        metadata = path.lstat()
    except OSError as error:
        raise ProducerError("invalid_authority", f"{label} cannot be inspected") from error
    if stat.S_ISLNK(metadata.st_mode) or not stat.S_ISREG(metadata.st_mode):
        raise ProducerError("invalid_authority", f"{label} must be a regular file")
    if metadata.st_size > MAX_AUTHORITY_BYTES:
        raise ProducerError("authority_size_limit", f"{label} is too large")
    try:
        raw = path.read_bytes()
    except OSError as error:
        raise ProducerError("invalid_authority", f"{label} cannot be read") from error
    if len(raw) > MAX_AUTHORITY_BYTES:
        raise ProducerError("authority_size_limit", f"{label} is too large")
    return raw


def _source_identity(root: Path, relative: str, label: str) -> dict[str, str]:
    raw = _bounded_regular_bytes(root / relative, label)
    return {"path": relative, "sha256": hashlib.sha256(raw).hexdigest()}


def _output_path(environment: Mapping[str, str] = os.environ) -> Path:
    value = environment.get(OUTPUT_ENV)
    if value is None or not value:
        raise ProducerError("missing_output_path", f"{OUTPUT_ENV} must be set")
    path = Path(value)
    if not path.is_absolute():
        raise ProducerError("invalid_output_path", "report path must be absolute")
    if path.name in {"", ".", ".."}:
        raise ProducerError("invalid_output_path", "report path must name a file")
    return path


def _publish_report(path: Path, report: object) -> None:
    payload = _canonical(report)
    if len(payload) > MAX_REPORT_BYTES:
        raise ProducerError("report_size_limit", "canonical report is too large")
    try:
        parent = path.parent.lstat()
    except OSError as error:
        raise ProducerError("invalid_output_parent", "report parent cannot be inspected") from error
    if stat.S_ISLNK(parent.st_mode) or not stat.S_ISDIR(parent.st_mode):
        raise ProducerError("invalid_output_parent", "report parent must be a real directory")
    try:
        with path.open("xb") as destination:
            destination.write(payload)
            destination.flush()
            os.fsync(destination.fileno())
    except FileExistsError as error:
        raise ProducerError("output_exists", "report destination already exists") from error
    except OSError as error:
        raise ProducerError("output_write_failed", "report could not be written") from error


def _type_id(kind: str, label: str) -> dict[str, str]:
    return {"kind": kind, "label": label}


def _value(kind: str, value: object) -> dict[str, object]:
    return {"kind": kind, "value": value}


_ADA_SCALARS = {
    "boolean": False,
    "date": date(2026, 8, 12),
    "datetime": datetime(2026, 8, 12, 9, 30),
    "datetime_tz": datetime(2026, 8, 12, 9, 30, tzinfo=UTC),
    "decimal": Decimal("38.5"),
    "double": 38.0,
    "duration": timedelta(seconds=38),
    "long": 38,
    "string": "Ada",
}


def _wire_scalar(kind: str, value: object) -> dict[str, object]:
    if kind == "double" and type(value) is float:
        return {"bits": struct.pack(">d", value).hex(), "kind": kind}
    if kind == "long" and type(value) is int:
        return _value(kind, str(value))
    if kind == "boolean" and type(value) is bool:
        return _value(kind, value)
    if kind == "date" and type(value) is date:
        return _value(kind, value.isoformat())
    if kind == "datetime" and type(value) is datetime and value.tzinfo is None:
        return _value(kind, value.isoformat())
    if kind == "datetime_tz" and type(value) is datetime and value.tzinfo is not None:
        offset = value.utcoffset()
        if offset != timedelta(0):
            raise AssertionError("Projected fixture requires the authored UTC datetime")
        return _value(
            kind,
            {
                "effective_offset_seconds": 0,
                "local": value.replace(tzinfo=None).isoformat(),
                "zone": {"kind": "utc"},
            },
        )
    if kind == "decimal" and type(value) is Decimal:
        return _value(kind, str(value))
    if kind == "duration" and type(value) is timedelta:
        if value.microseconds != 0 or value.days != 0 or value.seconds != 38:
            raise AssertionError("Projected fixture requires its authored exact duration")
        return _value(kind, "PT38S")
    if kind == "string" and type(value) is str:
        return _value(kind, value)
    raise AssertionError(f"unexpected {kind} scalar {value!r}")


def _report_scalar(kind: str, value: object) -> dict[str, object]:
    wire = _wire_scalar(kind, value)
    if kind == "datetime_tz":
        assert type(value) is datetime
        return _value(kind, value.isoformat().replace("+00:00", "Z"))
    return wire


def _make_person(
    package: Any,
    identifier: str = "data-ada",
    *,
    nickname: str = "Ada",
    aliases: Sequence[str] = ("analyst", "mathematician"),
    score: int = 38,
    **extra: object,
) -> object:
    values: dict[str, object] = {
        "aliases": [package.Aliases(alias) for alias in aliases],
        "foo__bar": package.FooBar(1),
        "identifier": package.Identifier(identifier),
        "nickname": package.Nickname(nickname),
        "score": package.Score(score),
        "score__gte": package.ScoreGte(2),
        "val_bool": package.ValBool(_ADA_SCALARS["boolean"]),
        "val_constrained": package.ValConstrained(score),
        "val_date": package.ValDate(_ADA_SCALARS["date"]),
        "val_datetime": package.ValDatetime(_ADA_SCALARS["datetime"]),
        "val_datetime_tz": package.ValDatetimeTz(_ADA_SCALARS["datetime_tz"]),
        "val_decimal": package.ValDecimal(_ADA_SCALARS["decimal"]),
        "val_double": package.ValDouble(_ADA_SCALARS["double"]),
        "val_duration": package.ValDuration(_ADA_SCALARS["duration"]),
    }
    values.update(extra)
    return package.Person(**values)


def _expect_rejection(
    action: Any,
    *,
    exception_names: Sequence[str] = (),
    category: str | None = None,
    code: str | None = None,
) -> Exception:
    try:
        action()
    except Exception as error:
        if exception_names and type(error).__name__ not in exception_names:
            raise AssertionError(
                f"expected {exception_names}, received {type(error).__name__}"
            ) from error
        if category is not None and getattr(error, "category", None) != category:
            raise AssertionError(
                f"expected rejection category {category}, received "
                f"{getattr(error, 'category', None)}"
            ) from error
        if code is not None and getattr(error, "code", None) != code:
            raise AssertionError(
                f"expected rejection code {code}, received {getattr(error, 'code', None)}"
            ) from error
        return error
    raise AssertionError("provider-free projection probe unexpectedly succeeded")


def _model_label(value: object) -> str:
    type_id = json.loads(type(value).__type_id__)
    if not isinstance(type_id, dict) or not isinstance(type_id.get("label"), str):
        raise AssertionError("generated value has no canonical model label")
    return type_id["label"]


def _attribute_values(person: object) -> dict[str, dict[str, object]]:
    fields = {
        "boolean": "val_bool",
        "date": "val_date",
        "datetime": "val_datetime",
        "datetime_tz": "val_datetime_tz",
        "decimal": "val_decimal",
        "double": "val_double",
        "duration": "val_duration",
        "long": "score",
        "string": "nickname",
    }
    observations: dict[str, dict[str, object]] = {}
    for domain, field in fields.items():
        attribute = getattr(person, field)
        observations[domain] = _report_scalar(domain, attribute.value)
    return observations


def _facts(package: Any) -> dict[str, dict[str, Any]]:
    """Each model's member facts by member name, from the runtime projection."""
    projection = json.loads(package.RUNTIME_PROJECTION_JSON)
    return {
        model["id"]["label"]: {
            fact["target_name"]: fact
            for fact in model["query_tokens"]["fields"] + model["query_tokens"]["roles"]
        }
        for model in projection["models"]
        if "query_tokens" in model
    }


def _has_annotation(fact: Mapping[str, Any], kind: str) -> bool:
    return any(annotation["id"]["kind"]["kind"] == kind for annotation in fact["annotations"])


def _token_observation(fact: Mapping[str, Any], binding_name: str) -> dict[str, str]:
    owner = fact["id"]["owner"]
    attribute = fact["id"]["attribute"]
    return {
        "binding_name": binding_name,
        "canonical_attribute": f"attribute:{attribute}",
        "canonical_owner": f"{owner['kind']}:{owner['label']}",
        "owns_fact": f"{owner['label']}:{attribute}",
    }


def _stored(like: bytes, record: dict[str, object]) -> bytes:
    """Seal `record` as a store keeps it, under the schema and profile of `like`.

    Python gives a model value an iid only by decoding a stored record; the
    other SDKs hydrate one from an iid and field values instead.
    """
    envelope = json.loads(like)
    seal = envelope.pop("fingerprint")
    envelope["record"] = record

    def field(value: bytes) -> bytes:
        return struct.pack(">Q", len(value)) + value

    digest = hashlib.sha256(
        b"typebridge.fingerprint/v1\0"
        + field(seal["domain"].encode())
        + field(seal["canonicalization"].encode())
        + b"\1"  # a semantic profile follows
        + field(seal["semantic_profile"].encode())
        + field(_canonical_json(envelope))
    )
    envelope["fingerprint"] = seal | {"digest": digest.hexdigest()}
    return _canonical_json(envelope)


class _Store:
    """The records a store keeps; a value is read back by decoding its record.

    A relation's stored record embeds each player's stored record, so a
    player is stored before the relations it plays in.
    """

    def __init__(self) -> None:
        self._records: list[dict[str, Any]] = []

    def read(self, value: Any, iid: str) -> Any:
        envelope = value.encode_create()
        record = json.loads(envelope)["record"]
        record.update(kind=record["kind"].replace("_create", "_snapshot"), iid=iid)
        for role in record.get("roles", ()):
            for player in role["member"].get("values", ()):
                reference = player["reference"]
                if "iid" not in reference:  # named by its key: embed what is stored
                    stored = self._named(reference)
                    reference["iid"] = stored["iid"]
                    player.update(form="complete", fields=stored["fields"])
        self._records.append(record)
        return type(value).decode_snapshot(_stored(envelope, record))

    def _named(self, reference: Mapping[str, Any]) -> dict[str, Any]:
        for record in self._records:
            values = {
                json.dumps(field["identity"], sort_keys=True): field["member"].get("values")
                for field in record["fields"]
            }
            if record["type"] == reference["type"] and all(
                values.get(json.dumps(key["identity"], sort_keys=True)) == [key["value"]]
                for key in reference["keys"]
            ):
                return record
        raise AssertionError("a role player was not stored before its relation")


def _hydrated_observations(constructed: Mapping[str, Any]) -> dict[str, Any]:
    store = _Store()
    names = (
        "ada",
        "dana",
        "negative_robot",
        "positive_robot",
        "plain",
        "link",
        "interaction_person",
        "interaction_robot",
        "interaction_absent",
        "container",
    )
    return {
        name: store.read(constructed[name], f"0x{index:02x}") for index, name in enumerate(names, 1)
    }


def _stored_event(package: Any, iid: str) -> Any:
    """An event the store holds, as a reference to it reads."""
    reference = {"iid": iid, "keys": [], "type": _type_id("relation", "event")}
    like = _make_person(package).encode_create()
    return package.EventRef.decode_reference(
        _stored(like, {"kind": "reference", "reference": reference})
    )


def _constructed_observations(package: Any) -> dict[str, Any]:
    ada = _make_person(package)
    dana = _make_person(
        package,
        "data-dana",
        nickname="Dana",
        aliases=(),
        score=41,
        foo__bar=None,
        score__gte=None,
    )
    negative_robot = package.Robot(
        robot_id=package.RobotId(-7),
        val_constrained=package.ValConstrained(38),
    )
    positive_robot = package.Robot(
        robot_id=package.RobotId(7),
        val_constrained=package.ValConstrained(38),
    )
    plain = package.PlainActivity(participant=ada)
    link = package.NetworkLink(
        identifier=package.Identifier("network-link-ordered"),
        destination=dana,
        origin=ada,
        participant=[ada, dana],
    )
    interaction_person = package.Interaction(
        identifier=package.Identifier("interaction-person"),
        actor=ada,
        target=ada,
    )
    interaction_robot = package.Interaction(
        identifier=package.Identifier("interaction-robot"),
        actor=positive_robot,
        target=ada,
    )
    interaction_absent = package.Interaction(
        identifier=package.Identifier("interaction-absent"),
        target=ada,
    )
    container = package.Container(item=[_stored_event(package, "0x20")])
    return {
        "ada": ada,
        "container": container,
        "dana": dana,
        "interaction_absent": interaction_absent,
        "interaction_person": interaction_person,
        "interaction_robot": interaction_robot,
        "link": link,
        "negative_robot": negative_robot,
        "plain": plain,
        "positive_robot": positive_robot,
    }


def _constraint_observation(
    package: Any,
    constructed: Mapping[str, Any],
    facts: Mapping[str, Mapping[str, Any]],
) -> tuple[dict[str, object], Exception, Exception]:
    """Every rejection family is refused locally; no connection exists here.

    A value built with pydantic's `model_construct` skips validation, so its
    encode is where the projection's own required-member checks refuse it.
    """
    families: set[str] = set()

    def rejected(family: str, action: Any, **expected: Any) -> Exception:
        error = _expect_rejection(action, **expected)
        families.add(family)
        return error

    def without(value: Any, member: str) -> dict[str, object]:
        return {name: getattr(value, name) for name in type(value).model_fields if name != member}

    pydantic = {"exception_names": ("ValidationError",)}
    ada = constructed["ada"]
    rejected(
        "abstract_constructibility",
        lambda: package.Actor(),
        category="invalid_input",
        code="model_not_constructible",
    )
    rejected(
        "allowed_values",
        lambda: package.Nickname("Grace"),
        category="invalid_input",
        code="values_constraint_violation",
    )
    if "party_name" in package.Person.model_fields:
        raise AssertionError("person exposed a non-constructible ownership")
    rejected(
        "field_constructibility",
        lambda: _make_person(package, party_name=package.PartyName("Ada")),
        **pydantic,
    )

    if facts["person"]["nickname"]["declaring_id"]["owner"] != _type_id("entity", "actor"):
        raise AssertionError("person did not retain inherited nickname ownership")
    rejected(
        "inherited_owns",
        lambda: _make_person(package, nickname=package.Score(38)),
        category="invalid_input",
        code="wrong_scalar_domain",
    )

    playing_identity = json.dumps(
        {
            "player": _type_id("entity", "person"),
            "role": {"declaring_relation": "base-activity", "label": "participant"},
        },
        separators=(",", ":"),
        sort_keys=True,
    )
    if playing_identity not in package.PLAYING_FACTS:
        raise AssertionError("person did not retain its inherited playing fact")
    rejected(
        "inherited_plays",
        lambda: package.PlainActivity(participant=constructed["positive_robot"]),
        **pydantic,
    )

    role = facts["plain-activity"]["participant"]["role"]
    if role != {"declaring_relation": "base-activity", "label": "participant"}:
        raise AssertionError("plain activity lost its inherited role identity")
    inherited_relates = rejected(
        "inherited_relates",
        lambda: package.PlainActivity.model_construct().encode_create(),
        category="invalid_input",
        code="missing_required_role",
    )
    if inherited_relates.path[-1]["value"] != role:
        raise AssertionError("inherited role rejection lost its declaring identity")

    rejected(
        "invalid_player_type",
        lambda: package.Event(subject=constructed["positive_robot"]),
        **pydantic,
    )

    if facts["person"]["identifier"]["key"] is not True:
        raise AssertionError("person identifier lost its key fact")
    rejected(
        "key",
        lambda: package.Person.model_construct(**without(ada, "identifier")).encode_create(),
        category="invalid_input",
        code="missing_required_field",
    )

    rejected(
        "maximum_cardinality",
        lambda: _make_person(package, aliases=("one", "two", "three", "four")),
        category="invalid_input",
        code="field_cardinality_violation",
    )
    player_duplicate = rejected(
        "ordered_distinct_player",
        lambda: package.NetworkLink(
            identifier=package.Identifier("network-link-duplicate"),
            destination=constructed["dana"],
            origin=ada,
            participant=[ada, ada],
        ),
        category="invalid_input",
        code="ordered_distinct_duplicate",
    )
    scalar_duplicate = rejected(
        "ordered_distinct_scalar",
        lambda: _make_person(package, aliases=("analyst", "analyst")),
        category="invalid_input",
        code="ordered_distinct_duplicate",
    )

    rejected(
        "ownership_cardinality",
        lambda: package.Person.model_construct(**without(ada, "score")).encode_create(),
        category="invalid_input",
        code="missing_required_field",
    )
    attribute_error = rejected(
        "range",
        lambda: package.ValConstrained(81),
        category="invalid_input",
        code="range_constraint_violation",
    )
    assert attribute_error.path == [
        {"kind": "type", "value": _type_id("attribute", "val_constrained")}
    ]
    range_error = rejected(
        "range",
        lambda: _make_person(package, val_constrained=81),
        category="invalid_input",
        code="range_constraint_violation",
    )
    rejected(
        "regex",
        lambda: package.Nickname("ada"),
        category="invalid_input",
        code="regex_constraint_violation",
    )

    rejected(
        "required_cardinality",
        lambda: package.Counter.model_construct().encode_create(),
        category="invalid_input",
        code="missing_required_field",
    )
    rejected(
        "role_cardinality",
        lambda: package.Container(
            item=[_stored_event(package, iid) for iid in ("0x01", "0x02", "0x03")]
        ),
        category="invalid_input",
        code="role_cardinality_violation",
    )
    if "member" in package.Employment.model_fields:
        raise AssertionError("employment exposed its specialized-away role")
    rejected(
        "role_constructibility",
        lambda: package.Employment(member=ada),
        **pydantic,
    )
    rejected(
        "scalar_domain",
        lambda: package.Score(2**63),
        category="invalid_input",
        code="wrong_scalar_domain",
    )

    expected_families = {
        "abstract_constructibility",
        "allowed_values",
        "field_constructibility",
        "inherited_owns",
        "inherited_plays",
        "inherited_relates",
        "invalid_player_type",
        "key",
        "maximum_cardinality",
        "ordered_distinct_player",
        "ordered_distinct_scalar",
        "ownership_cardinality",
        "range",
        "regex",
        "required_cardinality",
        "role_cardinality",
        "role_constructibility",
        "scalar_domain",
    }
    if families != expected_families:
        raise AssertionError("projected rejection-family ledger is incomplete")

    scalar_labels = (
        "val_bool",
        "val_date",
        "val_datetime",
        "val_datetime_tz",
        "val_decimal",
        "val_double",
        "val_duration",
        "score",
        "nickname",
    )
    declarations = {
        model["id"]["label"]: model["declaration"]
        for model in json.loads(package.RUNTIME_PROJECTION_JSON)["models"]
    }
    scalar_domains = sorted(declarations[label]["value_type"] for label in scalar_labels)
    if len(set(scalar_domains)) != len(scalar_labels):
        raise AssertionError("generated package did not expose all nine scalar domains")

    if facts["person"]["aliases"]["unique"] is not True:
        raise AssertionError("generated projection did not retain provider-owned uniqueness")
    range_path, field_path = range_error.path
    range_type = range_path["value"]
    field = field_path["value"]
    actual = range_error.details["actual"]
    maximum = range_error.details["maximum"]

    return (
        {
            "provider_enforced_families": [
                {
                    "family": "unique",
                    "local_preflight": "not_applicable",
                    "projection_fact_retained": True,
                    "provider_enforced": True,
                }
            ],
            "rejection_families": [
                {
                    "family": family,
                    "rejected": True,
                    "rejected_before_provider_io": True,
                }
                for family in sorted(families)
            ],
            "representative_diagnostic": {
                "category": range_error.category,
                "code": range_error.code,
                "details": {
                    "actual": {"kind": actual["kind"], "value": str(actual["value"])},
                    "maximum": {
                        "kind": maximum["kind"],
                        "value": str(maximum["value"]),
                    },
                },
                "path": [
                    {
                        "kind": range_path["kind"],
                        "value": f"{range_type['kind']}:{range_type['label']}",
                    },
                    {
                        "kind": field_path["kind"],
                        "value": f"{field['owner']['label']}:{field['attribute']}",
                    },
                ],
                "provider_calls": 0,
            },
            "scalar_domains": scalar_domains,
        },
        scalar_duplicate,
        player_duplicate,
    )


def _foreign_record_rejection(package: Any, foreign: Any) -> tuple[Exception, bool]:
    """The local package's public decode refuses a foreign package's record.

    It is refused by its schema identity, before any value is published.
    """
    record = foreign.Identifier("data-ada").encode_attribute()
    published: list[object] = []
    error = _expect_rejection(
        lambda: published.append(package.Identifier.decode_attribute(record)),
        category="invalid_input",
        code="projected_record_schema_mismatch",
    )
    return error, bool(published)


def _duplicate_observation(error: Exception) -> tuple[int, int]:
    details = getattr(error, "details", None)
    if not isinstance(details, dict):
        raise AssertionError("ordered duplicate diagnostic lost its details")
    first = details.get("first_index")
    duplicate = details.get("duplicate_index")
    if not isinstance(first, dict) or not isinstance(duplicate, dict):
        raise AssertionError("ordered duplicate diagnostic lost its indices")
    if first.get("kind") != "count" or duplicate.get("kind") != "count":
        raise AssertionError("ordered duplicate diagnostic changed its index domains")
    first_value = first.get("value")
    duplicate_value = duplicate.get("value")
    # Count details are Python ints on the exception (decimal strings only in
    # the JSON form).
    if not all(type(value) is int and value >= 0 for value in (first_value, duplicate_value)):
        raise AssertionError("ordered duplicate diagnostic indices are not counts")
    return first_value, duplicate_value


def _build_report(
    root: Path, package: Any, foreign: Any, semantic_profile: str
) -> dict[str, object]:
    facts = _facts(package)
    constructed = _constructed_observations(package)
    hydrated = _hydrated_observations(constructed)
    constraints, scalar_duplicate, player_duplicate = _constraint_observation(
        package, constructed, facts
    )
    local_construction = type(constructed["ada"]) is package.Person
    local_hydration = type(hydrated["ada"]) is package.Person
    if not local_construction or not local_hydration:
        raise AssertionError("local package construction or hydration changed its exact class")

    authored_scalars = {
        domain: _report_scalar(domain, value) for domain, value in _ADA_SCALARS.items()
    }
    constructed_scalars = _attribute_values(constructed["ada"])
    hydrated_scalars = _attribute_values(hydrated["ada"])
    if authored_scalars != constructed_scalars or constructed_scalars != hydrated_scalars:
        raise AssertionError("canonical scalar construction and hydration diverged")

    foo_fact = facts["person"]["foo__bar"]
    score_gte_fact = facts["person"]["score__gte"]
    generated_tokens = [
        _token_observation(foo_fact, "foo__bar"),
        _token_observation(score_gte_fact, "score__gte"),
    ]
    token_identities_distinct = (
        package.Person.foo__bar is not package.Person.score__gte
        and foo_fact["id"] != score_gte_fact["id"]
    )
    # Optional fields carry the selected attribute's package identity.
    package_branded = (
        package.Person.foo__bar._attribute_type is package.FooBar
        and foreign.Person.foo__bar._attribute_type is foreign.FooBar
        and package.Person.score__gte._attribute_type is package.ScoreGte
        and foreign.Person.score__gte._attribute_type is foreign.ScoreGte
        and package.FooBar is not foreign.FooBar
        and package.ScoreGte is not foreign.ScoreGte
    )
    if not token_identities_distinct or not package_branded:
        raise AssertionError("generated field token identities are not exact and package-owned")

    inherited_role = facts["plain-activity"]["participant"]["role"]
    constructed_plain = constructed["plain"]
    hydrated_plain = hydrated["plain"]
    inherited_constructed = (
        _model_label(constructed_plain) == "plain-activity"
        and _model_label(constructed_plain.participant) == "person"
    )
    inherited_hydrated = (
        _model_label(hydrated_plain) == "plain-activity"
        and _model_label(hydrated_plain.participant) == "person"
    )
    role_identity_preserved = inherited_role == {
        "declaring_relation": "base-activity",
        "label": "participant",
    }
    if not inherited_constructed or not inherited_hydrated or not role_identity_preserved:
        raise AssertionError("inherited abstract relation role did not round-trip exactly")

    negative_constructed = constructed["negative_robot"].robot_id.value
    positive_constructed = constructed["positive_robot"].robot_id.value
    negative_hydrated = hydrated["negative_robot"].robot_id.value
    positive_hydrated = hydrated["positive_robot"].robot_id.value
    if (
        negative_constructed != -7
        or negative_hydrated != negative_constructed
        or positive_constructed != 7
        or positive_hydrated != positive_constructed
    ):
        raise AssertionError("signed integer key hydration was not exact")

    constructed_person_interaction = constructed["interaction_person"]
    constructed_robot_interaction = constructed["interaction_robot"]
    hydrated_person_interaction = hydrated["interaction_person"]
    hydrated_robot_interaction = hydrated["interaction_robot"]
    constructed_absent_interaction = constructed["interaction_absent"]
    hydrated_absent_interaction = hydrated["interaction_absent"]
    polymorphic_players = sorted(
        {
            _model_label(constructed_person_interaction.actor),
            _model_label(constructed_robot_interaction.actor),
            _model_label(hydrated_person_interaction.actor),
            _model_label(hydrated_robot_interaction.actor),
        }
    )
    if polymorphic_players != ["person", "robot"]:
        raise AssertionError("optional polymorphic role did not preserve both player models")
    if (
        constructed_absent_interaction.actor is not None
        or hydrated_absent_interaction.actor is not None
    ):
        raise AssertionError("absent optional role materialized as a present player")
    if hydrated_robot_interaction.actor.robot_id.value != 7:
        raise AssertionError("polymorphic robot player lost its signed key")

    constructed_container = constructed["container"]
    hydrated_container = hydrated["container"]
    relation_player_constructed = constructed_container.item[0]
    relation_player_hydrated = hydrated_container.item[0]
    relation_player_preserved = (
        _model_label(relation_player_constructed) == "event"
        and _model_label(relation_player_hydrated) == "event"
    )
    if not relation_player_preserved:
        raise AssertionError("relation-as-player materialization changed its model identity")

    constructed_aliases = [alias.value for alias in constructed["ada"].aliases]
    hydrated_aliases = [alias.value for alias in hydrated["ada"].aliases]
    constructed_participants = [
        player.identifier.value for player in constructed["link"].participant
    ]
    hydrated_participants = [player.identifier.value for player in hydrated["link"].participant]
    authored_aliases = ["analyst", "mathematician"]
    authored_participants = ["data-ada", "data-dana"]
    if (
        constructed_aliases != authored_aliases
        or hydrated_aliases != authored_aliases
        or constructed_participants != authored_participants
        or hydrated_participants != authored_participants
    ):
        raise AssertionError("ordered projected collections did not preserve caller order")

    aliases_fact = facts["person"]["aliases"]
    participant_fact = facts["network-link"]["participant"]
    item_fact = facts["container"]["item"]
    aliases_mode = aliases_fact["multiplicity"].get("collection_mode")
    participant_mode = participant_fact["multiplicity"].get("collection_mode")
    if aliases_mode != "ordered_list" or participant_mode != "ordered_list":
        raise AssertionError("ordered collection mode was not retained")
    if not _has_annotation(aliases_fact, "distinct") or not _has_annotation(
        participant_fact, "distinct"
    ):
        raise AssertionError("ordered-distinct projection facts were not retained")
    unordered_default = (
        item_fact["multiplicity"].get("collection_mode") is None
        and item_fact["multiplicity"]["container"] == "sequence"
    )
    if not unordered_default:
        raise AssertionError("legacy unordered collection compatibility changed")
    scalar_first, scalar_second = _duplicate_observation(scalar_duplicate)
    player_first, player_second = _duplicate_observation(player_duplicate)

    foreign_person = _make_person(foreign)
    construction_rejection = _expect_rejection(
        lambda: package.PlainActivity(participant=foreign_person),
        category="integrity",
        code="generated_token_package_mismatch",
    )
    hydration_rejection, public_result_published = _foreign_record_rejection(package, foreign)
    if public_result_published:
        raise AssertionError("foreign hydration published a generated model before rejection")
    diagnostic_text = f"{construction_rejection}\n{hydration_rejection}"
    provider_text_exposed = "projected-provider-secret" in diagnostic_text
    if provider_text_exposed:
        raise AssertionError("foreign-package diagnostic exposed provider text")

    observations = {
        "canonical_scalar_values": {
            "authored": authored_scalars,
            "constructed": constructed_scalars,
            "hydrated": hydrated_scalars,
        },
        "field_name_identity": {
            "generated_tokens": generated_tokens,
            "package_branded": package_branded,
            "token_identities_distinct": token_identities_distinct,
        },
        "inherited_relation_role": {
            "constructed": inherited_constructed,
            "hydrated": inherited_hydrated,
            "inherited_relation": inherited_role["declaring_relation"],
            "inherited_role": inherited_role["label"],
            "model": _model_label(constructed_plain),
            "player_model": _model_label(constructed_plain.participant),
            "role_identity_preserved": role_identity_preserved,
        },
        "integer_key_polymorphic_role": {
            "absent": {
                "relation_ref": hydrated_absent_interaction.identifier.value,
                "role_present": hydrated_absent_interaction.actor is not None,
                "round_trip_exact": (
                    constructed_absent_interaction.identifier.value
                    == hydrated_absent_interaction.identifier.value
                ),
            },
            "integer_keys": [
                {
                    "model": _model_label(hydrated["negative_robot"]),
                    "round_trip_exact": negative_constructed == negative_hydrated,
                    "sign": "negative",
                    "value": str(negative_hydrated),
                },
                {
                    "model": _model_label(hydrated["positive_robot"]),
                    "round_trip_exact": positive_constructed == positive_hydrated,
                    "sign": "positive",
                    "value": str(positive_hydrated),
                },
            ],
            "optional_role": facts["interaction"]["actor"]["role"]["label"],
            "polymorphic_players_observed": polymorphic_players,
            "present": [
                {
                    "player": {
                        "key": hydrated_person_interaction.actor.identifier.value,
                        "model": _model_label(hydrated_person_interaction.actor),
                    },
                    "relation_ref": hydrated_person_interaction.identifier.value,
                },
                {
                    "player": {
                        "key": str(hydrated_robot_interaction.actor.robot_id.value),
                        "model": _model_label(hydrated_robot_interaction.actor),
                    },
                    "relation_ref": hydrated_robot_interaction.identifier.value,
                },
            ],
            "relation": _model_label(hydrated_person_interaction),
            "relation_as_player": {
                "owner_model": _model_label(hydrated_container),
                "player_model": _model_label(relation_player_hydrated),
                "preserved": relation_player_preserved,
                "role": item_fact["role"]["label"],
            },
        },
        "ordered_distinct_collections": {
            "owns": {
                "authored": authored_aliases,
                "constructed": constructed_aliases,
                "distinct": _has_annotation(aliases_fact, "distinct"),
                "field": aliases_fact["id"]["attribute"],
                "hydrated": hydrated_aliases,
                "mode": aliases_mode,
            },
            "player_duplicate": {
                "canonical_player": {
                    "key": constructed["ada"].identifier.value,
                    "model": _model_label(constructed["ada"]),
                },
                "category": getattr(player_duplicate, "category"),
                "code": getattr(player_duplicate, "code"),
                "duplicate_index": player_second,
                "first_index": player_first,
                "rejected_before_provider_io": True,
            },
            "relates": {
                "authored": authored_participants,
                "constructed": constructed_participants,
                "distinct": _has_annotation(participant_fact, "distinct"),
                "hydrated": hydrated_participants,
                "mode": participant_mode,
                "role": participant_fact["role"]["label"],
            },
            "scalar_duplicate": {
                "canonical_value": constructed["ada"].aliases[0].value,
                "category": getattr(scalar_duplicate, "category"),
                "code": getattr(scalar_duplicate, "code"),
                "duplicate_index": scalar_second,
                "first_index": scalar_first,
                "rejected_before_provider_io": True,
            },
            "unordered_compatibility_default": unordered_default,
        },
        "projected_constraint_validation": constraints,
        "token_package_fencing": {
            "accepted_local": {
                "construction": local_construction,
                "hydration": local_hydration,
            },
            "foreign_rejections": {
                "construction": {
                    "category": getattr(construction_rejection, "category"),
                    "code": getattr(construction_rejection, "code"),
                    "rejected_before_provider_io": True,
                },
                "hydration": {
                    "category": getattr(hydration_rejection, "category"),
                    "code": getattr(hydration_rejection, "code"),
                    "public_result_published": public_result_published,
                },
            },
            "provider_text_exposed": provider_text_exposed,
        },
    }
    return {
        "authority": {
            "journey": _source_identity(root, JOURNEY_RELATIVE, "Projected journey"),
            "schema": _source_identity(root, SCHEMA_RELATIVE, "Projected schema"),
        },
        "binding": "python",
        "format": REPORT_FORMAT,
        "observations": observations,
        "semantic_profile": semantic_profile,
    }


def _load_packages() -> tuple[Any, Any]:
    package_root = os.environ.get(PACKAGE_ROOT_ENV)
    if package_root is None or not package_root:
        raise ProducerError("missing_package_root", f"{PACKAGE_ROOT_ENV} must be set")
    root = Path(package_root)
    if not root.is_absolute():
        raise ProducerError("invalid_package_root", "generated package root must be a directory")
    try:
        metadata = root.lstat()
    except OSError as error:
        raise ProducerError(
            "invalid_package_root", "generated package root cannot be inspected"
        ) from error
    if stat.S_ISLNK(metadata.st_mode) or not stat.S_ISDIR(metadata.st_mode):
        raise ProducerError("invalid_package_root", "generated package root must be a directory")
    sys.path.insert(0, str(root))
    try:
        import generated_projected
        import generated_projected_foreign
    except ImportError as error:
        raise ProducerError(
            "generated_package_import", "Projected generated packages cannot be imported"
        ) from error
    return generated_projected, generated_projected_foreign


def _repository_root(environment: Mapping[str, str] = os.environ) -> Path:
    value = environment.get(REPOSITORY_ROOT_ENV)
    if value is None or not value:
        raise ProducerError("missing_repository_root", f"{REPOSITORY_ROOT_ENV} must be set")
    root = Path(value)
    if not root.is_absolute():
        raise ProducerError("invalid_repository_root", "repository root must be absolute")
    try:
        metadata = root.lstat()
    except OSError as error:
        raise ProducerError(
            "invalid_repository_root", "repository root cannot be inspected"
        ) from error
    if stat.S_ISLNK(metadata.st_mode) or not stat.S_ISDIR(metadata.st_mode):
        raise ProducerError("invalid_repository_root", "repository root must be a real directory")
    return root


def _profile_identity(root: Path, package: Any, environment: Mapping[str, str]) -> Any:
    """Select the models matrix entry; the local package must be its projection.

    The profile is TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE, else the models
    catalog's own profile.
    """
    spec = importlib.util.spec_from_file_location(
        "_typebridge_sdk_profile_matrix", root / PROFILE_MATRIX_RELATIVE
    )
    if spec is None or spec.loader is None:
        raise ProducerError("invalid_profile_matrix", "sdk profile matrix is not importable")
    matrix = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = matrix
    spec.loader.exec_module(matrix)
    identity = matrix.requested("models", environment=environment, root=root, error=ProducerError)
    try:
        semantic = json.loads(package.SEMANTIC_SCHEMA_FINGERPRINT_JSON)
    except (AttributeError, json.JSONDecodeError, TypeError) as error:
        raise ProducerError(
            "generated_package_identity", "generated package has no semantic identity"
        ) from error
    if semantic != identity.expected_fingerprints["semantic"]:
        raise ProducerError(
            "generated_package_identity",
            f"generated package is not the Models projection for {identity.semantic_profile}",
        )
    return identity


def main() -> int:
    try:
        output = _output_path()
        package, foreign = _load_packages()
        root = _repository_root()
        identity = _profile_identity(root, package, os.environ)
        report = _build_report(root, package, foreign, identity.semantic_profile)
        _publish_report(output, report)
    except (AssertionError, ProducerError) as error:
        print(f"Python Projected parity producer rejected: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
