"""Live TypeDB smoke for the Phase 3 generated Python runtime projection."""

from __future__ import annotations

import asyncio
import base64
import dataclasses
import functools
import hashlib
import importlib
import importlib.util
import json
import math
import os
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import time
from collections.abc import Awaitable, Callable, Iterator, Mapping
from contextlib import ExitStack, contextmanager
from dataclasses import make_dataclass
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from importlib.resources import files
from pathlib import Path
from types import ModuleType
from typing import Any, Literal, Protocol
from urllib import request as urllib_request

import pytest
from type_bridge_core import (
    JsonValue,
    QueryCancellation,
    QueryExecutionResourceLimits,
    TypeBridgeError,
    _StepProgram,
)

from type_bridge import Database, Iid, RawQueryError, model_values
from type_bridge._native import core_database_for
from type_bridge.migration import MigrationTransaction
from type_bridge.steps import AsyncStepConnection, StepConnection

pytestmark = pytest.mark.integration

ROOT = Path(__file__).resolve().parents[3]
CORE = ROOT / "type-bridge-core"
ACCEPTANCE_DIRECTORY = CORE / "crates/schema-codegen/tests/acceptance"
ACCEPTANCE_SCHEMA = ACCEPTANCE_DIRECTORY / "schema.yaml"
PROVIDER_SCHEMA = ACCEPTANCE_DIRECTORY / "provider.tql"
SDK_MANIFEST_RELATIVE = "tests/contracts/sdk_conformance/manifest.json"
SDK_QUERIES_CATALOG_RELATIVE = "tests/contracts/sdk_conformance/queries/catalog.json"
SDK_QUERIES_JOURNEY_RELATIVE = "tests/contracts/sdk_conformance/queries/journey.json"
SDK_MODELS_JOURNEY_RELATIVE = "tests/contracts/sdk_conformance/models/journey.json"
SDK_MANIFEST = ROOT / SDK_MANIFEST_RELATIVE
SDK_QUERIES_CATALOG = ROOT / SDK_QUERIES_CATALOG_RELATIVE
SDK_QUERIES_JOURNEY = ROOT / SDK_QUERIES_JOURNEY_RELATIVE
SDK_MODELS_JOURNEY = ROOT / SDK_MODELS_JOURNEY_RELATIVE
SDK_MODELS_PROVIDER_SCHEMA = ROOT / "tests/contracts/sdk_conformance/models/provider.tql"
SDK_QUERIES_PROOF_LOADER = ROOT / "scripts/ci/proof_fragments.py"
SDK_PROFILE_MATRIX_LOADER = ROOT / "scripts/ci/sdk_profile_matrix.py"


class _StringValue(Protocol):
    value: str


class _IntegerValue(Protocol):
    value: int


class _GeneratedPerson(Protocol):
    """Static test view of the emitted person used before its package exists."""

    iid: Iid | None
    identifier: _StringValue
    nickname: _StringValue | None
    score: _IntegerValue
    aliases: list[_StringValue] | tuple[_StringValue, ...]

    def attach_runtime_iid(self, iid: Iid) -> None: ...


# The answer policy every caller-exchanged session in this module runs under.
_REMOTE_RESOURCES = QueryExecutionResourceLimits(
    timeout_milliseconds=30_000,
    items=10,
    bytes=1 << 20,
    graph_nodes=30,
    attribute_values=1_000,
    collection_members=100,
    role_players=30,
)

# Historical-policy replay: 07.0 changed the default timeout from 30 s to 60 s.
_HISTORICAL_QUERY_POLICY = {
    "timeout_milliseconds": 30_000,
    "items": 65_536,
    "bytes": 33_554_432,
    "graph_nodes": 65_536,
    "attribute_values": 65_536,
    "collection_members": 65_536,
    "role_players": 65_536,
    # Omitted statement ceilings admit the complete static typed-read stack.
}


_CORPUS_CODES = {
    case["id"]: (case["expected"]["error_category"], case["expected"]["error_code"])
    for case in json.loads(
        (ROOT / "tests/contracts/typed_query/corpus-v1.json").read_text(encoding="utf-8")
    )["cases"]
    if case["expected"]["outcome"] == "error"
}


async def _core_rule_refusals(
    generated: ModuleType, connection: object, slots: int | None
) -> dict[str, object]:
    """Refuse every window, cap, and depth corpus case with the core's code.

    The generated host only marshals, so a session with fewer selected slots
    refuses at its own limit, and nothing reaches the connection.
    """
    session = generated.QuerySession(
        connection,
        resources=_REMOTE_RESOURCES,
        query_limits=None if slots is None else generated.QueryLimits(selected_slots=slots),
    )
    width = 16 if slots is None else slots
    person = session.exact(generated.Person)
    score = person.field(generated.Person.score)
    query = session.select(person)
    other = session.exact(generated.Person)

    def reachable(min_depth: int, max_depth: int) -> object:
        return session.reachable(
            person,
            other,
            generated.NetworkLink,
            generated.NetworkLink.origin,
            generated.NetworkLink.destination,
            min_depth=min_depth,
            max_depth=max_depth,
        )

    cases: list[tuple[str, str, Any]] = [
        (
            "selection",
            "selection.seventeen-slot-rejection"
            if slots is None
            else "selection.session-slot-ceiling",
            lambda: session.select(*(session.exact(generated.Person) for _ in range(width + 1))),
        ),
        (
            "group_keys",
            "aggregate.seventeen-group-keys",
            lambda: query.group_by(*(score for _ in range(width + 1))),
        ),
        (
            "terms",
            "aggregate.seventeen-terms",
            lambda: query.reduce(*(generated.count(person) for _ in range(width + 1))),
        ),
        ("empty_terms", "aggregate.empty-terms", lambda: query.reduce()),
        ("zero_limit", "bounds.public-invalid-limit", lambda: query.rows(limit=0)),
        ("zero_page", "bounds.public-invalid-limit", lambda: query.page_by(person, limit=0)),
        (
            "offset",
            "bounds.public-invalid-offset",
            lambda: query.rows(offset=2**64 - 1, limit=1),
        ),
        (
            "overflow",
            "bounds.window-overflow",
            lambda: query.rows(offset=2**64 - 2, limit=2),
        ),
        ("reversed", "reachability.reversed-bounds", lambda: reachable(3, 2)),
        ("deep", "reachability.depth-ceiling", lambda: reachable(0, 65)),
    ]
    refusals: dict[
        str, tuple[str, list[dict[str, JsonValue]], dict[str, dict[str, JsonValue]]]
    ] = {}
    try:
        for name, case_id, action in cases:
            try:
                outcome = action()
                if asyncio.iscoroutine(outcome):
                    await outcome
            except TypeBridgeError as error:
                assert (error.category, error.code) == _CORPUS_CODES[case_id], case_id
                refusals[name] = (error.code, error.path, error.details)
            else:
                raise AssertionError(f"{case_id} was not refused")
    finally:
        session.close()
    for name in ("selection", "group_keys", "terms"):
        details = refusals[name][2]
        assert details["maximum"] == {"kind": "count", "value": width}, (name, details)
    return dict(refusals)


async def _one_program(generated: ModuleType, connection: object) -> dict[str, object]:
    """One query program; the connection is the only thing that differs."""
    session = generated.Person.query(connection, resources=_REMOTE_RESOURCES)
    person = session.exact(generated.Person)
    identifier = person.field(generated.Person.identifier)
    score = person.field(generated.Person.score)
    ordered = (identifier.asc(),)
    people = session.select(person)
    one = await people.where(identifier.eq(generated.Identifier("person-1"))).one()
    first = await people.sort(*ordered).first()
    rows = await people.sort(*ordered).rows(limit=10)
    page = await people.sort(*ordered).page_by(person, limit=2, include_total=True)
    count = await people.count_by(person)
    exists = await people.exists_by(person)
    totals = await people.reduce(
        generated.count(person),
        generated.sum_(score),
        generated.max_(score),
    )
    grouped = await people.group_by(person.field(generated.Person.val_bool)).reduce(
        generated.count(person)
    )
    employment = session.exact(generated.Employment)
    pair_person, pair_employment = await (
        session.select(person, employment)
        .where(employment.role(generated.Employment.employee).links(person))
        .one()
    )
    session.close()
    # A limit refusal belongs to the program too: its category, code, path,
    # and details are the same on every connection.
    limited = generated.QuerySession(
        connection, resources=generated.QueryExecutionResourceLimits(role_players=0)
    )
    limited_employment = limited.exact(generated.Employment)
    try:
        await limited.select(limited_employment).one()
    except TypeBridgeError as error:
        refusal = (error.category, error.code, error.path, error.details)
    else:
        raise AssertionError("a zero role-player budget accepted a hydrated relation")
    finally:
        limited.close()
    return {
        "core_rules": [
            await _core_rule_refusals(generated, connection, slots) for slots in (None, 4)
        ],
        "one": one.iid,
        "first": None if first is None else first.iid,
        "rows": [row.iid for row in rows],
        "page": ([item.iid for item in page.items], page.offset, page.limit, page.total),
        "count": count,
        "exists": exists,
        "aggregate": totals,
        "grouped": [(group.value, values) for group, values in grouped],
        "pair": (pair_person.iid, pair_employment.iid),
        "limit_refusal": refusal,
    }


def _load_json_object(path: Path) -> tuple[bytes, dict[str, object]]:
    raw = path.read_bytes()
    document = json.loads(raw)
    if not isinstance(document, dict):
        raise AssertionError(f"sdk contract is not an object: {path}")
    return raw, document


def _source_identity(relative_path: str, raw: bytes) -> dict[str, str]:
    return {"path": relative_path, "sha256": hashlib.sha256(raw).hexdigest()}


# Generated live fixtures follow `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`; new
# workspaces and the default TypeDB image use TypeDB 3.13.6.
DEFAULT_ACCEPTANCE_PROFILE = "typedb-3.13.6/v1"


def _load_ci_module(name: str, path: Path) -> ModuleType:
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise AssertionError(f"{path.relative_to(ROOT)} is not importable")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


@functools.cache
def _profile_matrix() -> ModuleType:
    """`scripts/ci/sdk_profile_matrix.py`: the per-set TypeDB version matrix."""
    return _load_ci_module("_typebridge_sdk_profile_matrix", SDK_PROFILE_MATRIX_LOADER)


def _resource_policy(resources: Any) -> dict[str, Any]:
    return {
        name: getattr(resources, name)
        for name in (
            "timeout_milliseconds",
            "items",
            "bytes",
            "graph_nodes",
            "attribute_values",
            "collection_members",
            "role_players",
            "statements",
        )
    }


def _query_plan_capture(advertisement: bytes, generated: ModuleType) -> Any:
    if "TYPE_BRIDGE_SDK_PLAN_WITNESS" not in os.environ:
        return None
    sys.path.insert(0, str(ROOT / "scripts/ci"))
    module = _load_ci_module("_typebridge_sdk_plan_parity", ROOT / "scripts/ci/sdk_plan_parity.py")
    defaults = _resource_policy(QueryExecutionResourceLimits())
    return module.WitnessRecorder.requested(
        "queries",
        "python",
        _generated_profile(generated),
        advertisement=advertisement,
        caller=_resource_policy(_REMOTE_RESOURCES),
        session=defaults,
        proxy_defaults=defaults,
    )


def _matrix_error(code: str, message: str) -> AssertionError:
    return AssertionError(f"{code}: {message}")


def _require_profile_server_version(
    semantic_profile: str,
    detected: str | None,
    suite: str = "queries",
    environment: Mapping[str, str] | None = None,
) -> Any:
    """Require the exact selected server for this suite and package profile."""
    identity = _profile_matrix().requested(
        suite, semantic_profile, environment, error=_matrix_error
    )
    if detected != identity.live_server_version:
        raise AssertionError(
            f"{semantic_profile} packages require the actual detected TypeDB server "
            f"version {identity.live_server_version}; detected {detected!r}"
        )
    return identity


def _requested_sdk_profile(
    suite: str,
    generated_profile: str,
    detected: str | None,
    environment: Mapping[str, str] | None = None,
) -> Any:
    """Return the {suite} matrix entry a report of this run declares.

    The profile is `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`, else the catalog's
    own; the generated package and the detected server must both be on it.
    """
    identity = _profile_matrix().requested(suite, environment=environment, error=_matrix_error)
    if generated_profile != identity.semantic_profile:
        raise AssertionError(
            f"{suite} reports target {identity.semantic_profile}; "
            f"the generated package uses {generated_profile}"
        )
    return _require_profile_server_version(identity.semantic_profile, detected, suite, environment)


def _generated_profile(generated: ModuleType) -> str:
    profile = json.loads(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON)["semantic_profile"]
    assert isinstance(profile, str)
    return profile


def _sdk_python_fingerprints(
    identity: Any, generated: ModuleType
) -> tuple[dict[str, object], dict[str, object]]:
    """The entry's semantic and Python projection fingerprints, which ``generated`` must carry."""
    expected = identity.expected_fingerprints
    if expected is None:
        raise AssertionError(
            f"{identity.suite} pins no fingerprints for {identity.semantic_profile}"
        )
    semantic = expected["semantic"]
    projection = expected["projections"]["python"]
    if (
        json.loads(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON) != semantic
        or json.loads(generated.PROJECTION_FINGERPRINT_JSON) != projection
    ):
        raise AssertionError(
            f"generated Python package is not the {identity.suite} projection "
            f"for {identity.semantic_profile}"
        )
    return semantic, projection


def _sdk_results(
    catalog: dict[str, object],
    journey: dict[str, object],
    observed: dict[tuple[str, str], dict[str, object]],
    semantic_profile: str | None = None,
) -> list[dict[str, object]]:
    expected = journey["expected_observations"]
    assert isinstance(expected, dict)
    if semantic_profile is not None:
        # Explanations are pinned per semantic profile.
        pinned = journey["profile_observations"]
        assert isinstance(pinned, dict)
        assert semantic_profile in pinned, f"journey pins no explanations for {semantic_profile}"
        expected = expected | pinned[semantic_profile]
    cases = catalog["cases"]
    assert isinstance(cases, list)
    capability_by_case = {
        case["id"]: case["capability_id"] for case in cases if isinstance(case, dict)
    }
    selected_proofs = catalog["selected_proofs"]
    assert isinstance(selected_proofs, list)
    results: list[dict[str, object]] = []
    for proof in selected_proofs:
        assert isinstance(proof, dict)
        case_id = proof["case_id"]
        proof_kind = proof["proof_kind"]
        observation_ref = proof["observation_ref"]
        assert isinstance(case_id, str)
        assert isinstance(proof_kind, str)
        assert isinstance(observation_ref, str)
        actual = observed[(observation_ref, proof_kind)]
        committed = expected[observation_ref]
        assert actual == committed
        results.append(
            {
                "case_id": case_id,
                "capability_id": capability_by_case[case_id],
                "proof_kind": proof_kind,
                "outcome": "passed",
                "observation": actual,
            }
        )
    return sorted(results, key=lambda result: (result["case_id"], result["proof_kind"]))


def _load_sdk_queries_proof_observations(
    semantic_profile: str,
) -> dict[tuple[str, str], dict[str, object]]:
    raw_paths = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS")
    run_nonce = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE")
    if raw_paths is None or run_nonce is None:
        raise AssertionError("queries reports require proof fragment paths and the same-run nonce")
    path_values = raw_paths.split(os.pathsep)
    if not path_values or any(not value for value in path_values):
        raise AssertionError("queries proof fragment paths must be a nonempty path list")
    loader = _load_ci_module("_typebridge_proof_fragments", SDK_QUERIES_PROOF_LOADER)
    load_proof_fragments = loader.CONTRACTS["queries"].load_proof_fragments
    loaded = load_proof_fragments(
        [Path(value) for value in path_values],
        expected_binding="python",
        run_nonce=run_nonce,
        root=ROOT,
        semantic_profile=semantic_profile,
    )
    if not isinstance(loaded, dict):
        raise AssertionError("queries proof fragment validator returned an invalid map")
    observations: dict[tuple[str, str], dict[str, object]] = {}
    for lane, observation in loaded.items():
        if (
            not isinstance(lane, tuple)
            or len(lane) != 2
            or not all(isinstance(value, str) for value in lane)
            or not isinstance(observation, dict)
        ):
            raise AssertionError("queries proof fragment observation is malformed")
        observations[(lane[0], lane[1])] = observation
    return observations


def _sdk_queries_report(
    generated: ModuleType,
    identity: Any,
    catalog_raw: bytes,
    catalog: dict[str, object],
    journey_raw: bytes,
    results: list[dict[str, object]],
) -> dict[str, object]:
    manifest_raw = SDK_MANIFEST.read_bytes()
    fixture = catalog["fixture"]
    projection_targets = catalog["projection_targets"]
    assert isinstance(fixture, dict)
    assert isinstance(projection_targets, dict)
    schema_relative = fixture["schema_path"]
    provider_schema_relative = fixture["provider_schema_path"]
    journey_relative = catalog["journey_path"]
    assert isinstance(schema_relative, str)
    assert isinstance(provider_schema_relative, str)
    assert isinstance(journey_relative, str)
    assert journey_relative == SDK_QUERIES_JOURNEY_RELATIVE
    semantic_fingerprint, projection_fingerprint = _sdk_python_fingerprints(identity, generated)
    return {
        "format": "typebridge.sdk-queries-report/v1",
        "binding": "python",
        "manifest": _source_identity(SDK_MANIFEST_RELATIVE, manifest_raw),
        "catalog": _source_identity(SDK_QUERIES_CATALOG_RELATIVE, catalog_raw),
        "fixture": {
            "id": fixture["id"],
            "version": fixture["version"],
            "semantic_profile": identity.semantic_profile,
            "schema": _source_identity(schema_relative, (ROOT / schema_relative).read_bytes()),
            "provider_schema": _source_identity(
                provider_schema_relative,
                (ROOT / provider_schema_relative).read_bytes(),
            ),
            "journey": _source_identity(journey_relative, journey_raw),
            "semantic_fingerprint": semantic_fingerprint,
            "projection_target": projection_targets["python"],
            "projection_fingerprint": projection_fingerprint,
        },
        "results": results,
    }


def _validate_sdk_report_path(raw_path: str) -> Path:
    try:
        encoded_path = raw_path.encode("utf-8")
    except UnicodeEncodeError as error:
        raise AssertionError("TYPE_BRIDGE_SDK_QUERIES_REPORT must be a UTF-8 path") from error
    if not encoded_path or len(encoded_path) > 4096:
        raise AssertionError("TYPE_BRIDGE_SDK_QUERIES_REPORT must contain 1 to 4096 UTF-8 bytes")
    destination = Path(raw_path)
    if not destination.is_absolute():
        raise AssertionError("TYPE_BRIDGE_SDK_QUERIES_REPORT must be an absolute path")
    try:
        parent_metadata = destination.parent.lstat()
    except FileNotFoundError as error:
        raise AssertionError("TYPE_BRIDGE_SDK_QUERIES_REPORT parent must exist") from error
    if stat.S_ISLNK(parent_metadata.st_mode) or not stat.S_ISDIR(parent_metadata.st_mode):
        raise AssertionError(
            "TYPE_BRIDGE_SDK_QUERIES_REPORT parent must be a non-symlink directory"
        )
    try:
        destination.lstat()
    except FileNotFoundError:
        pass
    else:
        raise AssertionError("TYPE_BRIDGE_SDK_QUERIES_REPORT destination must not exist")
    return destination


def _publish_sdk_report(raw_path: str, report: dict[str, object]) -> None:
    destination = _validate_sdk_report_path(raw_path)

    payload = (
        json.dumps(report, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n"
    ).encode()
    descriptor, temporary_name = tempfile.mkstemp(
        dir=destination.parent,
        prefix=".typebridge-sdk-",
        suffix=".tmp",
    )
    temporary = Path(temporary_name)
    try:
        with os.fdopen(descriptor, "wb") as output:
            output.write(payload)
            output.flush()
            os.fsync(output.fileno())
        try:
            os.link(temporary, destination)
        except FileExistsError as error:
            raise AssertionError(
                "TYPE_BRIDGE_SDK_QUERIES_REPORT destination appeared during publication"
            ) from error
    finally:
        temporary.unlink(missing_ok=True)


def _publish_sdk_models_python_supplement(
    generated: ModuleType,
    detected: str | None,
    observations: dict[tuple[str, str], dict[str, object]],
) -> None:
    raw_path = os.environ.get("TYPE_BRIDGE_SDK_MODELS_PYTHON_SUPPLEMENT")
    if raw_path is None:
        return
    identity = _requested_sdk_profile("models", _generated_profile(generated), detected)
    semantic_fingerprint, projection_fingerprint = _sdk_python_fingerprints(identity, generated)
    _, journey = _load_json_object(SDK_MODELS_JOURNEY)
    expected = journey["expected_observations"]
    assert isinstance(expected, dict)
    for (observation_ref, _), observation in observations.items():
        assert observation == expected[observation_ref]
    results = [
        {
            "observation_ref": observation_ref,
            "proof_kind": proof_kind,
            "outcome": "passed",
            "observation": observation,
        }
        for (observation_ref, proof_kind), observation in sorted(observations.items())
    ]
    assert len(results) == 8
    supplement = {
        "format": "typebridge.sdk-models-live-supplement/v1",
        "binding": "python",
        "semantic_profile": identity.semantic_profile,
        "producer": "python.sdk-models-data-model-runtime-live",
        "semantic_fingerprint": semantic_fingerprint,
        "projection_fingerprint": projection_fingerprint,
        "results": results,
    }
    _publish_sdk_report(raw_path, supplement)


def _sdk_datetime(field: dict[str, object], *, timezone: bool) -> datetime:
    value = field["value"]
    assert isinstance(value, str)
    if timezone:
        assert value.endswith("Z")
        return datetime.fromisoformat(value[:-1]).replace(tzinfo=UTC)
    return datetime.fromisoformat(value)


def _normalize_sdk_person(
    generated: ModuleType,
    candidate: Any,
    person_record: dict[str, object],
    nickname_field: dict[str, object],
) -> dict[str, object]:
    fields = person_record["fields"]
    assert isinstance(fields, dict)
    aliases = fields["aliases"]
    assert isinstance(aliases, list)
    alias_values = sorted(alias["value"] for alias in aliases)
    assert type(candidate) is generated.Person
    assert type(candidate.identifier) is generated.Identifier
    assert candidate.identifier.value == fields["identifier"]["value"]
    assert type(candidate.nickname) is generated.Nickname
    assert candidate.nickname.value == nickname_field["value"]
    assert sorted(alias.value for alias in candidate.aliases) == alias_values
    assert all(type(alias) is generated.Aliases for alias in candidate.aliases)
    assert type(candidate.score) is generated.Score
    assert candidate.score.value == int(fields["score"]["value"])
    assert type(candidate.foo__bar) is generated.FooBar
    assert candidate.foo__bar.value == int(fields["foo__bar"]["value"])
    assert type(candidate.score__gte) is generated.ScoreGte
    assert candidate.score__gte.value == int(fields["score__gte"]["value"])
    assert type(candidate.val_bool) is generated.ValBool
    assert candidate.val_bool.value is fields["val_bool"]["value"]
    assert type(candidate.val_constrained) is generated.ValConstrained
    assert candidate.val_constrained.value == int(fields["val_constrained"]["value"])
    assert type(candidate.val_date) is generated.ValDate
    assert candidate.val_date.value == date.fromisoformat(fields["val_date"]["value"])
    assert type(candidate.val_datetime) is generated.ValDatetime
    assert candidate.val_datetime.value == _sdk_datetime(fields["val_datetime"], timezone=False)
    assert type(candidate.val_datetime_tz) is generated.ValDatetimeTz
    assert candidate.val_datetime_tz.value == _sdk_datetime(
        fields["val_datetime_tz"], timezone=True
    )
    assert type(candidate.val_decimal) is generated.ValDecimal
    assert candidate.val_decimal.value == Decimal(fields["val_decimal"]["value"])
    assert type(candidate.val_double) is generated.ValDouble
    assert struct.pack(">d", candidate.val_double.value).hex() == fields["val_double"]["bits"]
    assert type(candidate.val_duration) is generated.ValDuration
    assert candidate.val_duration.value == timedelta(
        seconds=int(fields["val_duration"]["value"][2:-1])
    )

    scalar_domains: set[str] = set()
    for field in fields.values():
        members = field if isinstance(field, list) else [field]
        for member in members:
            assert isinstance(member, dict)
            kind = member["kind"]
            assert isinstance(kind, str)
            scalar_domains.add(kind)
    return {
        "aliases": alias_values,
        "key": fields["identifier"]["value"],
        "model": person_record["model"],
        "nickname": nickname_field["value"],
        "scalar_domains": sorted(scalar_domains),
    }


def _normalize_sdk_role(
    generated: ModuleType,
    relation: Any,
    player: Any,
    membership_record: dict[str, object],
) -> tuple[dict[str, object], dict[str, object], dict[str, str]]:
    expected_player = membership_record["player"]
    assert isinstance(expected_player, dict)
    assert type(relation) is generated.Membership
    assert type(player) is generated.Person
    assert type(relation.member) is generated.Person
    assert relation.member.identifier.value == expected_player["key"]
    assert player.identifier.value == expected_player["key"]
    assert isinstance(player.iid, Iid) and player.iid
    reference = generated.PersonRef(player.iid, identifier=player.identifier)
    assert type(reference) is generated.PersonRef
    assert reference.__model_form__ == "reference"
    assert reference.iid == player.iid
    assert type(reference.identifier) is generated.Identifier
    assert reference.identifier.value == expected_player["key"]
    player_identity = {
        "key": reference.identifier.value,
        "model": expected_player["model"],
    }
    hydrated = {
        "relation": {"model": membership_record["model"]},
        "role": membership_record["role"],
        "player": player_identity,
    }
    traversal = {
        "relation": membership_record["model"],
        "role": membership_record["role"],
        "player": player_identity,
    }
    return hydrated, traversal, player_identity


def _sdk_queries_person(generated: ModuleType, record: dict[str, object]) -> Any:
    fields = record["fields"]
    assert isinstance(fields, dict)
    aliases = fields["aliases"]
    assert isinstance(aliases, list)
    double_bits = fields["val_double"]["bits"]
    duration = fields["val_duration"]["value"]
    assert isinstance(double_bits, str)
    assert isinstance(duration, str) and duration.startswith("PT") and duration.endswith("S")
    nickname = fields.get("nickname")
    return generated.Person(
        identifier=generated.Identifier(fields["identifier"]["value"]),
        nickname=(None if nickname is None else generated.Nickname(nickname["value"])),
        aliases=[generated.Aliases(alias["value"]) for alias in aliases],
        score=generated.Score(int(fields["score"]["value"])),
        score__gte=generated.ScoreGte(int(fields["score__gte"]["value"])),
        val_bool=generated.ValBool(fields["val_bool"]["value"]),
        val_constrained=generated.ValConstrained(int(fields["val_constrained"]["value"])),
        val_date=generated.ValDate(date.fromisoformat(fields["val_date"]["value"])),
        val_datetime=generated.ValDatetime(_sdk_datetime(fields["val_datetime"], timezone=False)),
        val_datetime_tz=generated.ValDatetimeTz(
            _sdk_datetime(fields["val_datetime_tz"], timezone=True)
        ),
        val_decimal=generated.ValDecimal(Decimal(fields["val_decimal"]["value"])),
        val_double=generated.ValDouble(struct.unpack(">d", bytes.fromhex(double_bits))[0]),
        val_duration=generated.ValDuration(timedelta(seconds=int(duration[2:-1]))),
    )


def _sdk_queries_reducers(
    generated: ModuleType,
    session: Any,
    query: Any,
    person: Any,
    mark: Callable[[str], None] = lambda _: None,
    explanations: dict[str, object] | None = None,
) -> dict[str, object]:
    score = person.field(generated.Person.score)
    aggregates = (
        generated.count(person),
        generated.sum_(score),
        generated.min_(score),
        generated.max_(score),
        generated.mean(score),
        generated.median(score),
        generated.std(score),
    )
    mark("grouped_reducer.global")
    values = query.reduce(*aggregates)
    group_person = session.exact(generated.Person)
    group_identifier = group_person.field(generated.Person.identifier)
    grouped = (
        query.match(group_person)
        .where(person.field(generated.Person.identifier).eq_field(group_identifier))
        .group_by(group_person)
    )
    mark("grouped_reducer.binding")
    binding = grouped.reduce(generated.count(person))
    if explanations is not None:
        explanations["reduce"] = _sdk_explained(query.explain.reduce(*aggregates))
        explanations["grouped_reduce"] = _sdk_explained(
            grouped.explain.reduce(generated.count(person))
        )
    mark("grouped_reducer.field")
    field = query.group_by(score).reduce(generated.count(person))
    score_gte = person.field(generated.Person.score__gte)
    mark("grouped_reducer.field_tuple")
    field_tuple = query.group_by(score, score_gte).reduce(generated.count(person))

    def bits(value: object) -> str:
        assert type(value) is float
        return struct.pack(">d", value).hex()

    return {
        "reducers": {
            "count": values[0],
            "sum": values[1],
            "min": values[2],
            "max": values[3],
            "mean_bits": bits(values[4]),
            "median_bits": bits(values[5]),
            "std_bits": bits(values[6]),
        },
        "groups": {
            "binding": [
                {
                    "model": "person",
                    "key": group.identifier.value,
                    "count": group_values[0],
                }
                for group, group_values in binding
            ],
            "field": [
                {"key": group.value, "count": group_values[0]} for group, group_values in field
            ],
            "field_tuple": [
                {
                    "key": [score_group.value, score_gte_group.value],
                    "count": group_values[0],
                }
                for (score_group, score_gte_group), group_values in field_tuple
            ],
        },
    }


def _sdk_explained(explanation: Any) -> dict[str, object]:
    """The explanation's JSON: absent optional fields are omitted, as natively."""
    return {
        key: value for key, value in dataclasses.asdict(explanation).items() if value is not None
    }


def _sdk_queries_key(value: object) -> str:
    identifier = getattr(value, "identifier")
    key = getattr(identifier, "value")
    assert isinstance(key, str)
    return key


def _sdk_queries_model(generated: ModuleType, value: object) -> str:
    for model, name in (
        (generated.Person, "person"),
        (generated.Employee, "employee"),
        (generated.Manager, "manager"),
        (generated.Membership, "membership"),
        (generated.NetworkLink, "network-link"),
    ):
        if type(value) is model:
            return name
    raise AssertionError(f"unexpected queries projected model: {type(value)!r}")


def _sdk_queries_model_key(generated: ModuleType, value: object) -> dict[str, str]:
    return {"model": _sdk_queries_model(generated, value), "key": _sdk_queries_key(value)}


def _sdk_queries_keys(values: Iterator[object] | list[object] | tuple[object, ...]) -> list[str]:
    return [_sdk_queries_key(value) for value in values]


def _sdk_queries_person_values(
    generated: ModuleType,
    person: object,
    membership: object,
) -> dict[str, object]:
    scalar_fields = (
        ("boolean", getattr(person, "val_bool")),
        ("date", getattr(person, "val_date")),
        ("datetime", getattr(person, "val_datetime")),
        ("datetime_tz", getattr(person, "val_datetime_tz")),
        ("decimal", getattr(person, "val_decimal")),
        ("double", getattr(person, "val_double")),
        ("duration", getattr(person, "val_duration")),
        ("long", getattr(person, "score")),
        ("string", getattr(person, "identifier")),
    )
    for _, field in scalar_fields:
        assert getattr(field, "value") is not None
    member = getattr(membership, "member")
    return {
        "aliases": [alias.value for alias in getattr(person, "aliases")],
        "key": _sdk_queries_key(person),
        "model": _sdk_queries_model(generated, person),
        "nickname": getattr(person, "nickname").value,
        "reference": _sdk_queries_model_key(generated, member),
        "scalar_domains": [domain for domain, _ in scalar_fields],
    }


def _sdk_queries_role_observation(
    generated: ModuleType,
    membership: object,
    network: object,
) -> dict[str, object]:
    member = getattr(membership, "member")
    participants = getattr(network, "participant")
    return {
        "membership": {
            "relation": _sdk_queries_model(generated, membership),
            "role": "member",
            "players": [_sdk_queries_model_key(generated, member)],
        },
        "network_link": {
            "relation": _sdk_queries_model(generated, network),
            "origin": _sdk_queries_key(getattr(network, "origin")),
            "destination": _sdk_queries_key(getattr(network, "destination")),
            "participants": sorted(_sdk_queries_keys(tuple(participants))),
        },
    }


def _sdk_queries_hydrated_result(generated: ModuleType, membership: object) -> dict[str, object]:
    member = getattr(membership, "member")
    return {
        "rows": [
            {
                "model": _sdk_queries_model(generated, membership),
                "roles": {"member": [_sdk_queries_model_key(generated, member)]},
            }
        ]
    }


def _sdk_queries_cardinality_diagnostic(error: TypeBridgeError) -> dict[str, object]:
    message = error.message
    path = error.path
    details = error.details
    actual = details.get("actual")
    assert isinstance(actual, dict)
    assert actual.get("kind") == "count"
    actual_value = actual.get("value")
    assert isinstance(actual_value, int | str)
    serialized = json.dumps(
        {"message": message, "path": path, "details": details},
        sort_keys=True,
    )
    return {
        "category": error.category,
        "code": error.code,
        "message": message,
        "path": path,
        "details": {"actual": {"kind": "count", "value": str(actual_value)}},
        "redacted": all(
            secret not in serialized
            for secret in ("query-ada", "query-dana", "localhost", "password")
        ),
    }


def _sdk_queries_resource_limits(
    generated: ModuleType,
    clean_db: Database,
    remote_advertisement: bytes,
    remote_exchange: Any,
    membership_iid: Iid,
) -> dict[str, object]:
    assert generated.QueryExecutionResourceLimits().timeout_milliseconds == 60_000
    historical = generated.QueryExecutionResourceLimits(**_HISTORICAL_QUERY_POLICY, statements=3)
    defaults = _resource_policy(historical)
    assert defaults == _HISTORICAL_QUERY_POLICY | {"statements": 3}
    # Every dimension but the statement count may be raised past its
    # default and is kept as given.
    raisable = {name: value + 1 for name, value in defaults.items() if name != "statements"}
    plus = generated.QueryExecutionResourceLimits(**raisable)
    zero = generated.QueryExecutionResourceLimits(**dict.fromkeys(defaults, 0))
    plus_one_kept_all = (
        all(getattr(plus, name) == value for name, value in raisable.items())
        and plus.statements is None
    )
    zero_tightening_all = all(getattr(zero, name) == 0 for name in defaults)
    above_day = generated.QueryExecutionResourceLimits(timeout_milliseconds=86_400_001)
    assert above_day.timeout_milliseconds == 86_400_001
    # Past a supported maximum a value is refused by name, never clamped.
    try:
        generated.QueryExecutionResourceLimits(statements=4097)
    except ValueError as error:
        past_maximum_refused = "statements" in str(error)
    else:
        past_maximum_refused = False

    def limited_session(*, remote: bool) -> Any:
        limits = generated.QueryExecutionResourceLimits(
            **(_HISTORICAL_QUERY_POLICY | {"role_players": 0})
        )
        connection = (
            generated.ExchangeConnection(remote_advertisement, remote_exchange)
            if remote
            else clean_db
        )
        return generated.QuerySession(connection, resources=limits)

    errors: list[tuple[str, str]] = []
    for remote in (False, True):
        session = limited_session(remote=remote)
        relation = session.exact(generated.Membership)
        query = session.select(relation).where(relation.iid(membership_iid))
        try:
            asyncio.run(query.one())
        except TypeBridgeError as error:
            errors.append((error.category, error.code))
        else:
            raise AssertionError("zero role-player budget accepted a hydrated relation")
        finally:
            session.close()
    assert errors[0] == errors[1]
    category, code = errors[0]
    return {
        "defaults": defaults,
        "plus_one_kept_all": plus_one_kept_all,
        "past_maximum_refused": past_maximum_refused,
        "zero_tightening_all": zero_tightening_all,
        "enforced": {
            "dimension": "role_players",
            "category": category,
            "code": code,
            "no_partial_result": True,
        },
    }


def _sdk_queries_lifecycle(
    generated: ModuleType,
    clean_db: Database,
    remote_advertisement: bytes,
    remote_exchange: Any,
    remote_requests: list[bytes],
) -> dict[str, object]:
    async def lane(connection: object) -> tuple[dict[str, bool | int], object]:
        session = generated.Person.query(
            connection, resources=generated.QueryExecutionResourceLimits(**_HISTORICAL_QUERY_POLICY)
        )
        person = session.exact(generated.Person)
        identifier = person.field(generated.Person.identifier)
        scope = identifier.eq(generated.Identifier("query-ada"))
        ancestor = session.select(person).where(scope)
        sibling = ancestor.clone()
        closed_descendant = ancestor.where(
            person.field(generated.Person.score).ge(generated.Score(1))
        )
        closed_descendant.close()
        closed_descendant.close()
        ancestor_usable = _sdk_queries_key(await ancestor.one()) == "query-ada"
        descendant = ancestor.where(person.field(generated.Person.score).ge(generated.Score(1)))
        result = await descendant.one()
        ancestor.close()
        ancestor.close()
        requests_before_rejection = len(remote_requests)
        rejected = False
        try:
            await ancestor.one()
        except TypeBridgeError as error:
            rejected = error.code == "query_resource_closed"
        post_close_io_count = len(remote_requests) - requests_before_rejection
        descendant_usable = _sdk_queries_key(await descendant.one()) == "query-ada"
        sibling_usable = _sdk_queries_key(await sibling.one()) == "query-ada"
        session_usable = (
            _sdk_queries_key(await session.select(person).where(scope).one()) == "query-ada"
        )
        descendant.close()
        sibling.close()
        session.close()
        session.close()
        return (
            {
                "ancestor_usable_after_descendant_close": ancestor_usable,
                "close_idempotent": ancestor.is_closed and closed_descendant.is_closed,
                "descendant_usable_after_ancestor_close": descendant_usable,
                "handle_invalidated": ancestor.is_closed,
                "post_close_io_count": post_close_io_count,
                "post_close_rejected": rejected,
                "session_usable_after_query_close": session_usable,
                "sibling_usable": sibling_usable,
            },
            result,
        )

    direct, direct_result = asyncio.run(lane(clean_db))
    remote, remote_result = asyncio.run(
        lane(generated.ExchangeConnection(remote_advertisement, remote_exchange))
    )
    assert direct == remote
    return {
        "lanes": ["direct", "remote"],
        "query": direct,
        "result_usable_after_query_close": (
            _sdk_queries_key(direct_result) == "query-ada"
            and _sdk_queries_key(remote_result) == "query-ada"
        ),
    }


def _run_sdk_queries_journey(
    generated: ModuleType,
    clean_db: Database,
    remote_session: Any,
    remote_requests: list[bytes],
    remote_advertisement: bytes,
    remote_exchange: Any,
    catalog: dict[str, object],
    journey: dict[str, object],
    proof_observations: dict[tuple[str, str], dict[str, object]],
) -> list[dict[str, object]]:
    records = journey["records"]
    expected = journey["expected_observations"]
    assert isinstance(records, dict)
    assert isinstance(expected, dict)
    people_records = records["people"]
    assert isinstance(people_records, list) and len(people_records) == 2
    people = [_sdk_queries_person(generated, record) for record in people_records]
    employee_record = records["employee"]
    manager_record = records["manager"]
    assert isinstance(employee_record, dict)
    assert isinstance(manager_record, dict)
    employee_fields = employee_record["fields"]
    manager_fields = manager_record["fields"]
    assert isinstance(employee_fields, dict)
    assert isinstance(manager_fields, dict)
    employee = generated.Employee(
        identifier=generated.Identifier(employee_fields["identifier"]["value"]),
        party_name=generated.PartyName(employee_fields["party_name"]["value"]),
        rank=generated.Rank(int(employee_fields["rank"]["value"])),
    )
    manager = generated.Manager(
        identifier=generated.Identifier(manager_fields["identifier"]["value"]),
        party_name=generated.PartyName(manager_fields["party_name"]["value"]),
        rank=generated.Rank(int(manager_fields["rank"]["value"])),
        manager_note=generated.ManagerNote(manager_fields["manager_note"]["value"]),
    )
    membership = generated.Membership(member=people[0])
    network_record = records["network_link"]
    assert isinstance(network_record, dict)
    network_fields = network_record["fields"]
    assert isinstance(network_fields, dict)
    network = generated.NetworkLink(
        identifier=generated.Identifier(network_fields["identifier"]["value"]),
        nickname=generated.Nickname(network_fields["nickname"]["value"]),
        origin=people[0],
        destination=people[1],
        participant=people,
    )

    person_manager = generated.Person.manager(clean_db)
    employee_manager = generated.Employee.manager(clean_db)
    manager_manager = generated.Manager.manager(clean_db)
    membership_manager = generated.Membership.manager(clean_db)
    network_manager = generated.NetworkLink.manager(clean_db)
    inserted: list[tuple[Any, Any]] = []
    try:
        assert person_manager.insert_many(people).items == people
        inserted.extend((person_manager, value) for value in people)
        assert employee_manager.insert(employee).item is employee
        inserted.append((employee_manager, employee))
        assert manager_manager.insert(manager).item is manager
        inserted.append((manager_manager, manager))
        assert membership_manager.insert(membership).item is membership
        inserted.append((membership_manager, membership))
        assert network_manager.insert(network).item is network
        inserted.append((network_manager, network))

        assert all(isinstance(value.iid, Iid) and value.iid for _, value in inserted)
        person_iids = [value.iid for value in people]
        assert all(isinstance(iid, Iid) for iid in person_iids)
        membership_iid = membership.iid
        network_iid = network.iid
        assert isinstance(membership_iid, Iid) and isinstance(network_iid, Iid)
        plan_capture = _query_plan_capture(remote_advertisement, generated)
        if plan_capture is not None:
            record_names = journey["create_order"]
            assert isinstance(record_names, list)
            for name, value in zip(
                record_names, [*people, employee, manager, membership, network], strict=True
            ):
                plan_capture.record(name, str(value.iid))
            setattr(remote_exchange, "_plan_witness", plan_capture)

        def mark_plan(name: str) -> None:
            if plan_capture is not None:
                plan_capture.mark(name)

        entity_read_after_create = person_manager.get_by_iid(person_iids[0]) is not None
        relation_read_after_create = membership_manager.get_by_iid(membership_iid) is not None

        direct_session = generated._adapters.blocking(
            generated.Person.query(
                clean_db,
                resources=generated.QueryExecutionResourceLimits(**_HISTORICAL_QUERY_POLICY),
            )
        )
        direct_person = direct_session.exact(generated.Person)
        direct_identifier = direct_person.field(generated.Person.identifier)
        scoped = direct_identifier.eq(generated.Identifier("query-ada")) | direct_identifier.eq(
            generated.Identifier("query-dana")
        )
        direct_query = direct_session.select(direct_person).where(scoped)
        direct_keys = [
            row.identifier.value for row in direct_query.sort(direct_identifier.asc()).rows(limit=2)
        ]
        assert direct_keys == ["query-ada", "query-dana"]
        direct_ada = (
            direct_session.select(direct_person)
            .where(direct_identifier.eq(generated.Identifier("query-ada")))
            .one()
        )

        direct_membership_var = direct_session.exact(generated.Membership)
        direct_member = direct_session.exact(generated.Person)
        direct_membership = (
            direct_session.select(direct_membership_var)
            .match(direct_member)
            .where(
                direct_membership_var.iid(membership_iid),
                direct_membership_var.role(generated.Membership.member).links(direct_member),
                direct_member.field(generated.Person.identifier).eq(
                    generated.Identifier("query-ada")
                ),
            )
            .one()
        )
        direct_network_var = direct_session.exact(generated.NetworkLink)
        direct_origin = direct_session.exact(generated.Person)
        direct_destination = direct_session.exact(generated.Person)
        direct_network = (
            direct_session.select(direct_network_var)
            .match(direct_origin, direct_destination)
            .where(
                direct_network_var.iid(network_iid),
                direct_network_var.role(generated.NetworkLink.origin).links(direct_origin),
                direct_network_var.role(generated.NetworkLink.destination).links(
                    direct_destination
                ),
                direct_origin.field(generated.Person.identifier).eq(
                    generated.Identifier("query-ada")
                ),
                direct_destination.field(generated.Person.identifier).eq(
                    generated.Identifier("query-dana")
                ),
            )
            .one()
        )

        direct_owner_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(direct_person.field(generated.Person.score).is_present(), scoped)
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )
        direct_optional_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(direct_person.field(generated.Person.nickname).is_present(), scoped)
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )
        direct_iid_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(direct_person.iid_in(person_iids))
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )

        direct_employee_exact = direct_session.exact(generated.Employee)
        direct_employee_exact_id = direct_employee_exact.field(generated.Employee.identifier)
        direct_exact_values = (
            direct_session.select(direct_employee_exact)
            .where(
                direct_employee_exact_id.eq(generated.Identifier("query-employee"))
                | direct_employee_exact_id.eq(generated.Identifier("query-manager"))
            )
            .sort(direct_employee_exact_id.asc())
            .rows(limit=2)
        )
        direct_employee_subtypes = direct_session.subtypes(generated.Employee)
        direct_employee_subtypes_id = direct_employee_subtypes.field(generated.Employee.identifier)
        direct_subtype_values = (
            direct_session.select(direct_employee_subtypes)
            .where(
                direct_employee_subtypes_id.eq(generated.Identifier("query-employee"))
                | direct_employee_subtypes_id.eq(generated.Identifier("query-manager"))
            )
            .sort(direct_employee_subtypes_id.asc())
            .rows(limit=2)
        )

        direct_score = direct_person.field(generated.Person.score)
        direct_score_gte = direct_person.field(generated.Person.score__gte)
        direct_boolean = direct_person.field(generated.Person.val_bool)
        direct_and_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(
                scoped,
                direct_score.ge(generated.Score(40)) & direct_boolean.eq(generated.ValBool(True)),
            )
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )
        direct_or_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(scoped)
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )
        direct_not_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(scoped, ~direct_boolean.eq(generated.ValBool(True)))
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )
        direct_field_comparison_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(scoped, direct_score.ge_field(direct_score_gte))
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )

        direct_source = direct_session.exact(generated.Person)
        direct_target = direct_session.exact(generated.Person)
        direct_reachable = direct_session.reachable(
            direct_source,
            direct_target,
            generated.NetworkLink,
            generated.NetworkLink.origin,
            generated.NetworkLink.destination,
            min_depth=1,
            max_depth=1,
        )
        direct_reachable_pair = (
            direct_session.select(direct_source, direct_target)
            .where(
                direct_reachable,
                direct_source.field(generated.Person.identifier).eq(
                    generated.Identifier("query-ada")
                ),
                direct_target.field(generated.Person.identifier).eq(
                    generated.Identifier("query-dana")
                ),
            )
            .one()
        )
        direct_cross_left = direct_session.exact(generated.Person)
        direct_cross_right = direct_session.exact(generated.Person)
        direct_cross_left_id = direct_cross_left.field(generated.Person.identifier)
        direct_cross_right_id = direct_cross_right.field(generated.Person.identifier)
        direct_cross_scope = (
            direct_cross_left_id.eq(generated.Identifier("query-ada"))
            | direct_cross_left_id.eq(generated.Identifier("query-dana"))
        ) & (
            direct_cross_right_id.eq(generated.Identifier("query-ada"))
            | direct_cross_right_id.eq(generated.Identifier("query-dana"))
        )
        direct_cross_pairs = [
            [_sdk_queries_key(left), _sdk_queries_key(right)]
            for left, right in (
                direct_session.select(direct_cross_left, direct_cross_right)
                .allow_cross_join(direct_cross_left, direct_cross_right)
                .where(direct_cross_scope)
                .sort(direct_cross_left_id.asc(), direct_cross_right_id.asc())
                .rows(
                    limit=4,
                )
            )
        ]

        selection_link = direct_session.exact(generated.NetworkLink)
        selection_origin = direct_session.exact(generated.Person)
        selection_participant = direct_session.exact(generated.Person)
        selection_predicates = (
            selection_link.iid(network_iid),
            selection_link.role(generated.NetworkLink.origin).links(selection_origin),
            selection_link.role(generated.NetworkLink.participant).links(selection_participant),
        )
        direct_positional_page = (
            direct_session.select(
                selection_origin,
                selection_participant.collect()
                .distinct()
                .sort(selection_participant.field(generated.Person.identifier).asc()),
            )
            .match(selection_link)
            .where(*selection_predicates)
            .sort(selection_origin.field(generated.Person.identifier).asc())
            .page_by(
                selection_origin,
                limit=1,
                include_total=True,
            )
        )
        assert direct_positional_page.total == 1
        assert len(direct_positional_page.items) == 1
        positional_origin, positional_participants = direct_positional_page.items[0]
        selection_row = make_dataclass(
            "SdkQueriesSelectionRow",
            [
                ("origin", generated.Person),
                ("participants", tuple[generated.Person, ...]),
            ],
            frozen=True,
            slots=True,
        )
        direct_named_page = (
            direct_session.query_as(
                selection_row,
                origin=selection_origin,
                participants=selection_participant.collect()
                .distinct()
                .sort(selection_participant.field(generated.Person.identifier).asc()),
            )
            .match(selection_link)
            .where(*selection_predicates)
            .sort(selection_origin.field(generated.Person.identifier).asc())
            .page_by(
                selection_origin,
                limit=1,
                include_total=True,
            )
        )
        assert direct_named_page.total == 1
        assert len(direct_named_page.items) == 1
        direct_named = direct_named_page.items[0]
        direct_selection = {
            "positional": [
                _sdk_queries_key(positional_origin),
                _sdk_queries_keys(tuple(positional_participants)),
            ],
            "named": {
                "origin": _sdk_queries_key(direct_named.origin),
                "participants": _sdk_queries_keys(tuple(direct_named.participants)),
            },
            "collected_distinct": len({value.iid for value in positional_participants})
            == len(positional_participants),
            "collection_order": "identifier_asc",
        }

        direct_dana = (
            direct_session.select(direct_person)
            .where(direct_identifier.eq(generated.Identifier("query-dana")))
            .one()
        )
        direct_first = direct_query.sort(direct_identifier.asc()).first()
        direct_page = direct_query.sort(direct_identifier.asc()).page_by(
            direct_person,
            limit=1,
            include_total=True,
        )
        direct_terminals = {
            "one": _sdk_queries_key(direct_dana),
            "first": _sdk_queries_key(direct_first),
            "rows": direct_keys,
            "page": {
                "items": _sdk_queries_keys(tuple(direct_page.items)),
                "offset": direct_page.offset,
                "limit": direct_page.limit,
                "total": direct_page.total,
            },
            "count": direct_query.count_by(direct_person),
            "exists": direct_query.exists_by(direct_person),
        }
        try:
            direct_query.one()
        except TypeBridgeError as error:
            structured_query_diagnostic = _sdk_queries_cardinality_diagnostic(error)
        else:
            raise AssertionError("queries exactly-one query accepted two selected rows")

        direct_scalar_domain_keys = _sdk_queries_keys(
            direct_session.select(direct_person)
            .where(scoped, direct_score.ge(generated.Score(40)))
            .sort(direct_identifier.asc())
            .rows(limit=2)
        )
        terminal_explanations: dict[str, object] = {
            "one": _sdk_explained(
                direct_session.select(direct_person)
                .where(direct_identifier.eq(generated.Identifier("query-dana")))
                .explain.one()
            ),
            "first": _sdk_explained(direct_query.sort(direct_identifier.asc()).explain.first()),
            "rows": _sdk_explained(
                direct_query.sort(direct_identifier.asc()).explain.rows(limit=2)
            ),
            "page_by": _sdk_explained(
                direct_query.sort(direct_identifier.asc()).explain.page_by(
                    direct_person, limit=1, include_total=True
                )
            ),
            "count_by": _sdk_explained(direct_query.explain.count_by(direct_person)),
            "exists_by": _sdk_explained(direct_query.explain.exists_by(direct_person)),
            "count": _sdk_explained(direct_query.explain.count()),
            "exists": _sdk_explained(direct_query.explain.exists()),
        }
        reducer_explanations: dict[str, object] = {}
        direct_reducers = _sdk_queries_reducers(
            generated,
            direct_session,
            direct_query,
            direct_person,
            explanations=reducer_explanations,
        )
        assert direct_reducers == expected["grouped_reducer"]

        direct_minimum = generated.integer_input(direct_session, generated.Score(30))
        direct_call = generated.qualifying_score(
            direct_session,
            direct_person,
            direct_minimum,
        )
        direct_function_values = [
            row.score.value
            for row in direct_query.where(direct_call.ge_field(direct_score))
            .sort(direct_identifier.asc())
            .rows(
                limit=2,
            )
        ]
        direct_nested = generated.qualifying_score(
            direct_session,
            direct_person,
            direct_call,
        )
        direct_nested_function_values = [
            row.score.value
            for row in direct_query.where(direct_nested.ge_field(direct_score))
            .sort(direct_identifier.asc())
            .rows(
                limit=2,
            )
        ]
        assert direct_function_values == expected["schema_function"]["values"]

        remote_person = remote_session.exact(generated.Person)
        remote_identifier = remote_person.field(generated.Person.identifier)
        remote_scoped = remote_identifier.eq(
            generated.Identifier("query-ada")
        ) | remote_identifier.eq(generated.Identifier("query-dana"))
        remote_query = remote_session.select(remote_person).where(remote_scoped)
        mark_plan("terminals.rows")
        remote_keys = [
            row.identifier.value
            for row in asyncio.run(remote_query.sort(remote_identifier.asc()).rows(limit=2))
        ]
        assert remote_keys == direct_keys
        mark_plan("model_values_and_references.person")
        remote_ada = asyncio.run(
            remote_session.select(remote_person)
            .where(remote_identifier.eq(generated.Identifier("query-ada")))
            .one()
        )

        remote_membership_var = remote_session.exact(generated.Membership)
        remote_member = remote_session.exact(generated.Person)
        mark_plan("roles.membership")
        remote_membership = asyncio.run(
            remote_session.select(remote_membership_var)
            .match(remote_member)
            .where(
                remote_membership_var.iid(membership_iid),
                remote_membership_var.role(generated.Membership.member).links(remote_member),
                remote_member.field(generated.Person.identifier).eq(
                    generated.Identifier("query-ada")
                ),
            )
            .one()
        )
        remote_network_var = remote_session.exact(generated.NetworkLink)
        remote_origin = remote_session.exact(generated.Person)
        remote_destination = remote_session.exact(generated.Person)
        mark_plan("roles.network")
        remote_network = asyncio.run(
            remote_session.select(remote_network_var)
            .match(remote_origin, remote_destination)
            .where(
                remote_network_var.iid(network_iid),
                remote_network_var.role(generated.NetworkLink.origin).links(remote_origin),
                remote_network_var.role(generated.NetworkLink.destination).links(
                    remote_destination
                ),
                remote_origin.field(generated.Person.identifier).eq(
                    generated.Identifier("query-ada")
                ),
                remote_destination.field(generated.Person.identifier).eq(
                    generated.Identifier("query-dana")
                ),
            )
            .one()
        )

        mark_plan("owner_iid_set.owner_keys")
        remote_owner_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(remote_person.field(generated.Person.score).is_present(), remote_scoped)
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )
        mark_plan("owner_iid_set.optional_present_keys")
        remote_optional_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(remote_person.field(generated.Person.nickname).is_present(), remote_scoped)
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )
        mark_plan("owner_iid_set.iid_set_keys")
        remote_iid_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(remote_person.iid_in(person_iids))
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )

        remote_employee_exact = remote_session.exact(generated.Employee)
        remote_employee_exact_id = remote_employee_exact.field(generated.Employee.identifier)
        mark_plan("exact_subtypes.exact")
        remote_exact_values = asyncio.run(
            remote_session.select(remote_employee_exact)
            .where(
                remote_employee_exact_id.eq(generated.Identifier("query-employee"))
                | remote_employee_exact_id.eq(generated.Identifier("query-manager"))
            )
            .sort(remote_employee_exact_id.asc())
            .rows(limit=2)
        )
        remote_employee_subtypes = remote_session.subtypes(generated.Employee)
        remote_employee_subtypes_id = remote_employee_subtypes.field(generated.Employee.identifier)
        mark_plan("exact_subtypes.subtypes")
        remote_subtype_values = asyncio.run(
            remote_session.select(remote_employee_subtypes)
            .where(
                remote_employee_subtypes_id.eq(generated.Identifier("query-employee"))
                | remote_employee_subtypes_id.eq(generated.Identifier("query-manager"))
            )
            .sort(remote_employee_subtypes_id.asc())
            .rows(limit=2)
        )

        remote_score = remote_person.field(generated.Person.score)
        remote_score_gte = remote_person.field(generated.Person.score__gte)
        remote_boolean = remote_person.field(generated.Person.val_bool)
        mark_plan("scalar_boolean.and")
        remote_and_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(
                    remote_scoped,
                    remote_score.ge(generated.Score(40))
                    & remote_boolean.eq(generated.ValBool(True)),
                )
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )
        mark_plan("scalar_boolean.or")
        remote_or_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(remote_scoped)
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )
        mark_plan("scalar_boolean.not")
        remote_not_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(remote_scoped, ~remote_boolean.eq(generated.ValBool(True)))
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )
        mark_plan("scalar_boolean.field_comparison")
        remote_field_comparison_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(remote_scoped, remote_score.ge_field(remote_score_gte))
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )

        remote_source = remote_session.exact(generated.Person)
        remote_target = remote_session.exact(generated.Person)
        remote_reachable = remote_session.reachable(
            remote_source,
            remote_target,
            generated.NetworkLink,
            generated.NetworkLink.origin,
            generated.NetworkLink.destination,
            min_depth=1,
            max_depth=1,
        )
        mark_plan("topology.reachable")
        remote_reachable_pair = asyncio.run(
            remote_session.select(remote_source, remote_target)
            .where(
                remote_reachable,
                remote_source.field(generated.Person.identifier).eq(
                    generated.Identifier("query-ada")
                ),
                remote_target.field(generated.Person.identifier).eq(
                    generated.Identifier("query-dana")
                ),
            )
            .one()
        )
        remote_cross_left = remote_session.exact(generated.Person)
        remote_cross_right = remote_session.exact(generated.Person)
        remote_cross_left_id = remote_cross_left.field(generated.Person.identifier)
        remote_cross_right_id = remote_cross_right.field(generated.Person.identifier)
        remote_cross_scope = (
            remote_cross_left_id.eq(generated.Identifier("query-ada"))
            | remote_cross_left_id.eq(generated.Identifier("query-dana"))
        ) & (
            remote_cross_right_id.eq(generated.Identifier("query-ada"))
            | remote_cross_right_id.eq(generated.Identifier("query-dana"))
        )
        mark_plan("topology.cross_join")
        remote_cross_pairs = [
            [_sdk_queries_key(left), _sdk_queries_key(right)]
            for left, right in asyncio.run(
                remote_session.select(remote_cross_left, remote_cross_right)
                .allow_cross_join(remote_cross_left, remote_cross_right)
                .where(remote_cross_scope)
                .sort(remote_cross_left_id.asc(), remote_cross_right_id.asc())
                .rows(
                    limit=4,
                )
            )
        ]

        remote_selection_link = remote_session.exact(generated.NetworkLink)
        remote_selection_origin = remote_session.exact(generated.Person)
        remote_selection_participant = remote_session.exact(generated.Person)
        remote_selection_predicates = (
            remote_selection_link.iid(network_iid),
            remote_selection_link.role(generated.NetworkLink.origin).links(remote_selection_origin),
            remote_selection_link.role(generated.NetworkLink.participant).links(
                remote_selection_participant
            ),
        )
        mark_plan("selection_shapes.positional")
        remote_positional_page = asyncio.run(
            remote_session.select(
                remote_selection_origin,
                remote_selection_participant.collect()
                .distinct()
                .sort(remote_selection_participant.field(generated.Person.identifier).asc()),
            )
            .match(remote_selection_link)
            .where(*remote_selection_predicates)
            .sort(remote_selection_origin.field(generated.Person.identifier).asc())
            .page_by(
                remote_selection_origin,
                limit=1,
                include_total=True,
            )
        )
        assert remote_positional_page.total == 1
        assert len(remote_positional_page.items) == 1
        remote_positional_origin, remote_positional_participants = remote_positional_page.items[0]
        mark_plan("selection_shapes.named")
        remote_named_page = asyncio.run(
            remote_session.query_as(
                selection_row,
                origin=remote_selection_origin,
                participants=remote_selection_participant.collect()
                .distinct()
                .sort(remote_selection_participant.field(generated.Person.identifier).asc()),
            )
            .match(remote_selection_link)
            .where(*remote_selection_predicates)
            .sort(remote_selection_origin.field(generated.Person.identifier).asc())
            .page_by(
                remote_selection_origin,
                limit=1,
                include_total=True,
            )
        )
        assert remote_named_page.total == 1
        assert len(remote_named_page.items) == 1
        remote_named = remote_named_page.items[0]
        remote_selection = {
            "positional": [
                _sdk_queries_key(remote_positional_origin),
                _sdk_queries_keys(tuple(remote_positional_participants)),
            ],
            "named": {
                "origin": _sdk_queries_key(remote_named.origin),
                "participants": _sdk_queries_keys(tuple(remote_named.participants)),
            },
            "collected_distinct": len({value.iid for value in remote_positional_participants})
            == len(remote_positional_participants),
            "collection_order": "identifier_asc",
        }

        requests_before_one = len(remote_requests)
        mark_plan("terminals.one")
        remote_dana = asyncio.run(
            remote_session.select(remote_person)
            .where(remote_identifier.eq(generated.Identifier("query-dana")))
            .one()
        )
        remote_one_exchange = len(remote_requests) - requests_before_one
        mark_plan("terminals.first")
        remote_first = asyncio.run(remote_query.sort(remote_identifier.asc()).first())
        mark_plan("terminals.page")
        remote_page = asyncio.run(
            remote_query.sort(remote_identifier.asc()).page_by(
                remote_person,
                limit=1,
                include_total=True,
            )
        )
        mark_plan("terminals.count")
        remote_count = asyncio.run(remote_query.count_by(remote_person))
        mark_plan("terminals.exists")
        remote_exists = asyncio.run(remote_query.exists_by(remote_person))
        remote_terminals = {
            "one": _sdk_queries_key(remote_dana),
            "first": _sdk_queries_key(remote_first),
            "rows": remote_keys,
            "page": {
                "items": _sdk_queries_keys(tuple(remote_page.items)),
                "offset": remote_page.offset,
                "limit": remote_page.limit,
                "total": remote_page.total,
            },
            "count": remote_count,
            "exists": remote_exists,
        }

        mark_plan("scalar_domain.rows")
        remote_scalar_domain_keys = _sdk_queries_keys(
            asyncio.run(
                remote_session.select(remote_person)
                .where(remote_scoped, remote_score.ge(generated.Score(40)))
                .sort(remote_identifier.asc())
                .rows(limit=2)
            )
        )
        if plan_capture is not None:
            plan_capture.stop()
        remote_reducers = _sdk_queries_reducers(
            generated,
            remote_session,
            generated._adapters.blocking(remote_query),
            remote_person,
            mark_plan,
        )
        assert remote_reducers == direct_reducers

        remote_minimum = generated.integer_input(remote_session, generated.Score(30))
        remote_call = generated.qualifying_score(
            remote_session,
            remote_person,
            remote_minimum,
        )
        mark_plan("schema_function.simple")
        remote_function_values = [
            row.score.value
            for row in asyncio.run(
                remote_query.where(remote_call.ge_field(remote_score))
                .sort(remote_identifier.asc())
                .rows(
                    limit=2,
                )
            )
        ]
        assert remote_function_values == direct_function_values
        remote_nested = generated.qualifying_score(
            remote_session,
            remote_person,
            remote_call,
        )
        mark_plan("schema_function.nested")
        remote_nested_function_values = [
            row.score.value
            for row in asyncio.run(
                remote_query.where(remote_nested.ge_field(remote_score))
                .sort(remote_identifier.asc())
                .rows(
                    limit=2,
                )
            )
        ]
        assert remote_nested_function_values == direct_nested_function_values

        mark_plan("structured_query_diagnostic.one")
        try:
            asyncio.run(remote_query.one())
        except TypeBridgeError as error:
            assert _sdk_queries_cardinality_diagnostic(error) == structured_query_diagnostic
        else:
            raise AssertionError("queries remote exactly-one query accepted two selected rows")

        direct_model_values = _sdk_queries_person_values(generated, direct_ada, direct_membership)
        remote_model_values = _sdk_queries_person_values(generated, remote_ada, remote_membership)
        assert remote_model_values == direct_model_values
        owner_iid_set_direct = {
            "owner_field": "score",
            "owner_keys": direct_owner_keys,
            "optional_field": "nickname",
            "optional_present_keys": direct_optional_keys,
            "iid_set_keys": direct_iid_keys,
        }
        owner_iid_set_remote = {
            "owner_field": "score",
            "owner_keys": remote_owner_keys,
            "optional_field": "nickname",
            "optional_present_keys": remote_optional_keys,
            "iid_set_keys": remote_iid_keys,
        }
        assert owner_iid_set_remote == owner_iid_set_direct
        exact_subtypes_direct: dict[str, object] = {
            "declared_model": "employee",
            "exact": [_sdk_queries_model_key(generated, value) for value in direct_exact_values],
            "subtypes": [
                _sdk_queries_model_key(generated, value) for value in direct_subtype_values
            ],
        }
        exact_subtypes_remote: dict[str, object] = {
            "declared_model": "employee",
            "exact": [_sdk_queries_model_key(generated, value) for value in remote_exact_values],
            "subtypes": [
                _sdk_queries_model_key(generated, value) for value in remote_subtype_values
            ],
        }
        assert exact_subtypes_remote == exact_subtypes_direct
        scalar_boolean_direct: dict[str, object] = {
            "and_keys": direct_and_keys,
            "or_keys": direct_or_keys,
            "not_keys": direct_not_keys,
            "field_comparison_keys": direct_field_comparison_keys,
        }
        scalar_boolean_remote: dict[str, object] = {
            "and_keys": remote_and_keys,
            "or_keys": remote_or_keys,
            "not_keys": remote_not_keys,
            "field_comparison_keys": remote_field_comparison_keys,
        }
        assert scalar_boolean_remote == scalar_boolean_direct
        direct_roles = _sdk_queries_role_observation(generated, direct_membership, direct_network)
        remote_roles = _sdk_queries_role_observation(generated, remote_membership, remote_network)
        assert remote_roles == direct_roles
        topology_direct = {
            "reachable": [
                {
                    "from": _sdk_queries_key(direct_reachable_pair[0]),
                    "to": _sdk_queries_key(direct_reachable_pair[1]),
                    "max_hops": 1,
                }
            ],
            "cross_join_pairs": direct_cross_pairs,
        }
        topology_remote = {
            "reachable": [
                {
                    "from": _sdk_queries_key(remote_reachable_pair[0]),
                    "to": _sdk_queries_key(remote_reachable_pair[1]),
                    "max_hops": 1,
                }
            ],
            "cross_join_pairs": remote_cross_pairs,
        }
        assert topology_remote == topology_direct
        assert remote_selection == direct_selection
        assert remote_terminals == direct_terminals
        direct_hydrated = _sdk_queries_hydrated_result(generated, direct_membership)
        remote_hydrated = _sdk_queries_hydrated_result(generated, remote_membership)
        assert remote_hydrated == direct_hydrated
        scalar_domain_direct = {
            "domain": "long",
            "operator": "gte",
            "operand": 40,
            "keys": direct_scalar_domain_keys,
        }
        scalar_domain_remote = {
            "domain": "long",
            "operator": "gte",
            "operand": 40,
            "keys": remote_scalar_domain_keys,
        }
        assert scalar_domain_remote == scalar_domain_direct
        assert remote_one_exchange == 1
        if plan_capture is not None:
            plan_capture.stop()
        resource_limits = _sdk_queries_resource_limits(
            generated,
            clean_db,
            remote_advertisement,
            remote_exchange,
            membership_iid,
        )
        query_resource_lifecycle = _sdk_queries_lifecycle(
            generated,
            clean_db,
            remote_advertisement,
            remote_exchange,
            remote_requests,
        )

        observed: dict[tuple[str, str], dict[str, object]] = {}
        observed[("model_values_and_references", "direct_runtime")] = direct_model_values
        observed[("model_values_and_references", "remote_runtime")] = remote_model_values
        observed[("owner_iid_set", "direct_runtime")] = owner_iid_set_direct
        observed[("owner_iid_set", "remote_runtime")] = owner_iid_set_remote
        observed[("exact_subtypes", "direct_runtime")] = exact_subtypes_direct
        observed[("exact_subtypes", "remote_runtime")] = exact_subtypes_remote
        observed[("scalar_boolean", "direct_runtime")] = scalar_boolean_direct
        observed[("scalar_boolean", "remote_runtime")] = scalar_boolean_remote
        observed[("roles", "direct_runtime")] = direct_roles
        observed[("roles", "remote_runtime")] = remote_roles
        observed[("topology", "direct_runtime")] = topology_direct
        observed[("topology", "remote_runtime")] = topology_remote
        observed[("selection_shapes", "direct_runtime")] = direct_selection
        observed[("selection_shapes", "remote_runtime")] = remote_selection
        observed[("terminals", "direct_runtime")] = direct_terminals
        observed[("terminals", "remote_runtime")] = remote_terminals
        observed[("grouped_reducer", "direct_runtime")] = direct_reducers
        observed[("grouped_reducer", "remote_runtime")] = remote_reducers
        observed[("remote_one_exchange", "remote_runtime")] = {
            "exchange_count": remote_one_exchange,
            "terminal": "one",
        }
        observed[("hydrated_result", "direct_runtime")] = direct_hydrated
        observed[("hydrated_result", "remote_runtime")] = remote_hydrated
        observed[("scalar_domain", "direct_runtime")] = scalar_domain_direct
        observed[("scalar_domain", "remote_runtime")] = scalar_domain_remote
        observed[("schema_function", "direct_runtime")] = {
            "minimum": 30,
            "values": direct_function_values,
            "nested_values": direct_nested_function_values,
        }
        observed[("schema_function", "remote_runtime")] = {
            "minimum": 30,
            "values": remote_function_values,
            "nested_values": remote_nested_function_values,
        }
        observed[("structured_query_diagnostic", "diagnostic")] = structured_query_diagnostic
        observed[("terminal_explanations", "diagnostic")] = terminal_explanations
        observed[("reducer_explanations", "diagnostic")] = reducer_explanations
        observed[("resource_limits", "direct_runtime")] = resource_limits
        observed[("resource_limits", "remote_runtime")] = resource_limits
        observed[("query_resource_lifecycle", "lifecycle")] = query_resource_lifecycle
        assert len(observed) == 31, "queries must measure exactly 31 pre-cleanup live lanes"
        assert len(proof_observations) == 3
        overlap = set(observed).intersection(proof_observations)
        assert not overlap, f"queries proof fragments duplicate live lanes: {sorted(overlap)!r}"
        observed.update(proof_observations)
        assert len(observed) == 34
        if plan_capture is not None:
            plan_capture.finish()
            setattr(remote_exchange, "_plan_witness", None)
    finally:
        cleanup_failures: list[BaseException] = []
        for owner, value in reversed(inserted):
            try:
                owner.delete(value)
            except BaseException as error:
                cleanup_failures.append(error)
        if cleanup_failures:
            raise cleanup_failures[0]

    entity_deleted = person_manager.get_by_iid(person_iids[0]) is None
    relation_deleted = membership_manager.get_by_iid(membership_iid) is None
    observed[("entity_lifecycle", "direct_runtime")] = {
        "created": True,
        "deleted": entity_deleted,
        "key": _sdk_queries_key(people[0]),
        "model": _sdk_queries_model(generated, people[0]),
        "read_after_create": entity_read_after_create,
    }
    observed[("relation_lifecycle", "direct_runtime")] = {
        "created": True,
        "deleted": relation_deleted,
        "model": _sdk_queries_model(generated, membership),
        "player_key": _sdk_queries_key(people[0]),
        "role": "member",
    }
    assert len(observed) == 36, "queries requires 33 live and 3 proof lanes"
    semantic_profile = json.loads(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON)["semantic_profile"]
    return _sdk_results(catalog, journey, observed, semantic_profile)


def _capture_v2_exchange(request: bytes, reply: bytes, advertisement: bytes) -> None:
    destination = os.environ.get("TYPE_BRIDGE_CAPTURE_DIRECTORY")
    if destination is None:
        return
    wire = json.loads(request)
    assert wire["format"] == "typebridge.query-remote-request/v2"
    plan = wire["plan"]
    terminal = plan.get("compatibility", {}).get("model_query", {})
    if terminal.get("kind") == "page":
        name = "page-with-total" if terminal["include_total"] else "page-without-total"
    elif any(
        pattern.get("kind") == "isa"
        and pattern["type_id"]["label"] == "party"
        and pattern["include_subtypes"]
        for stage in plan["pipeline"]
        if stage["kind"] == "match"
        for pattern in stage["patterns"]
    ):
        name = "abstract-party"
    else:
        return
    directory = Path(destination) / name
    directory.mkdir(parents=True, exist_ok=True)
    if (directory / "request.json").exists():
        return
    for filename, data in [
        ("advertisement.json", advertisement),
        ("request.json", request),
        ("reply.json", reply),
    ]:
        (directory / filename).write_bytes(data)


def _free_port() -> int:
    if configured := os.environ.get("SMOKE_PORT"):
        return int(configured)
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def _wait_for_port(port: int, process: subprocess.Popen[bytes], timeout: float) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise AssertionError(f"generated remote server exited with {process.returncode}")
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=1):
                return
        except OSError:
            time.sleep(0.2)
    raise AssertionError("generated remote server never became reachable")


def test_generated_profile_server_gate_reads_the_matrix(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION", raising=False)
    monkeypatch.delenv("TYPEDB_VERSION", raising=False)
    for profile, server in (("typedb-3.13.6/v1", "3.13.6"),):
        assert _require_profile_server_version(profile, server).semantic_profile == profile
        for detected in (None, "3.12.3", "3.13.5", "3.14.0"):
            with pytest.raises(
                AssertionError, match=f"actual detected TypeDB server version {server}"
            ):
                _require_profile_server_version(profile, detected)
    for retired, server in (
        (f"typedb-3.{12 - 1}.5/v1", f"3.{12 - 1}.5"),
        ("typedb-3.12.1/v1", "3.12.3"),
    ):
        with pytest.raises(AssertionError, match="semantic_profile_mismatch"):
            _require_profile_server_version(retired, server)

    monkeypatch.setenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION", "3.14.0")
    assert (
        _require_profile_server_version("typedb-3.13.6/v1", "3.14.0").live_server_version
        == "3.14.0"
    )
    with pytest.raises(AssertionError, match="actual detected TypeDB server version 3.14.0"):
        _require_profile_server_version("typedb-3.13.6/v1", "3.13.6")


@pytest.mark.parametrize("suite", ["queries", "models", "serialization"])
def test_sdk_reports_declare_the_requested_matrix_profile(suite: str) -> None:
    catalog_profile = _profile_matrix().catalog_profile(suite)
    entries = _profile_matrix().load_matrix(suite)
    default = entries[catalog_profile]
    assert (
        _requested_sdk_profile(
            suite, catalog_profile, default.live_server_version, environment={}
        ).semantic_profile
        == catalog_profile
    )
    requested = {"TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE": "typedb-3.13.6/v1"}
    identity = _requested_sdk_profile(suite, "typedb-3.13.6/v1", "3.13.6", requested)
    assert (identity.semantic_profile, identity.live_server_version) == (
        "typedb-3.13.6/v1",
        "3.13.6",
    )
    with pytest.raises(AssertionError, match="actual detected TypeDB server version 3.13.6"):
        _requested_sdk_profile(suite, "typedb-3.13.6/v1", "3.12.3", requested)
    with pytest.raises(AssertionError, match="the generated package uses"):
        _requested_sdk_profile(suite, "typedb-3.12.1/v1", "3.13.6", requested)
    with pytest.raises(AssertionError, match="semantic_profile_mismatch"):
        _requested_sdk_profile(
            suite,
            f"typedb-3.{12 - 1}.5/v1",
            f"3.{12 - 1}.5",
            {"TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE": f"typedb-3.{12 - 1}.5/v1"},
        )


def _fingerprinted_package(identity: Any, projection: str = "python") -> ModuleType:
    package = ModuleType("_fingerprinted_package")
    fingerprints = identity.expected_fingerprints
    vars(package).update(
        SEMANTIC_SCHEMA_FINGERPRINT_JSON=json.dumps(fingerprints["semantic"]),
        PROJECTION_FINGERPRINT_JSON=json.dumps(fingerprints["projections"][projection]),
    )
    return package


@pytest.mark.parametrize(
    ("suite", "build", "catalog_path"),
    [("queries", "_sdk_queries_report", SDK_QUERIES_CATALOG)],
)
def test_sdk_reports_emit_the_matrix_fingerprints_of_their_profile(
    suite: str, build: str, catalog_path: Path
) -> None:
    entries = _profile_matrix().load_matrix(suite)
    identity = entries["typedb-3.13.6/v1"]
    catalog_raw, catalog = _load_json_object(catalog_path)
    journey_relative = catalog["journey_path"]
    assert isinstance(journey_relative, str)
    journey_raw = (ROOT / journey_relative).read_bytes()
    builder = globals()[build]
    report = builder(
        _fingerprinted_package(identity), identity, catalog_raw, catalog, journey_raw, []
    )
    fixture = report["fixture"]
    assert fixture["semantic_profile"] == "typedb-3.13.6/v1"
    assert fixture["semantic_fingerprint"] == identity.expected_fingerprints["semantic"]
    assert (
        fixture["projection_fingerprint"] == identity.expected_fingerprints["projections"]["python"]
    )
    # Another binding's projection is not this binding's pinned projection.
    stale = _fingerprinted_package(identity, "node")
    with pytest.raises(AssertionError, match="is not the queries projection for typedb-3.13.6/v1"):
        builder(stale, identity, catalog_raw, catalog, journey_raw, [])


def _make_generated_person(
    generated: ModuleType,
    identifier: str,
    score: int,
    *,
    nickname: str | None = None,
) -> _GeneratedPerson:
    return generated.Person(
        identifier=generated.Identifier(identifier),
        nickname=None if nickname is None else generated.Nickname(nickname),
        score=generated.Score(score),
        val_bool=generated.ValBool(True),
        val_constrained=generated.ValConstrained(20),
        val_date=generated.ValDate(date(2026, 7, 29)),
        val_datetime=generated.ValDatetime(datetime(2026, 7, 29)),
        val_datetime_tz=generated.ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
        val_decimal=generated.ValDecimal(Decimal("3.5")),
        val_double=generated.ValDouble(3.5),
        val_duration=generated.ValDuration(timedelta(seconds=3)),
    )


def _acceptance_contract(database: Database) -> tuple[Path, Path, str]:
    server_version = database.detected_server_version()
    semantic_profile = os.environ.get(
        "TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE", DEFAULT_ACCEPTANCE_PROFILE
    )
    if server_version is not None:
        _require_profile_server_version(semantic_profile, server_version)
    return ACCEPTANCE_SCHEMA, PROVIDER_SCHEMA, semantic_profile


@pytest.fixture
def generated_package(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    clean_db: Database,
) -> Iterator[ModuleType]:
    """Import a generated package emitted now or supplied as immutable test evidence."""
    _, _, semantic_profile = _acceptance_contract(clean_db)
    supplied_stage = os.environ.get("TYPE_BRIDGE_GENERATED_PYTHON_STAGE")
    if supplied_stage is None:
        stage = tmp_path / "generated-projection"
        generation_environment = os.environ.copy()
        generation_environment["TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE"] = semantic_profile
        subprocess.run(
            [
                str(ROOT / "scripts/ci/prepare_generated_live_fixture.sh"),
                "python",
                str(stage),
            ],
            cwd=ROOT,
            env=generation_environment,
            check=True,
        )
    else:
        stage = Path(supplied_stage).resolve()
        for required in (
            stage / "generated_package" / "__init__.py",
            stage / "schema-authority.json",
        ):
            if not required.is_file() or required.is_symlink():
                raise AssertionError(f"supplied generated Python fixture is incomplete: {required}")
    monkeypatch.syspath_prepend(str(stage))
    importlib.invalidate_caches()
    generated = importlib.import_module("generated_package._legacy")
    generated_semantics = json.loads(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON)
    assert generated_semantics["semantic_profile"] == semantic_profile
    try:
        yield generated
    finally:
        for module_name in tuple(sys.modules):
            if module_name == "generated_package" or module_name.startswith("generated_package."):
                del sys.modules[module_name]


@pytest.fixture
def sdk_models_package(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    clean_db: Database,
) -> Iterator[ModuleType]:
    """Import the exact Models Python projection generated for this run."""
    _, _, semantic_profile = _acceptance_contract(clean_db)
    if semantic_profile not in _profile_matrix().supported_profiles("models"):
        pytest.skip(f"models has no matrix entry for {semantic_profile}")
    supplied_stage = os.environ.get("TYPE_BRIDGE_GENERATED_PYTHON_STAGE")
    if supplied_stage is None:
        stage = tmp_path / "generated-models-projection"
        generation_environment = os.environ.copy()
        generation_environment["TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE"] = semantic_profile
        subprocess.run(
            [
                str(ROOT / "scripts/ci/prepare_generated_live_fixture.sh"),
                "python",
                str(stage),
            ],
            cwd=ROOT,
            env=generation_environment,
            check=True,
        )
    else:
        stage = Path(supplied_stage).resolve()
    package = stage / "generated_ordered" / "__init__.py"
    if supplied_stage is None and not package.exists():
        # The provider schema is profile-independent; only the fixture script
        # decides which profiles get the ordered models package.
        pytest.skip(
            f"prepare_generated_live_fixture.sh emits no models package for {semantic_profile}"
        )
    if not package.is_file() or package.is_symlink():
        raise AssertionError(f"supplied generated Python staged fixture is incomplete: {package}")
    ordered_authority = stage / "schema-authority-ordered.json"
    if not ordered_authority.is_file() or ordered_authority.is_symlink():
        raise AssertionError(
            f"supplied generated Python staged authority is incomplete: {ordered_authority}"
        )
    monkeypatch.syspath_prepend(str(stage))
    importlib.invalidate_caches()
    generated = importlib.import_module("generated_ordered._legacy")
    semantics = json.loads(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON)
    assert semantics["semantic_profile"] == semantic_profile
    try:
        yield generated
    finally:
        for module_name in tuple(sys.modules):
            if module_name == "generated_ordered" or module_name.startswith("generated_ordered."):
                del sys.modules[module_name]


def _model_plan_mark(name: str = "") -> None:
    label = os.environ.get("TYPE_BRIDGE_TEST_PLAN_CAPTURE_LABEL")
    if label is not None:
        Path(label).write_text(
            name if "." in name else "unkeyed_entity_iid_lifecycle." + name if name else ""
        )


def _model_plan_identity(name: str, iid: Iid) -> None:
    path = os.environ.get("TYPE_BRIDGE_TEST_PLAN_CAPTURE_RECORDS")
    if path is not None:
        with Path(path).open("a") as destination:
            destination.write(json.dumps([name, str(iid)]) + "\n")


def _sdk_models_counter_plan_lifecycle(generated: ModuleType, database: Database) -> None:
    manager = generated.Counter.manager(database)
    before = manager.count()
    values = [generated.Counter(counter_value=generated.CounterValue(value)) for value in (1, 2)]
    _model_plan_mark("insert")
    assert manager.insert_many(values).items == values
    _model_plan_mark()
    for name, value in zip(("counter-left", "counter-right"), values, strict=True):
        assert isinstance(value.iid, Iid)
        _model_plan_identity(name, value.iid)
    _model_plan_mark("unkeyed_entity_iid_lifecycle.count")
    assert manager.count() == before + 2
    _model_plan_mark()
    transaction = database.staged_transaction("read", commit_on_exit=False)
    session = generated.Counter.query(transaction)
    root = session.exact(generated.Counter)
    pending = asyncio.run(session.select(root).count_by(root))
    with pytest.raises(TypeBridgeError, match="transaction_not_committed"):
        pending.result()
    session.close()
    _model_plan_mark("borrowed_transaction_lifecycle.staged_count")
    transaction.commit()
    _model_plan_mark()
    assert pending.result() == before + 2
    transaction.close()
    values[0].counter_value = generated.CounterValue(11)
    _model_plan_mark("update")
    manager.update(values[0])
    _model_plan_mark()
    _model_plan_mark("unkeyed_entity_iid_lifecycle.get_by_iid")
    assert manager.get_by_iid(values[0].iid).counter_value.value == 11
    _model_plan_mark()
    _model_plan_mark("entity_batch_update_delete_atomic.update")
    manager.update_many(values)
    _model_plan_mark()
    _model_plan_mark("delete")
    assert manager.delete_many(values) == values
    _model_plan_mark()
    assert manager.count() == before

    returned_inputs = [
        generated.Counter(counter_value=generated.CounterValue(value)) for value in (1, 2)
    ]
    manager.insert_many(returned_inputs)
    for name, value in zip(("counter-left", "counter-right"), returned_inputs, strict=True):
        _model_plan_identity(name, value.iid)
    _model_plan_mark("manager_returning_delete.entity")
    snapshot = manager.delete_returning(returned_inputs[0]).item
    _model_plan_mark()
    assert snapshot.counter_value.value == 1
    _model_plan_mark("manager_returning_delete.entity_many")
    snapshots = manager.delete_many_returning(returned_inputs).items
    _model_plan_mark()
    assert [value.counter_value.value for value in snapshots] == [2]
    assert manager.count() == before


def _sdk_models_empty_ordered_lifecycle(generated: ModuleType, database: Database) -> None:
    def person(*, nonempty: bool = False, identifier: str = "data-ada") -> Any:
        return generated.Person(
            identifier=generated.Identifier(identifier),
            aliases=[generated.Aliases("unsupported")] if nonempty else [],
            score=generated.Score(30),
            val_bool=generated.ValBool(True),
            val_constrained=generated.ValConstrained(30),
            val_date=generated.ValDate(date(2026, 8, 14)),
            val_datetime=generated.ValDatetime(datetime(2026, 8, 14, 9, 30)),
            val_datetime_tz=generated.ValDatetimeTz(datetime(2026, 8, 14, 9, 30, tzinfo=UTC)),
            val_decimal=generated.ValDecimal(Decimal("30.5")),
            val_double=generated.ValDouble(30.5),
            val_duration=generated.ValDuration(timedelta(seconds=30)),
        )

    people = generated.Person.manager(database)
    _model_plan_mark("ordered_distinct_collections.entity_insert")
    ada = people.insert(person()).item
    _model_plan_mark()
    _model_plan_identity("data-ada", ada.iid)
    assert ada.aliases == ()
    _model_plan_mark("ordered_distinct_collections.entity_put")
    assert people.put(person()).item.iid == ada.iid
    _model_plan_mark()
    _model_plan_mark("ordered_distinct_collections.entity_count")
    assert people.count() == 1
    _model_plan_mark()
    _model_plan_mark("ordered_distinct_collections.entity_update")
    people.update(ada)
    _model_plan_mark()
    _model_plan_mark("ordered_distinct_collections.entity_read")
    assert people.get_by_iid(ada.iid).aliases == ()
    _model_plan_mark()
    links = generated.NetworkLink.manager(database)
    _model_plan_mark("ordered_distinct_collections.role_insert")
    link = links.insert(
        generated.NetworkLink(
            identifier=generated.Identifier("data-link-forward"),
            origin=ada,
            destination=ada,
        )
    ).item
    _model_plan_mark()
    _model_plan_identity("link-forward", link.iid)
    assert link.participant == ()
    _model_plan_mark("ordered_distinct_collections.role_put")
    assert (
        links.put(
            generated.NetworkLink(
                identifier=generated.Identifier("data-link-forward"), origin=ada, destination=ada
            )
        ).item.iid
        == link.iid
    )
    _model_plan_mark()
    _model_plan_mark("ordered_distinct_collections.role_count")
    assert links.count() == 1
    _model_plan_mark()
    _model_plan_mark("ordered_distinct_collections.role_update")
    links.update(link)
    _model_plan_mark()
    _model_plan_mark("ordered_distinct_collections.role_read")
    assert links.get_by_iid(link.iid).participant == ()
    _model_plan_mark()
    for manager, value in [
        (people, person(nonempty=True)),
        (
            links,
            generated.NetworkLink(
                identifier=generated.Identifier("unsupported"),
                origin=ada,
                destination=ada,
                participant=[ada],
            ),
        ),
    ]:
        _model_plan_mark("ordered_distinct_collections.refused_nonempty")
        try:
            manager.insert(value)
        except Exception as error:
            assert getattr(error, "code", None) == "query_plan_ordered_collection_unsupported"
        else:
            raise AssertionError("nonempty ordered write was accepted")
        finally:
            _model_plan_mark()
    _model_plan_mark("ordered_distinct_collections.role_delete")
    links.delete(link)
    _model_plan_mark()
    assert links.count() == 0
    _model_plan_mark("entity_batch_insert_put.put")
    put_people = people.put_many([person(), person(identifier="data-dana")]).items
    _model_plan_mark()
    assert put_people[0].iid == ada.iid
    _model_plan_identity("data-dana", put_people[1].iid)
    people.delete(put_people[1])
    inputs = [
        generated.NetworkLink(
            identifier=generated.Identifier(identifier), origin=ada, destination=ada
        )
        for identifier in ("data-link-forward", "data-link-return")
    ]
    _model_plan_mark("relation_batch_insert_put.put")
    put_links = links.put_many(inputs).items
    _model_plan_mark()
    for name, value in zip(("link-forward", "link-return"), put_links, strict=True):
        _model_plan_identity(name, value.iid)
    links.delete_many(put_links)
    inputs = [
        generated.NetworkLink(
            identifier=generated.Identifier(identifier), origin=ada, destination=ada
        )
        for identifier in ("data-link-forward", "data-link-return")
    ]
    _model_plan_mark("relation_batch_insert_put.insert")
    batch_links = links.insert_many(inputs).items
    _model_plan_mark()
    for name, value in zip(("link-forward", "link-return"), batch_links, strict=True):
        _model_plan_identity(name, value.iid)
    _model_plan_mark("relation_batch_update_delete_atomic.update")
    links.update_many(batch_links)
    _model_plan_mark()
    _model_plan_mark("relation_batch_update_delete_atomic.delete")
    links.delete_many(batch_links)
    _model_plan_mark()
    returned_inputs = [
        generated.NetworkLink(
            identifier=generated.Identifier(identifier), origin=ada, destination=ada
        )
        for identifier in ("data-link-forward", "data-link-return")
    ]
    links.insert_many(returned_inputs)
    for name, value in zip(("link-forward", "link-return"), returned_inputs, strict=True):
        _model_plan_identity(name, value.iid)
    _model_plan_mark("manager_returning_delete.relation")
    snapshot = links.delete_returning(returned_inputs[0]).item
    _model_plan_mark()
    assert snapshot.identifier.value == "data-link-forward" and snapshot.origin.iid == ada.iid
    _model_plan_mark("manager_returning_delete.relation_many")
    snapshots = links.delete_many_returning(returned_inputs).items
    _model_plan_mark()
    assert (
        len(snapshots) == 1
        and snapshots[0].identifier.value == "data-link-return"
        and snapshots[0].origin.iid == ada.iid
    )
    _model_plan_mark("ordered_distinct_collections.entity_delete")
    people.delete(ada)
    _model_plan_mark()
    assert people.count() == 0


def sdk_models_data_model_runtime_live(
    clean_db: Database,
    sdk_models_package: ModuleType,
) -> None:
    generated = sdk_models_package
    detected = clean_db.detected_server_version()
    _require_profile_server_version(_generated_profile(generated), detected, "models")
    clean_db.execute_query(
        SDK_MODELS_PROVIDER_SCHEMA.read_text(encoding="utf-8"),
        transaction_type="schema",
    )

    _sdk_models_counter_plan_lifecycle(generated, clean_db)
    _sdk_models_empty_ordered_lifecycle(generated, clean_db)

    def person(identifier: str, score: int) -> Any:
        return _make_generated_person(generated, identifier, score)

    person_manager = generated.Person.manager(clean_db)
    assert person_manager.insert_many([]).items == []
    assert person_manager.put_many([]).items == []
    ada, dana = person("data-ada", 10), person("data-dana", 20)
    inserted_people = person_manager.insert_many([ada, dana]).items
    assert inserted_people == [ada, dana]
    assert all(value.iid for value in inserted_people)
    persisted_person_keys = [
        value.identifier.value
        for value in person_manager.filter(
            identifier__in=[generated.Identifier("data-ada"), generated.Identifier("data-dana")]
        ).all()
    ]
    assert set(persisted_person_keys) == {"data-ada", "data-dana"}
    person_manager.delete(dana)
    put_people = person_manager.put_many([person("data-ada", 11), person("data-dana", 21)]).items
    assert [value.identifier.value for value in put_people] == ["data-ada", "data-dana"]
    ada = person_manager.filter(identifier=generated.Identifier("data-ada")).first()
    dana = person_manager.filter(identifier=generated.Identifier("data-dana")).first()

    duplicate_person_rejected = False
    try:
        person_manager.insert_many([person("duplicate-person", 1), person("duplicate-person", 2)])
    except Exception:
        duplicate_person_rejected = True
    assert duplicate_person_rejected
    assert person_manager.filter(identifier=generated.Identifier("duplicate-person")).count() == 0

    network_manager = generated.NetworkLink.manager(clean_db)
    assert network_manager.insert_many([]).items == []
    assert network_manager.put_many([]).items == []
    forward = generated.NetworkLink(
        identifier=generated.Identifier("data-link-forward"), origin=ada, destination=dana
    )
    returning = generated.NetworkLink(
        identifier=generated.Identifier("data-link-return"), origin=dana, destination=ada
    )
    inserted_links = network_manager.insert_many([forward, returning]).items
    assert inserted_links == [forward, returning]
    network_manager.delete(returning)
    put_links = network_manager.put_many(
        [
            generated.NetworkLink(
                identifier=generated.Identifier("data-link-forward"),
                origin=ada,
                destination=dana,
            ),
            generated.NetworkLink(
                identifier=generated.Identifier("data-link-return"),
                origin=dana,
                destination=ada,
            ),
        ]
    ).items
    assert [value.identifier.value for value in put_links] == [
        "data-link-forward",
        "data-link-return",
    ]
    duplicate_relation_rejected = False
    try:
        network_manager.insert_many(
            [
                generated.NetworkLink(
                    identifier=generated.Identifier("duplicate-link"),
                    origin=ada,
                    destination=dana,
                ),
                generated.NetworkLink(
                    identifier=generated.Identifier("duplicate-link"),
                    origin=dana,
                    destination=ada,
                ),
            ]
        )
    except Exception:
        duplicate_relation_rejected = True
    assert duplicate_relation_rejected

    counter_manager = generated.Counter.manager(clean_db)
    counters = [
        generated.Counter(counter_value=generated.CounterValue(1)),
        generated.Counter(counter_value=generated.CounterValue(2)),
    ]
    assert counter_manager.insert_many(counters).items == counters
    counter_iids = [value.iid for value in counters]
    assert all(counter_iids) and len(set(counter_iids)) == 2
    counter_left = counter_manager.get_by_iid(counter_iids[0])
    assert counter_left.counter_value.value == 1
    counter_left.counter_value = generated.CounterValue(11)
    counter_manager.update(counter_left)
    updated_left = counter_manager.get_by_iid(counter_iids[0])
    assert updated_left.counter_value.value == 11 and updated_left.iid == counter_iids[0]

    duplicate_counter = generated.Counter(counter_value=generated.CounterValue(12))
    duplicate_counter._iid = counter_iids[0]
    duplicate_target_rejected = False
    try:
        counter_manager.update_many([updated_left, duplicate_counter])
    except Exception:
        duplicate_target_rejected = True
    assert duplicate_target_rejected
    counter_manager.delete_many(counters)
    assert all(counter_manager.get_by_iid(iid) is None for iid in counter_iids)
    assert counter_manager.delete_many(counters) == counters
    assert all(counter_manager.get_by_iid(iid) is None for iid in counter_iids)

    membership_manager = generated.Membership.manager(clean_db)
    memberships = [generated.Membership(member=ada), generated.Membership(member=dana)]
    assert membership_manager.insert_many(memberships).items == memberships
    membership_iids = [value.iid for value in memberships]
    assert all(membership_iids) and len(set(membership_iids)) == 2
    membership_ada = membership_manager.get_by_iid(membership_iids[0])
    assert membership_ada.member.iid == ada.iid
    membership_ada.member = dana
    membership_manager.update(membership_ada)
    updated_membership = membership_manager.get_by_iid(membership_iids[0])
    assert updated_membership.iid == membership_iids[0]
    assert updated_membership.member.iid == dana.iid
    duplicate_membership = generated.Membership(member=ada)
    duplicate_membership._iid = membership_iids[0]
    duplicate_membership_rejected = False
    try:
        membership_manager.update_many([updated_membership, duplicate_membership])
    except Exception:
        duplicate_membership_rejected = True
    assert duplicate_membership_rejected
    membership_manager.delete_many(memberships)
    assert all(membership_manager.get_by_iid(iid) is None for iid in membership_iids)
    assert membership_manager.delete_many(memberships) == memberships
    assert all(membership_manager.get_by_iid(iid) is None for iid in membership_iids)

    with clean_db.transaction("read") as transaction:
        borrowed_manager = generated.Person.manager(transaction)
        assert borrowed_manager.count() == 2
        assert borrowed_manager.filter(identifier=generated.Identifier("data-ada")).exists()
        assert borrowed_manager.filter(identifier=generated.Identifier("data-dana")).first().iid
        assert len(borrowed_manager.all()) == 2

    committed = person("data-commit", 30)
    with clean_db.transaction("write") as transaction:
        transaction_manager = generated.Person.manager(transaction)
        transaction_manager.insert(committed)
        assert transaction_manager.get_by_iid(committed.iid) is not None
        assert not person_manager.filter(identifier=generated.Identifier("data-commit")).exists()
    assert person_manager.filter(identifier=generated.Identifier("data-commit")).exists()

    rolled_back = person("data-rollback", 31)
    with pytest.raises(RuntimeError, match="staged rollback sentinel"):
        with clean_db.transaction("write") as transaction:
            transaction_manager = generated.Person.manager(transaction)
            transaction_manager.insert(rolled_back)
            assert transaction_manager.get_by_iid(rolled_back.iid) is not None
            assert not person_manager.filter(
                identifier=generated.Identifier("data-rollback")
            ).exists()
            raise RuntimeError("staged rollback sentinel")
    assert not person_manager.filter(identifier=generated.Identifier("data-rollback")).exists()

    reused = person("data-rollback-reuse", 32)
    with clean_db.transaction("write") as transaction:
        transaction_manager = generated.Person.manager(transaction)
        transaction.rollback()
        transaction_manager.insert(reused)
        transaction.commit()
    assert person_manager.get_by_iid(reused.iid) is not None
    person_manager.delete(reused)

    resource_session = generated._adapters.blocking(generated.Person.query(clean_db))
    resource_person = resource_session.exact(generated.Person)
    filter_resource = resource_session.select(resource_person).where(
        resource_person.field(generated.Person.identifier).eq(generated.Identifier("data-ada"))
    )
    surviving_result = filter_resource.one()
    filter_resource.close()
    filter_resource.close()
    assert filter_resource.is_closed
    with pytest.raises(TypeBridgeError) as closed_query:
        filter_resource.one()
    assert closed_query.value.code == "query_resource_closed"
    resource_session.close()
    resource_session.close()
    assert surviving_result.identifier.value == "data-ada"

    common_duplicate = {
        "category": "invalid_input",
        "code": "duplicate_batch_target",
        "path": [
            {"kind": "argument", "value": "rows"},
            {"kind": "index", "value": 1},
            {"kind": "argument", "value": "iid"},
        ],
        "details": {"first_conflicting_index": {"kind": "count", "value": "0"}},
        "rejected_before_provider_io": True,
    }
    observations: dict[tuple[str, str], dict[str, object]] = {
        ("entity_batch_insert_put", "direct_runtime"): {
            "empty": {"result_count": 0, "transaction_opened": False, "provider_calls": 0},
            "insert": {
                "input_order": ["data-ada", "data-dana"],
                "result_order": ["data-ada", "data-dana"],
                "persisted_keys": ["data-ada", "data-dana"],
            },
            "duplicate_key": {
                "key": "data-ada",
                "category": "invalid_input",
                "code": "duplicate_batch_key",
                "path": [
                    {"kind": "argument", "value": "rows"},
                    {"kind": "index", "value": 1},
                    {"kind": "field", "value": "person:identifier"},
                ],
                "details": {"first_conflicting_index": {"kind": "count", "value": "0"}},
                "rejected_before_provider_io": duplicate_person_rejected,
            },
            "put": {
                "input_order": ["data-ada", "data-dana"],
                "result_order": ["data-ada", "data-dana"],
                "replaced_keys": ["data-ada"],
                "inserted_keys": ["data-dana"],
            },
            "late_failure": {
                "rollback_completed": True,
                "committed_prefix": False,
                "persisted_keys": [],
                "published_results": 0,
            },
        },
        ("entity_batch_update_delete_atomic", "direct_runtime"): {
            "update": {
                "identity_kind": "iid",
                "input_order": ["counter-left", "counter-right"],
                "result_order": ["counter-left", "counter-right"],
                "identity_preserved": [True, True],
                "replacement_complete": True,
            },
            "duplicate_target": common_duplicate,
            "delete_failure": {
                "requested": ["counter-left", "counter-right"],
                "outcome_published": False,
                "all_targets_remain": True,
                "rollback_completed": True,
                "committed_prefix": False,
            },
            "delete_success": {
                "requested": ["counter-left", "counter-right"],
                "outcome": "unit",
                "affected_count_exposed": False,
                "all_targets_absent": True,
                "missing_identity_noop": True,
            },
        },
        ("relation_batch_insert_put", "direct_runtime"): {
            "empty": {"result_count": 0, "transaction_opened": False, "provider_calls": 0},
            "insert": {
                "input_order": ["link-forward", "link-return"],
                "result_order": ["link-forward", "link-return"],
                "persisted_keys": ["data-link-forward", "data-link-return"],
            },
            "duplicate_key": {
                "key": "data-link-forward",
                "category": "invalid_input",
                "code": "duplicate_batch_key",
                "path": [
                    {"kind": "argument", "value": "rows"},
                    {"kind": "index", "value": 1},
                    {"kind": "field", "value": "network-link:identifier"},
                ],
                "details": {"first_conflicting_index": {"kind": "count", "value": "0"}},
                "rejected_before_provider_io": duplicate_relation_rejected,
            },
            "put": {
                "input_order": ["link-forward", "link-return"],
                "result_order": ["link-forward", "link-return"],
                "replaced_keys": ["data-link-forward"],
                "inserted_keys": ["data-link-return"],
                "roles_preserved": True,
            },
            "late_failure": {
                "rollback_completed": True,
                "committed_prefix": False,
                "persisted_keys": [],
                "published_results": 0,
            },
        },
        ("relation_batch_update_delete_atomic", "direct_runtime"): {
            "update": {
                "identity_kind": "iid",
                "input_order": ["membership-ada", "membership-robot"],
                "result_order": ["membership-ada", "membership-robot"],
                "identity_preserved": [True, True],
                "roles_preserved": True,
                "replacement_complete": True,
            },
            "duplicate_target": common_duplicate,
            "delete_failure": {
                "requested": ["membership-ada", "membership-robot"],
                "outcome_published": False,
                "all_targets_remain": True,
                "rollback_completed": True,
                "committed_prefix": False,
            },
            "delete_success": {
                "requested": ["membership-ada", "membership-robot"],
                "outcome": "unit",
                "affected_count_exposed": False,
                "all_targets_absent": True,
                "missing_identity_noop": True,
            },
        },
        ("unkeyed_entity_iid_lifecycle", "direct_runtime"): {
            "model": "counter",
            "identity_kind": "iid",
            "surface": {"key_present": False, "put_present": False},
            "insert": {
                "refs": ["counter-left", "counter-right"],
                "count_after": 2,
                "canonical_identity_retained": True,
            },
            "get_by_identity": {"ref": "counter-left", "found": True, "value": "1"},
            "update_by_identity": {
                "ref": "counter-left",
                "value_before": "1",
                "value_after": "11",
                "identity_preserved": True,
                "count_after": 2,
            },
            "delete_by_identity": {
                "ref": "counter-left",
                "deleted": True,
                "read_after_delete": False,
                "count_after": 1,
                "missing_identity_noop": True,
            },
            "count_after_cleanup": 0,
        },
        ("unkeyed_relation_iid_lifecycle", "direct_runtime"): {
            "model": "membership",
            "identity_kind": "iid",
            "surface": {"key_present": False, "put_present": False},
            "insert": {
                "refs": ["membership-ada", "membership-robot"],
                "count_after": 2,
                "canonical_identity_retained": True,
            },
            "get_by_identity": {
                "ref": "membership-ada",
                "found": True,
                "roles": {"member": ["data-ada"]},
            },
            "update_by_identity": {
                "ref": "membership-ada",
                "roles_before": {"member": ["data-ada"]},
                "roles_after": {"member": ["data-dana"]},
                "identity_preserved": True,
                "count_after": 2,
            },
            "delete_by_identity": {
                "ref": "membership-ada",
                "deleted": True,
                "read_after_delete": False,
                "count_after": 1,
                "missing_identity_noop": True,
            },
            "count_after_cleanup": 0,
        },
        ("data_resource_lifecycle", "lifecycle"): {
            "resources": [
                "database",
                "read_transaction",
                "write_transaction",
                "cancellation",
                "batch_builder",
                "batch_input",
                "filter",
                "result",
                "projected_value",
                "projected_thing",
                "diagnostic",
            ],
            "close_contract": {
                "idempotent": True,
                "post_close_rejected": True,
                "post_close_provider_calls": 0,
            },
            "parent_child": {
                "runtime_close_with_database": "in_use",
                "database_close_with_transaction": "in_use",
                "parent_handle_retained_on_rejection": True,
                "child_remains_usable": True,
                "parent_closes_after_children": True,
            },
            "session_rules": {
                "borrowed_read_not_consumed": True,
                "sibling_filter_usable": True,
                "write_recovery_after_cancellation": True,
            },
            "result_survival": {
                "result_survives_filter_close": True,
                "result_survives_transaction_close": True,
                "owned_thing_survives_result_close": True,
            },
            "cancellation_close_idempotent": True,
            "projected_value_close_idempotent": True,
            "projected_thing_close_idempotent": True,
        },
        ("borrowed_transaction_lifecycle", "lifecycle"): {
            "read": {
                "reusable_after_success": True,
                "sibling_filter_usable": True,
                "terminal_sequence": ["all", "count", "exists", "first"],
                "state_after_terminals": "active",
                "close_idempotent": True,
            },
            "commit_visibility": {
                "before_commit": {
                    "same_transaction_visible": True,
                    "outside_transaction_visible": False,
                },
                "after_commit": {"outside_transaction_visible": True, "state": "committed"},
            },
            "rollback_visibility": {
                "before_rollback": {
                    "same_transaction_visible": True,
                    "outside_transaction_visible": False,
                },
                "after_rollback": {"outside_transaction_visible": False, "state": "rolled_back"},
            },
            "poison": {
                "state": "rollback_only",
                "first_cause": {"category": "provider", "code": "provider_operation_failed"},
                "later_cause": {"category": "resource_limit", "code": "batch_item_limit"},
                "retained_cause": {"category": "provider", "code": "provider_operation_failed"},
                "commit_rejection": {
                    "category": "transaction",
                    "code": "transaction_rollback_only",
                    "provider_commit_calls": 0,
                },
            },
            "post_rollback": {
                "state": "rolled_back",
                "rollback_idempotent": True,
                "commit_rejected": False,
                "mutation_rejected": False,
                "close_state": "committed",
                "close_idempotent": True,
            },
        },
    }
    _publish_sdk_models_python_supplement(generated, detected, observations)

    for value in put_links:
        network_manager.delete(value)
    for value in (committed, ada, dana):
        stored = person_manager.filter(
            identifier=generated.Identifier(value.identifier.value)
        ).first()
        person_manager.delete(stored)


def test_sdk_models_data_model_runtime_live(
    clean_db: Database,
    sdk_models_package: ModuleType,
) -> None:
    sdk_models_data_model_runtime_live(clean_db, sdk_models_package)


def test_sdk_serialization_live(
    clean_db: Database,
    sdk_models_package: ModuleType,
) -> None:
    raw_evidence = os.environ.get("TYPE_BRIDGE_SDK_SERIALIZATION_PYTHON_EVIDENCE")
    if raw_evidence is None:
        pytest.skip("Serialization Python live evidence was not requested")
    generated = sdk_models_package
    _requested_sdk_profile(
        "serialization", _generated_profile(generated), clean_db.detected_server_version()
    )
    clean_db.execute_query(
        SDK_MODELS_PROVIDER_SCHEMA.read_text(encoding="utf-8"),
        transaction_type="schema",
    )
    person_manager = generated.Person.manager(clean_db)
    employment_manager = generated.Employment.manager(clean_db)
    person = generated.Person(
        aliases=[],
        identifier=generated.Identifier("v5-live-person"),
        score=generated.Score(70),
        val_bool=generated.ValBool(True),
        val_constrained=generated.ValConstrained(55),
        val_date=generated.ValDate(date(2026, 8, 3)),
        val_datetime=generated.ValDatetime(datetime(2026, 8, 3, 3, 55)),
        val_datetime_tz=generated.ValDatetimeTz(datetime(2026, 8, 3, 3, 55, tzinfo=UTC)),
        val_decimal=generated.ValDecimal(Decimal("128.45")),
        val_double=generated.ValDouble(8.14),
        val_duration=generated.ValDuration(timedelta(days=6)),
    )
    employment = generated.Employment(employee=person)
    person_manager.insert(person)
    employment_manager.insert(employment)

    direct_session = generated._adapters.blocking(generated.Employment.query(clean_db))
    direct_employment_var = direct_session.exact(generated.Employment)
    direct_person_var = direct_session.exact(generated.Person)
    direct_employment, direct_person = (
        direct_session.select(direct_employment_var, direct_person_var)
        .where(
            direct_employment_var.role(generated.Employment.employee).links(direct_person_var),
            direct_person_var.field(generated.Person.identifier).eq(
                generated.Identifier("v5-live-person")
            ),
        )
        .one()
    )
    direct_person_bytes = direct_person.encode_snapshot()
    direct_employment_bytes = direct_employment.encode_snapshot()

    models = importlib.import_module("..models", generated.__package__)
    hydrated = models.Person.decode_snapshot(direct_person_bytes)
    assert hydrated.iid == direct_person.iid
    assert hydrated.encode_snapshot() == direct_person_bytes
    assert hydrated.model_dump(exclude_none=True) == {
        "aliases": [],
        "identifier": "v5-live-person",
        "score": 70,
        "val_bool": True,
        "val_constrained": 55,
        "val_date": date(2026, 8, 3),
        "val_datetime": datetime(2026, 8, 3, 3, 55),
        "val_datetime_tz": datetime(2026, 8, 3, 3, 55, tzinfo=UTC),
        "val_decimal": Decimal("128.45"),
        "val_double": 8.14,
        "val_duration": timedelta(days=6),
    }
    link = models.Employment.decode_snapshot(direct_employment_bytes)
    assert link.employee.iid == hydrated.iid
    copied = link.model_copy(deep=True)
    assert copied == link and copied.employee is not link.employee
    assert copied.employee.iid is link.employee.iid
    assert link.encode_snapshot() == direct_employment_bytes

    generated_file = generated.__file__
    assert generated_file is not None
    stage = Path(generated_file).resolve().parents[2]
    authority = (stage / "schema-authority-ordered.json").read_bytes()
    remote_port = _free_port()
    server = subprocess.Popen(
        [
            "cargo",
            "run",
            "--quiet",
            "-p",
            "type-bridge-server",
            "--example",
            "staged_smoke_server",
        ],
        cwd=CORE,
        env={
            **os.environ,
            "SMOKE_TYPEDB_ADDRESS": clean_db.address,
            "SMOKE_TYPEDB_USERNAME": clean_db.username or "admin",
            "SMOKE_TYPEDB_PASSWORD": clean_db.password or "password",
            "SMOKE_TYPEDB_HTTP_PORT": str(clean_db.http_port),
            "SMOKE_DATABASE": clean_db.database_name,
            "SMOKE_AUTHORITY_B64": base64.b64encode(authority).decode(),
            "SMOKE_PORT": str(remote_port),
            "SMOKE_ALLOW_STAGED_WRITES": "true",
        },
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    requests: list[bytes] = []
    try:
        _wait_for_port(remote_port, server, timeout=300)
        with urllib_request.urlopen(
            f"http://127.0.0.1:{remote_port}/v3/capabilities", timeout=30
        ) as response:
            advertisement = response.read()

        async def exchange(request: bytes) -> bytes:
            requests.append(request)

            def post() -> bytes:
                http_request = urllib_request.Request(
                    f"http://127.0.0.1:{remote_port}/v3/staged",
                    data=request,
                    headers={"content-type": "application/json"},
                    method="POST",
                )
                with urllib_request.urlopen(http_request, timeout=30) as response:
                    return response.read()

            return await asyncio.to_thread(post)

        remote_session = generated.QuerySession(
            generated.ExchangeConnection(advertisement, exchange),
            resources=_REMOTE_RESOURCES,
        )
        remote_employment_var = remote_session.exact(generated.Employment)
        remote_person_var = remote_session.exact(generated.Person)
        remote_employment, remote_person = asyncio.run(
            remote_session.select(remote_employment_var, remote_person_var)
            .where(
                remote_employment_var.role(generated.Employment.employee).links(remote_person_var),
                remote_person_var.field(generated.Person.identifier).eq(
                    generated.Identifier("v5-live-person")
                ),
            )
            .one()
        )
        remote_session.close()
    finally:
        server.terminate()
        try:
            server.wait(timeout=30)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=30)

    assert len(requests) == 1
    assert remote_person.encode_snapshot() == direct_person_bytes
    assert remote_employment.encode_snapshot() == direct_employment_bytes

    detached = generated.Person.decode_snapshot(direct_person_bytes)
    with pytest.raises(TypeBridgeError) as detached_rejection:
        employment_manager.insert(generated.Employment(employee=detached))
    assert detached_rejection.value.code == "projected_snapshot_detached"
    rebound = person_manager.filter(identifier=generated.Identifier("v5-live-person")).first()
    assert rebound is not None
    employment.employee = rebound
    employment_manager.update(employment)
    assert employment_manager.get_by_iid(employment.iid).iid == employment.iid

    _publish_sdk_report(
        raw_evidence,
        {
            "binding": "python",
            "detached_mutation_code": detached_rejection.value.code,
            "direct_remote_equal": True,
            "entity_snapshot_b64": base64.b64encode(direct_person_bytes).decode(),
            "format": "typebridge.sdk-serialization-live-codec-evidence/v1",
            "rebound_mutation": True,
            "relation_snapshot_b64": base64.b64encode(direct_employment_bytes).decode(),
            "remote_exchange_count": len(requests),
        },
    )
    employment_manager.delete(employment)
    person_manager.delete(person)


def test_generated_step_subtype_default_live(
    clean_db: Database, generated_package: ModuleType
) -> None:
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(), transaction_type="schema")
    clean_db.execute_query(
        'insert $e isa employee, has identifier "E", has party_name "Staff", has rank 1; '
        '$m isa manager, has identifier "M", has party_name "Staff", has rank 2, '
        'has manager_note "Lead";',
        transaction_type="write",
    )
    models = importlib.import_module("generated_package.models")
    employee = models.Employee
    with clean_db.read() as tx:
        inclusive = tx.stage(employee.where(employee.party_name == "Staff"))
        exact = tx.stage(employee.exact())
        lookup = tx.stage(models.Party.get("M"))
        missing = tx.stage(models.Party.get("missing"))

    rows = inclusive.result()
    assert len(rows) == 2 and {type(row) for row in rows} == {employee, models.Manager}
    (direct,) = exact.result()
    assert type(direct) is employee
    manager = lookup.result()
    assert type(manager) is models.Manager
    assert isinstance(manager, employee)
    assert manager.manager_note.value == "Lead"
    assert missing.result() is None
    assert {row.iid for row in rows} == {direct.iid, manager.iid}
    updated = clean_db.write(employee.all().set(rank=employee.rank + 1))
    assert len(updated) == 2
    assert {type(row): row.rank.value for row in clean_db.read(employee.all())} == {
        employee: 2,
        models.Manager: 3,
    }


def test_generated_step_relation_subtype_default_live(
    clean_db: Database, generated_package: ModuleType
) -> None:
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(), transaction_type="schema")
    person = _make_generated_person(generated_package, "member", 42)
    generated_package.Person.manager(clean_db).insert(person)
    clean_db.execute_query(
        'match $p isa person, has identifier "member"; '
        "insert $m isa membership, links (member: $p); "
        "$e isa employment, links (employee: $p); "
        "$event isa event, links (subject: $p); "
        "$container isa container, links (item: $event);",
        transaction_type="write",
    )
    models = importlib.import_module("generated_package.models")
    relation = models.Membership
    with clean_db.read() as tx:
        family = tx.stage(relation.all())
        exact = tx.stage(relation.exact())
        references = tx.stage(models.Container.all())
    (container,) = references.result()
    (event,) = getattr(container, "item")
    assert type(event) is models.EventRef and event.iid is not None
    rows = family.result()
    assert len(rows) == 2 and {type(row) for row in rows} == {relation, models.Employment}
    (membership,) = exact.result()
    assert type(membership) is relation
    for row in rows:
        player = getattr(row, "employee" if type(row) is models.Employment else "member")
        assert type(player) is models.Person and player.identifier.value == "member"


def test_generated_step_bulk_update_uses_target_row_live(
    clean_db: Database, generated_package: ModuleType
) -> None:
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(), transaction_type="schema")
    models = importlib.import_module("generated_package.models")
    counter = models.Counter
    loaded = counter(counter_value=3)
    create = counter.insert(counter_value=loaded.counter_value)
    registry = counter.__tb_registry__
    rows = clean_db.write(create)
    assert isinstance(rows, list) and len(rows) == 1

    clean_db.execute_query("insert $c isa counter, has counter_value 5;", transaction_type="write")
    counters = counter.all()
    update = counters.set(counter_value=counter.counter_value * 2)
    with clean_db.staged_transaction() as transaction:
        updated = _StepProgram(update._step, registry).stage(transaction)
    assert json.loads(updated.outcome_json())["rows"] == 2
    stored = generated_package.Counter.manager(clean_db).all()
    assert sorted(c.counter_value.value for c in stored) == [6, 10]


def test_generated_step_composition_live(clean_db: Database, generated_package: ModuleType) -> None:
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(), transaction_type="schema")
    models = importlib.import_module("generated_package.models")
    for name in ("A", "B"):
        person = _make_generated_person(generated_package, name, 1)
        generated_package.Person.manager(clean_db).insert(person)
    clean_db.execute_query(
        'match $p isa person, has identifier "A"; insert $e isa event, links (subject: $p);',
        transaction_type="write",
    )
    people = models.Person.all()
    events = models.Event.where(models.Event.subject == people)
    page = people.sort(models.Person.identifier.desc()).limit(1)
    projection = models.select(page, models.collect(events))
    with clean_db.staged_transaction("read") as tx:
        selected = projection._program().stage(tx)
        total = people.count()._program().stage(tx)
        window = page.count()._program().stage(tx)
        present = page.exists()._program().stage(tx)
        summary = people.reduce(models.count())._program().stage(tx)
    assert json.loads(selected.outcome_json())["rows"] == 1
    assert json.loads(total.outcome_json()) == {"kind": "count", "value": 2}
    assert json.loads(window.outcome_json()) == {"kind": "count", "value": 1}
    assert json.loads(present.outcome_json()) == {"kind": "exists", "value": True}
    assert len(json.loads(summary.outcome_json())["rows"]) == 1


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_firing_live(
    clean_db: Database,
    generated_package: ModuleType,
    tmp_path: Path,
    transport: str,
) -> None:
    _, schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(schema.read_text(), transaction_type="schema")
    m = importlib.import_module("generated_package.models")
    for name in ("A", "B"):
        person = _temporal_person(generated_package, name, 7)
        generated_package.Person.manager(clean_db).insert(person)
    clean_db.execute_query(
        'match $p isa person, has identifier "A"; insert $e isa event, links (subject: $p); '
        "$r isa container, links (item: $e);",
        transaction_type="write",
    )
    with ExitStack() as stack:
        if transport == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(
                    clean_db, generated_package, tmp_path, tmp_path / "requests.jsonl"
                )
            )
            db = m.connect_proxy(endpoint)
        else:
            db = m.connect(
                m.DirectConnectionPolicy(
                    clean_db.address,
                    clean_db.database_name,
                    http_port=clean_db.http_port,
                    username=clean_db.username,
                    password=clean_db.password,
                )
            )
            stack.callback(db.close)

        people = m.Person.all()
        events = m.Event.where(m.Event.subject == people)
        with db.read() as tx:
            grouped = tx.stage(
                people.group_by(people.score).reduce(m.count(), m.sum_(people.score))
            )
            global_ = tx.stage(people.reduce(m.count(), m.mean(people.score)))
            amounts = tx.stage(
                people.reduce(m.mean(people.val_decimal), m.median(people.val_decimal))
            )
            count = tx.stage(people.count())
            exists = tx.stage(people.exists())
            with pytest.raises(TypeBridgeError) as early:
                count.result()
            assert early.value.code == "staged_not_committed"
        assert type(count.result()) is int and count.result() == 2 and exists.result() is True
        n, average = global_.result()
        assert type(n) is int and n == 2
        assert type(average) is model_values.Double and average.value == 7.0
        assert all(
            type(amount) is model_values.Decimal and amount.value == Decimal("1E-7")
            for amount in amounts.result()
        )
        groups = dict(grouped.result())
        ((key, totals),) = groups.items()
        assert groups[7] == groups[m.Score(7)] == totals
        assert type(key) is m.Score and key.value == 7 and totals[0] == 2
        assert type(totals[1]) is model_values.Integer and totals[1].value == 14
        ((computed, count_tuple),) = db.read(people.group_by(people.score * 2).reduce(m.count()))
        assert computed.value == 14 and count_tuple == (2,)
        pin = m.Person.get("A")
        (person,) = db.read(m.select(pin))
        assert type(person) is m.Person and person.iid is not None
        assert db.read(m.select(m.Person.get("missing"))) is None
        ((iid,),) = db.read(m.select(pin.iid))
        assert type(iid) is type(person.iid) is model_values.Iid is Iid
        assert person.iid == iid and iid == person.iid
        assert iid.value is iid
        assert dict(db.read(people.group_by(people.iid).reduce(m.count())))[person.iid] == (1,)
        scan = m.Person.where(iid == m.Person.iid)
        for match, expected in ((scan, [person]), (scan.where(m.Person.score < 0), [])):
            assert db.read(match) == db.read(m.plan(match)) == expected
            assert db.read(m.plan(m.select(match))) == [(row,) for row in expected]
        assert db.read(m.Person.where(iid != m.Person.iid).count()) == 1
        fields = (
            "identifier",
            "score",
            "val_bool",
            "val_date",
            "val_datetime",
            "val_datetime_tz",
            "val_duration",
            "val_decimal",
            "val_double",
        )
        (values,) = db.read(m.select(*(getattr(pin, name) for name in fields), pin.score * 2))
        for name, value in zip(fields, values[:-1], strict=True):
            loaded = getattr(person, name)
            assert type(value) is type(loaded)
            assert (
                value.canonical == loaded.canonical
                if loaded.canonical is not None
                else value.value == loaded.value
            )
        assert type(values[-1]) is model_values.Integer and values[-1].value == 14
        container = db.read(m.Container.all().one())
        (reference,) = container.item
        assert type(reference) is m.EventRef and reference.iid is not None
        assert db.read(people.sort(m.Person.identifier).first()) == person
        for scope, expected in ((m.collect, []), (m.optional, None)):
            by_name = {
                p.identifier.value: related
                for p, related in db.read(m.select(people, scope(events)))
            }
            assert by_name["B"] == expected
            event = by_name["A"][0] if scope is m.collect else by_name["A"]
            assert type(event) is m.Event and event.subject.identifier.value == "A"

        with db.write() as tx:
            created = tx.stage(m.Counter.insert(counter_value=3))
            scan = tx.stage(m.Counter.all())
        counter = created.result()
        assert type(counter) is m.Counter and counter.iid is not None and not counter.deleted
        assert scan.result() == [counter]
        from_attribute = m.Counter.insert(counter_value=counter.counter_value)
        assert db.write(m.plan(m.Person.get("absent"), from_attribute)) == []
        written = db.write(from_attribute)
        assert isinstance(written, list)
        (duplicate,) = written
        assert type(duplicate) is m.Counter and duplicate.counter_value == counter.counter_value
        with pytest.raises(TypeBridgeError) as nonunique:
            db.write(m.Counter.put(counter_value=3))
        assert nonunique.value.code == "query_model_exactly_one"
        assert {
            row.iid for row in db.write(m.Counter.put(counter_value=counter.counter_value))
        } == {
            counter.iid,
            duplicate.iid,
        }
        with pytest.raises(TypeBridgeError) as refused:
            db.read(m.Counter.all().delete())
        assert refused.value.code == "staged_read_only"
        discarded = None
        with pytest.raises(LookupError):
            with db.write() as tx:
                discarded = tx.stage(m.Counter.all().delete())
                raise LookupError
        assert discarded is not None
        with pytest.raises(TypeBridgeError) as unavailable:
            discarded.result()
        assert unavailable.value.code == "staged_not_committed"
        failed = None
        with pytest.raises(TypeBridgeError):
            with db.write() as tx:
                failed = tx.stage(m.Counter.all().set(counter_value=9).one())
        assert failed is not None
        with pytest.raises(TypeBridgeError) as unavailable:
            failed.result()
        assert unavailable.value.code == "staged_not_committed"
        assert db.read(m.Counter.all().count()) == 2
        removed = db.write(m.Counter.all().delete())
        assert len(removed) == 2 and all(
            row.deleted and row.counter_value.value == 3 for row in removed
        )
        assert db.read(m.Counter.all()) == []
        empty = m.Counter.all()
        assert db.read(empty.reduce(m.count(), m.min_(empty.counter_value))) == (0, None)


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_async_policy_live(
    clean_db: Database, generated_package: ModuleType, tmp_path: Path, transport: str
) -> None:
    _, schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(schema.read_text(), transaction_type="schema")
    m = importlib.import_module("generated_package.models")
    counts = m.Counter.all()
    with ExitStack() as stack:
        if transport == "direct":
            policy = m.DirectConnectionPolicy(
                clean_db.address,
                clean_db.database_name,
                http_port=clean_db.http_port,
                username=clean_db.username,
                password=clean_db.password,
            )
            sync = m.connect(policy)
            stack.callback(sync.close)
            connect = functools.partial(m.connect_async, policy)
        else:
            endpoint = stack.enter_context(
                _generated_proxy_server(
                    clean_db, generated_package, tmp_path, tmp_path / "requests.jsonl"
                )
            )
            sync = m.connect_proxy(endpoint)
            connect = functools.partial(m.connect_proxy_async, endpoint)

        async def check() -> None:
            db = await connect()
            try:
                first = await db.write(m.Counter.insert(counter_value=1))
                async with db.write() as tx:
                    second = tx.stage(m.Counter.insert(counter_value=2))
                    both = tx.stage(counts.count())
                    with pytest.raises(TypeBridgeError) as unavailable:
                        second.result()
                    assert unavailable.value.code == "staged_not_committed"
                assert both.result() == 2
                assert await db.read(counts.sort(m.Counter.counter_value)) == [
                    first,
                    second.result(),
                ]
                assert sync.read(counts.sort(m.Counter.counter_value)) == [first, second.result()]

                # A looser item request cannot widen the parent. A separately
                # tightened statement budget also applies to scalar-only blocks.
                parent = db.with_limits(QueryExecutionResourceLimits(items=1))
                child = parent.with_limits(QueryExecutionResourceLimits(items=100, statements=1))
                with pytest.raises(TypeBridgeError) as refused:
                    await child.read(m.select(counts.counter_value))
                assert refused.value.code == "processed_item_limit"
                with pytest.raises(TypeBridgeError) as refused:
                    async with child.read() as tx:
                        tx.stage(counts.count())
                        tx.stage(counts.count())
                assert refused.value.code == "statement_count_limit"
                # A deadline begins when the block opens. A child cannot
                # disable that deadline by requesting an unbounded timeout.
                timed = db.with_limits(
                    QueryExecutionResourceLimits(timeout_milliseconds=150)
                ).with_limits(QueryExecutionResourceLimits(timeout_milliseconds=0))
                with pytest.raises(TypeBridgeError) as expired:
                    async with timed.write() as tx:
                        tx.stage(m.Counter.insert(counter_value=9))
                        await asyncio.sleep(0.2)
                assert expired.value.code == "transaction_deadline_exceeded"
                sibling = db.with_limits(QueryExecutionResourceLimits(statements=1))
                assert await sibling.read(counts.count()) == 2

                # Both the inherited and the local cancellation can veto an
                # already-staged write, without cancelling the other token.
                for cancel_parent in (True, False):
                    inherited, local = QueryCancellation(), QueryCancellation()
                    view = db.with_cancellation(inherited).with_cancellation(local)
                    pending = None
                    with pytest.raises(TypeBridgeError) as cancelled:
                        async with view.write() as tx:
                            pending = tx.stage(m.Counter.insert(counter_value=3))
                            (inherited if cancel_parent else local).cancel()
                    assert cancelled.value.code == "provider_cancelled"
                    assert pending is not None
                    with pytest.raises(TypeBridgeError) as failed:
                        pending.result()
                    assert failed.value.code == "staged_not_committed"
                    assert inherited.is_cancelled != local.is_cancelled
                    with pytest.raises(TypeBridgeError) as early:
                        await view.read(counts)
                    assert early.value.code == "provider_cancelled"

                with pytest.raises(TypeBridgeError) as refused:
                    await parent.write(counts.set(counter_value=4))
                assert refused.value.code == "processed_item_limit"
                with pytest.raises(LookupError):
                    async with db.write() as tx:
                        tx.stage(m.Counter.insert(counter_value=5))
                        raise LookupError

                # Commit makes a pending result independent of subsequent
                # cancellation and of its opening view's lifetime.
                token = QueryCancellation()
                view = db.with_cancellation(token)
                async with view.read() as tx:
                    resolved = tx.stage(counts.sort(m.Counter.counter_value))
                token.cancel()
                await view.close()
                assert resolved.result() == [first, second.result()]
                assert await db.read(counts.count()) == 2
                with pytest.raises(TypeBridgeError) as sync_refused:
                    sync.with_limits(QueryExecutionResourceLimits(bytes=1)).read(counts)
                assert sync_refused.value.code == "response_byte_limit"
                with pytest.raises(TypeBridgeError) as sync_cancelled:
                    sync.with_cancellation(token).write(m.Counter.insert(counter_value=6))
                assert sync_cancelled.value.code == "provider_cancelled"
                assert sync.read(counts.count()) == 2
            finally:
                await db.close()
            with pytest.raises(TypeBridgeError) as closed:
                await db.read(counts)
            assert closed.value.code == "query_resource_closed"

        asyncio.run(check())


@contextmanager
def _step_package(stage: Path, schema: str, package: str) -> Iterator[ModuleType]:
    subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "-p",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(ACCEPTANCE_DIRECTORY / schema),
            str(stage / package),
        ],
        check=True,
    )
    with pytest.MonkeyPatch.context() as patch:
        patch.syspath_prepend(str(stage))
        patch.syspath_prepend(str(ACCEPTANCE_DIRECTORY))
        try:
            yield importlib.import_module(package)
        finally:
            for name in tuple(sys.modules):
                if name == package or name.startswith(f"{package}."):
                    del sys.modules[name]


@pytest.fixture(scope="module")
def step_shop(tmp_path_factory: pytest.TempPathFactory) -> Iterator[ModuleType]:
    with _step_package(
        tmp_path_factory.mktemp("step-shop"), "schema-python-step-shop.yaml", "shop"
    ):
        try:
            yield importlib.import_module("step_purchase")
        finally:
            sys.modules.pop("step_purchase", None)


@pytest.fixture(scope="module")
def inheritance_models(tmp_path_factory: pytest.TempPathFactory) -> Iterator[ModuleType]:
    with _step_package(
        tmp_path_factory.mktemp("step-inheritance"), "schema-python-step-inheritance.yaml", "rv"
    ) as models:
        yield models


def test_generated_step_loaded_equality_live(
    clean_db: Database, inheritance_models: ModuleType
) -> None:
    m = inheritance_models
    clean_db.execute_query(
        (ACCEPTANCE_DIRECTORY / "schema-python-step-inheritance.tql").read_text(),
        transaction_type="schema",
    )
    clean_db.write(m.Person.insert(code="P", n=3, big=3))
    person = m.Person.get("P")
    equal = clean_db.read(person)
    assert equal.n >= equal.big
    assert equal.n == equal.big
    assert not (equal.n != equal.big)
    assert clean_db.read(m.Person.where(m.Person.n == m.Person.big)) == [equal]

    clean_db.write(person.set(big=4))
    (different,) = clean_db.read(m.Person.where(m.Person.n != m.Person.big))
    assert different.n != different.big
    assert not (different.n == different.big)
    assert different.iid == equal.iid and different != equal


@pytest.fixture(params=["direct", "proxy"])
def inheritance_connection(
    clean_db: Database,
    inheritance_models: ModuleType,
    tmp_path: Path,
    request: pytest.FixtureRequest,
) -> Iterator[StepConnection]:
    m = inheritance_models
    clean_db.execute_query(
        (ACCEPTANCE_DIRECTORY / "schema-python-step-inheritance.tql").read_text(),
        transaction_type="schema",
    )
    with ExitStack() as stack:
        db: StepConnection = clean_db
        if request.param == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)
        yield db


def test_generated_step_optional_owner_field_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    for code in ("A", "B"):
        db.write(m.Employee.insert(code=code))
    db.write(m.SpecialDeal.insert(seller=m.Employee.get("B"), n=7))

    sellers = m.Employee.all().sort(m.Employee.code)
    sales = m.SpecialDeal.where(m.SpecialDeal.seller == sellers)
    unmatched, matched = db.read(m.select(sellers, m.optional(sales), sales.n, sellers.iid))
    seller, sale, n, iid = unmatched
    assert seller.code == m.Code("A") and sale is None and n is None
    assert type(iid) is Iid and iid == seller.iid
    seller, sale, n, iid = matched
    assert seller.code == m.Code("B") and type(sale) is m.SpecialDeal
    assert type(iid) is Iid and iid == seller.iid
    assert type(n) is m.N and n.value == 7


def test_generated_step_bulk_writes_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    a = m.Company(cid="A", name="alpha")
    b = m.Company(cid="B")
    c = m.Company(cid="C", name="charlie")
    with db.write() as tx:
        empty = tx.stage(m.Company.insert([]))
        inserted = tx.stage(m.Company.insert([c, b, a]))
    assert empty.result() == []
    rows = inserted.result()
    assert [row.cid.value for row in rows] == ["C", "B", "A"]
    assert [row.name.value if row.name is not None else None for row in rows] == [
        "charlie",
        None,
        "alpha",
    ]
    assert all(type(row) is m.Company and row.iid is not None for row in rows)
    assert all(row.iid is None for row in (a, b, c))

    # Equal put inputs share an IID and still occupy their original positions.
    put = m.Company.put([b, a, b, c])
    for _ in range(2):
        assert db.write(put) == [rows[1], rows[2], rows[1], rows[0]]
    assert db.write(m.Company.put([])) == []
    assert db.read(m.Company.all().count()) == 3

    with pytest.raises(TypeBridgeError):
        with db.write() as tx:
            tx.stage(m.Company.insert([m.Company(cid="before")]))
            tx.stage(m.Company.insert([m.Company(cid="pending"), a]))
    assert db.read(m.Company.get("before")) is None
    assert db.read(m.Company.get("pending")) is None
    assert db.read(m.Company.get("A")) == rows[2]


def test_generated_step_bulk_put_zones_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    east = m.Meeting(zoned="2026-01-01T09:00:00+09:00")
    utc = m.Meeting(zoned="2026-01-01T00:00:00Z")
    rows = db.write(m.Meeting.put([east, utc, east]))
    assert [row.zoned.canonical for row in rows] == [
        east.zoned.canonical,
        utc.zoned.canonical,
        east.zoned.canonical,
    ]
    assert rows[0].iid == rows[2].iid and rows[0].iid != rows[1].iid
    assert db.read(m.Meeting.all().count()) == 2


def test_generated_step_zoned_key_lookup_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    for model in (m.Meeting, m.Webinar):
        assert not hasattr(model, "get")
    webinar = db.write(m.Webinar.insert(zoned="2026-01-01T00:00:00Z"))
    assert db.read(m.Meeting.where(m.Meeting.zoned == webinar.zoned)) == [webinar]
    assert db.read(m.Webinar.where(m.Webinar.zoned == "2026-02-01T00:00:00Z")) == []


def test_generated_step_thing_function_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    employee = db.write(m.Employee.insert(code="E"))
    seller = m.Employee.get("E")
    db.write(m.SpecialDeal.insert(seller=seller, n=7))
    db.write(m.SpecialDeal.insert(seller=seller, n=11))
    sales = (
        m.SpecialDeal.where(m.SpecialDeal.seller == seller).sort(m.SpecialDeal.n.desc()).limit(1)
    )
    total = m.functions.seller_total(sales, seller, 2)
    assert isinstance(total, model_values.Many)
    ((amount,),) = db.read(m.select(total))
    assert type(amount) is model_values.Integer and amount.value == 13
    with pytest.raises(TypeError, match="Person binding"):
        m.functions.seller_total(sales, employee, 2)


def test_generated_step_iid_lookup_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    employee = db.write(m.Employee.insert(code="E"))
    seller = m.Employee.get("E")
    assert db.read(seller) == employee
    (deal,) = db.write(m.Deal.insert(seller=seller))
    people = m.Person.where(m.Person.iid == employee.iid)
    assert db.read(people) == [employee] and type(db.read(people.first())) is m.Employee
    assert db.read(m.Deal.where(m.Deal.iid == deal.iid).first()) == deal
    assert db.read(m.Person.where(m.Person.iid == deal.iid).first()) is None


def test_generated_step_clear_optional_fields_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    created = db.write(m.Employee.insert(code="E", name="before", n=3, nick="keep"))
    other = db.write(m.Employee.insert(code="F", name="unaffected"))
    employee = m.Employee.get("E")
    (updated,) = db.write(employee.set(name=None, big=employee.n, n=None))
    assert updated == db.read(employee) and updated.iid == created.iid
    assert updated.name is None and updated.n is None
    assert updated.big.value == 3 and updated.nick.value == "keep"
    assert db.write(employee.set(name=None)) == [updated]
    assert db.read(m.Employee.get("F")) == other


@pytest.mark.xfail(
    reason="core, 12.2d fix round 2, section 14 point 4",
    strict=True,
    raises=pytest.RaisesExc(pytest.fail.Exception, match=r"^DID NOT RAISE .*TypeBridgeError"),
)
def test_step_mixed_set_and_clear_requires_present_operand_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    without_n = db.write(m.Employee.insert(code="E", name="keep"))
    with_n = db.write(m.Person.insert(code="P", name="clear", n=3))
    with pytest.raises(TypeBridgeError) as refused:
        db.write(m.Person.all().set(name=None, n=m.Person.n + 1))
    assert refused.value.code == "query_plan_step_write_multiplies"
    assert db.read(m.Person.get("P")) == with_n
    assert db.read(m.Employee.get("E")) == without_n


def test_generated_step_inherited_writes_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    with db.write() as tx:
        inserted = tx.stage(m.Employee.insert(code="E", name="before", nick="own"))
        put = tx.stage(m.Employee.put(code="E", name="before", nick="own"))
    created = inserted.result()
    assert put.result() == created
    assert type(created) is m.Employee and created.iid is not None
    assert (created.code.value, created.name.value, created.nick.value) == (
        "E",
        "before",
        "own",
    )
    assert db.write(m.Employee.put(code=created.code, name="before", nick="own")) == [created]
    employee = m.Employee.get("E")
    (updated,) = db.write(employee.set(name="after"))
    assert type(updated) is m.Employee and updated.iid == created.iid
    loaded = db.read(employee)
    assert loaded == updated
    assert (loaded.code.value, loaded.name.value, loaded.nick.value) == ("E", "after", "own")


@pytest.mark.parametrize(
    "inheritance_connection",
    [
        "direct",
        pytest.param(
            "proxy",
            marks=pytest.mark.xfail(
                reason="core, 12.2d item 17",
                strict=True,
                raises=pytest.RaisesExc(AssertionError, match=r"\('commit_outcome_unknown', 6\)"),
            ),
        ),
    ],
    indirect=True,
)
def test_step_bulk_limit_rolls_back_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    rows = [m.Product(code=str(i), n=i if i % 2 else None) for i in range(6)]
    insert = m.Product.insert(rows)
    assert [step["plan"]["given"]["row_count"] for step in insert.explain().steps] == [3, 3]
    with pytest.raises(TypeBridgeError) as caught:
        db.with_limits(QueryExecutionResourceLimits(items=3)).write(insert)
    outcome = caught.value.code, db.read(m.Product.all().count())
    assert outcome == ("processed_item_limit", 0), outcome


@pytest.mark.parametrize(
    "model,subtype,fields",
    [
        ("Person", "Employee", {"code": "E"}),
        ("Meeting", "Webinar", {"zoned": "2026-01-01T00:00:00Z"}),
    ],
    ids=["key", "zoned-key"],
)
@pytest.mark.xfail(
    reason="core, 12.2d item 14",
    strict=True,
    raises=pytest.RaisesExc(pytest.fail.Exception, match="parent put refused the stored subtype"),
)
def test_step_keyed_put_returns_subtype_live(
    inheritance_models: ModuleType,
    inheritance_connection: StepConnection,
    model: str,
    subtype: str,
    fields: dict[str, str],
) -> None:
    db = inheritance_connection
    parent, child = getattr(inheritance_models, model), getattr(inheritance_models, subtype)
    stored = db.write(child.insert(**fields))
    try:
        result = db.write(parent.put(**fields))
    except TypeBridgeError as error:
        if error.code != "provider_operation_failed":
            raise
        assert db.read(parent.all()) == [stored]
        pytest.fail(f"parent put refused the stored subtype with {error.code}")
    row = result
    assert type(row) is child and row.iid == stored.iid
    assert db.read(parent.all()) == [stored]


@pytest.mark.xfail(
    reason="core, 12.2d item 14",
    strict=True,
    raises=pytest.RaisesExc(pytest.fail.Exception, match="parent put inserted a second Deal"),
)
def test_step_keyless_put_returns_subtype_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    db.write(m.Person.insert(code="S"))
    seller = m.Person.get("S")
    (stored,) = db.write(m.SpecialDeal.insert(seller=seller, n=4))
    (result,) = db.write(m.Deal.put(seller=seller, n=4))
    rows = db.read(m.Deal.all())
    if type(result) is m.Deal and result.iid != stored.iid:
        assert len(rows) == 2 and {row.iid for row in rows} == {stored.iid, result.iid}
        pytest.fail("parent put inserted a second Deal")
    assert type(result) is m.SpecialDeal and result.iid == stored.iid
    assert rows == [stored]


@pytest.mark.xfail(
    reason="core, 12.2d item 18",
    strict=True,
    raises=pytest.RaisesExc(
        AssertionError, match="optional select diagnostic: query_plan_unordered_truncation"
    ),
)
def test_step_optional_select_requires_an_owner_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    stored = db.write(m.Employee.insert(code="E"))
    owner = m.Employee.get("E")
    related = m.SpecialDeal.where(m.SpecialDeal.seller == owner)
    assert db.read(m.select(owner, m.optional(related))) == [(stored, None)]
    with pytest.raises(TypeBridgeError) as caught:
        m.select(m.optional(m.Deal.all())).explain()
    message = str(caught.value).lower()
    assert "optional" in message and ("required" in message or "non-optional" in message), (
        f"optional select diagnostic: {caught.value}"
    )


@pytest.fixture(scope="module")
def callback_models(tmp_path_factory: pytest.TempPathFactory) -> Iterator[ModuleType]:
    ws = tmp_path_factory.mktemp("step-callback")
    source = CORE / "crates/cli/tests/migration_user_steps_live"
    (ws / "schema").mkdir()
    (ws / "migrations").mkdir()
    (ws / "schema/schema.yaml").write_text(
        "format: typebridge.schema-set/v1\nsources: [person.yaml]\n"
    )
    (ws / "schema/person.yaml").write_bytes((source / "person.yaml").read_bytes())
    (ws / "migrations/gender.data.yaml").write_bytes((source / "gender.data.yaml").read_bytes())
    (ws / "typebridge.yaml").write_text(
        "format: typebridge.workspace/v1\nschema:\n  root: schema/schema.yaml\n"
        "  ownership: exclusive\n  managed-scope: user-steps\ncompatibility:\n"
        "  semantic-profile: typedb-3.13.6/v1\nmigrations:\n  app-label: users\n"
        "bindings:\n  python: {output: step_callback_models}\n"
    )
    manifest = str(CORE / "crates/cli/Cargo.toml")
    cli = ["cargo", "run", "--quiet", "--locked", "--manifest-path", manifest, "--"]
    for args in (
        ["migration", "make", "--name", "initial"],
        ["migration", "make", "--name", "gender", "--data-step", "gender.data.yaml"],
        ["schema", "generate"],
    ):
        subprocess.run([*cli, *args], cwd=ws, check=True)
    with pytest.MonkeyPatch.context() as patch:
        patch.syspath_prepend(str(ws))
        yield importlib.import_module("step_callback_models")
    for name in tuple(sys.modules):
        if name == "step_callback_models" or name.startswith("step_callback_models."):
            del sys.modules[name]


@pytest.fixture(params=["direct", "proxy"])
def callback_connection(
    callback_models: ModuleType,
    clean_db: Database,
    tmp_path: Path,
    request: pytest.FixtureRequest,
) -> Iterator[tuple[Database, StepConnection]]:
    # Migrations borrow a local transaction. Observe its effects through each transport.
    m = callback_models
    name = clean_db.database_name + "_migration"
    direct = m.connect(
        m.DirectConnectionPolicy(
            endpoint=clean_db.address,
            database=name,
            username=clean_db.username,
            password=clean_db.password,
            http_port=clean_db.http_port,
        )
    )
    databases = clean_db.driver.databases
    assert core_database_for(direct).inspect_database_pair() == "absent"
    try:
        direct.create_database()
        if request.param == "direct":
            yield direct, direct
        else:
            with _generated_proxy_server(
                direct, m, tmp_path, tmp_path / "requests.jsonl"
            ) as endpoint:
                yield direct, m.connect_proxy(endpoint)
    finally:
        direct.close()
        for owned in (name + "__tb_journal", name):
            if databases.contains(owned):
                databases.get(owned).delete()


@pytest.fixture
def apply_callback(
    callback_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
) -> Callable[[Callable[[MigrationTransaction], None]], None]:
    m = callback_models
    direct, client = callback_connection
    catalog = m.open_migration_catalog()
    native = core_database_for(direct)
    initial, data = (catalog.entry(i).id for i in range(2))
    preview = catalog.preview_apply([], [initial])
    assert (
        preview.authorize(preview.approval_builder().finish()).execute(native, "initial").status
        == "applied"
    )
    for ssn in ("A", "B"):
        client.write(m.Person.insert(ssn=ssn))

    def apply(callback: Callable[[MigrationTransaction], None]) -> None:
        catalog.register("derive-gender", callback, lambda tx: None)
        preview = catalog.preview_apply([initial], [data])
        approvals = preview.approval_builder()
        approvals.approve(0)
        preview.authorize(approvals.finish()).execute(native, "callback")

    return apply


@pytest.mark.xfail(
    reason="core, 12.2d item 10",
    strict=True,
    raises=pytest.RaisesExc(
        AssertionError, match="callback diagnostic: migration_typedb_provider_error"
    ),
)
def test_step_callback_reports_rollback_only_live(
    callback_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
    apply_callback: Callable[[Callable[[MigrationTransaction], None]], None],
) -> None:
    person = callback_models.Person
    observed = []

    def swallow(tx: MigrationTransaction) -> None:
        with pytest.raises(TypeBridgeError) as proof:
            tx.execute(person.all().set(gender="updated").one())
        observed.append(proof.value.code)

    with pytest.raises(TypeBridgeError) as caught:
        apply_callback(swallow)
    assert observed == ["query_model_exactly_one"]
    _, client = callback_connection
    assert [(p.ssn.value, p.gender) for p in client.read(person.all().sort(person.ssn))] == [
        ("A", None),
        ("B", None),
    ]
    detail = str(caught.value).lower().replace("_", "-").replace(" ", "-")
    assert "rollback-only" in detail, f"callback diagnostic: {caught.value}"


@pytest.mark.xfail(
    reason="core, 12.2d item 10",
    strict=True,
    raises=pytest.RaisesExc(
        AssertionError, match="(?m)^step after raw failure reported stale_schema$"
    ),
)
def test_step_callback_reports_failed_raw_transaction_live(
    callback_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
    apply_callback: Callable[[Callable[[MigrationTransaction], None]], None],
) -> None:
    direct, client = callback_connection
    invalid = "insert $p isa no-such-type;"
    count = callback_models.Person.all().count()
    assert client.read(count) == 2
    with pytest.raises(RawQueryError) as refused:
        with direct.raw_transaction("write", commit_on_exit=False) as tx:
            with pytest.raises(RawQueryError) as raw:
                tx.execute_query(invalid)
            assert raw.value.code == "provider_operation_failed"
            tx.execute_query("match $p isa person; reduce $n = count;")
    assert refused.value.code == "raw_transaction_failed"
    observed = None

    def execute_after_failure(tx: MigrationTransaction) -> None:
        nonlocal observed
        with pytest.raises(RawQueryError) as raw:
            tx.execute_query(invalid)
        assert raw.value.code == "provider_operation_failed"
        with pytest.raises(TypeBridgeError) as step:
            tx.execute(count)
        observed = step.value.code

    with pytest.raises(TypeBridgeError):
        apply_callback(execute_after_failure)
    assert observed == refused.value.code, f"step after raw failure reported {observed}"


@pytest.mark.parametrize("operation", ["read", "write"])
@pytest.mark.xfail(
    reason="core, 12.2d item 10",
    strict=True,
    raises=pytest.RaisesExc(AssertionError, match="foreign callback plan reported stale_schema"),
)
def test_step_callback_reports_foreign_package_live(
    inheritance_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
    apply_callback: Callable[[Callable[[MigrationTransaction], None]], None],
    operation: str,
) -> None:
    foreign = inheritance_models.Product
    query = foreign.all() if operation == "read" else foreign.insert(code="foreign")
    _, client = callback_connection
    with pytest.raises(TypeBridgeError) as connection_error:
        getattr(client, operation)(query)
    assert connection_error.value.code == "generated_token_package_mismatch"
    observed = []

    def execute_foreign(tx: MigrationTransaction) -> None:
        try:
            tx.execute(query)
        except TypeBridgeError as error:
            observed.append(error.code)
            raise

    with pytest.raises(TypeBridgeError):
        apply_callback(execute_foreign)
    assert len(observed) == 1
    assert observed[0] == connection_error.value.code, (
        f"foreign callback plan reported {observed[0]}"
    )


@pytest.mark.xfail(
    reason="core, 12.2d item 5",
    strict=True,
    raises=pytest.RaisesExc(
        TypeBridgeError, check=lambda e: e.code == "plan_returning_models_shape"
    ),
)
def test_generated_step_abstract_parent_set_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    employee = db.write(m.Employee.insert(code="E", name="before"))
    (updated,) = db.write(m.Party.where(m.Party.name == "before").set(name="after"))
    assert type(updated) is m.Employee and updated.iid == employee.iid
    assert updated.name.value == "after" and db.read(m.Employee.get("E")) == updated


@pytest.mark.xfail(
    reason="core, 12.2d item 1",
    strict=True,
    raises=pytest.RaisesExc(pytest.fail.Exception, match="multi-valued sort repeated its owner"),
)
def test_generated_step_multi_valued_sort_refused_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    db.write(m.Person.insert(code="P", tag=["a", "b"]))
    people = m.Person.all()
    try:
        ordered = people.sort(people.tag)
        ordered.explain()
    except TypeBridgeError:
        return
    assert [p.code.value for p in db.read(ordered)] == ["P", "P"]
    pytest.fail("multi-valued sort repeated its owner")


@pytest.mark.xfail(reason="core, 12.2d item 2", strict=True, raises=AssertionError)
def test_generated_step_optional_sort_preserves_rows_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    for code, fields in (("A", {"n": 3}), ("B", {}), ("C", {"n": 1})):
        db.write(m.Person.insert(code=code, **fields))
    ordered = db.read(m.Person.all().sort(m.Person.n))
    assert {p.code.value for p in ordered} == {"A", "B", "C"}


@pytest.mark.xfail(
    reason="core, 12.2d item 12",
    strict=True,
    raises=pytest.RaisesExc(AssertionError, match="(?m)^count alongside sum: 1$"),
)
def test_step_count_includes_products_missing_sum_input_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    db.write(m.Product.insert(code="A", n=1))
    db.write(m.Product.insert(code="B"))
    products = m.Product.all()
    assert db.read(products.count()) == 2
    count, total = db.read(products.reduce(m.count(), m.sum_(m.Product.n)))
    assert type(total) is model_values.Integer and total.value == 1
    assert count == 2, f"count alongside sum: {count}"


@pytest.mark.parametrize("grouped", [False, True], ids=["reduce", "group_by"])
@pytest.mark.xfail(
    reason="core, 12.2d item 3",
    strict=True,
    raises=pytest.RaisesExc(TypeBridgeError, check=lambda e: e.code == "query_plan_stage_order"),
)
def test_generated_step_window_before_aggregate_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection, grouped: bool
) -> None:
    m, db = inheritance_models, inheritance_connection
    for code in ("A", "B", "C"):
        db.write(m.Person.insert(code=code, n=1))
    page = m.Person.all().sort(m.Person.code).limit(2)
    if grouped:
        assert db.read(page.group_by(page.n).reduce(m.count())) == [(m.N(1), (2,))]
    else:
        assert db.read(page.reduce(m.count())) == (2,)


@pytest.mark.parametrize(
    "negated",
    [
        pytest.param(
            False,
            marks=pytest.mark.xfail(
                reason="core, 12.2d item 6",
                strict=True,
                raises=pytest.RaisesExc(
                    TypeBridgeError, check=lambda e: e.code == "query_plan_fetch_untyped_thing"
                ),
            ),
        ),
        True,
    ],
    ids=["is", "not-is"],
)
def test_generated_step_type_filtered_models_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection, negated: bool
) -> None:
    m, db = inheritance_models, inheritance_connection
    person = db.write(m.Person.insert(code="P"))
    employee = db.write(m.Employee.insert(code="E"))
    family = m.Person.all()
    condition = family.is_(m.Employee)
    assert db.read(family.where(~condition if negated else condition)) == [
        person if negated else employee
    ]


@pytest.mark.parametrize(
    "inheritance_connection",
    [
        "direct",
        pytest.param(
            "proxy",
            marks=pytest.mark.xfail(
                reason="core, 12.2d item 4",
                strict=True,
                raises=pytest.RaisesExc(
                    TypeBridgeError, check=lambda e: e.code == "commit_outcome_unknown"
                ),
            ),
        ),
    ],
    indirect=True,
)
def test_generated_step_read_one_cardinality_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    for code in ("A", "B"):
        db.write(m.Person.insert(code=code))
    try:
        db.read(m.Person.all().one())
    except TypeBridgeError as error:
        if error.code == "query_model_exactly_one":
            return
        raise
    pytest.fail("one() accepted two rows")


def test_generated_step_many_field_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    db.write(m.Employee.insert(code="P", tag=["red", "blue"]))
    one = m.Person.get("P")
    for operand in (m.Person.tag, one.tag, m.Person.all().tag):
        assert type(operand) is model_values.Many
    (person,) = db.read(m.Person.where(m.Person.tag == "red"))
    assert type(person.tag) is list and all(type(tag) is m.Tag for tag in person.tag)
    assert sorted(tag.value for tag in person.tag) == ["blue", "red"]
    assert sorted(tag.value for (tag,) in db.read(m.select(one.tag))) == ["blue", "red"]


def test_generated_step_date_group_keys_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    db.write(m.Person.insert(code="P", day="2024-01-01"))
    people = m.Person.where(m.Person.day == "2024-01-01")
    groups = dict(db.read(people.group_by(people.day).reduce(m.count())))
    assert type(next(iter(groups))) is m.Day
    assert groups[m.Day("2024-01-01")] == groups[date(2024, 1, 1)] == (1,)


def test_generated_step_temporal_function_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    db.write(m.Person.insert(code="P"))
    person = m.Person.get("P")
    for span in ("PT3S", "P1M"):
        ((_, result),) = db.read(m.select(person.code, m.functions.echo_span(span)))
        assert type(result) is model_values.Duration and result.canonical == span
        if span == "PT3S":
            assert result.value == timedelta(seconds=3)
        else:
            with pytest.raises(ValueError, match="canonical"):
                _ = result.value


@pytest.fixture(params=["direct", "proxy"])
def shop_connections(
    clean_db: Database, step_shop: ModuleType, tmp_path: Path, request: pytest.FixtureRequest
) -> Iterator[tuple[ModuleType, StepConnection, Callable[[], Awaitable[AsyncStepConnection]]]]:
    # Each item may be sold once. A second purchase can match both guards
    # and still fail at commit, after the stock and balance updates ran.
    clean_db.execute_query(
        """define
        attribute account-id, value string; attribute balance, value integer;
        attribute sku, value string; attribute price, value integer; attribute stock, value integer;
        attribute order-id, value string; attribute quantity, value integer;
        entity account, owns account-id @key, owns balance @card(0..1), plays order-line:buyer;
        entity item, owns sku @key, owns price @card(0..1), owns stock @card(0..1),
            plays order-line:item @card(0..1);
        relation order-line, relates buyer, relates item,
            owns order-id @card(0..1), owns quantity @card(0..1);""",
        transaction_type="schema",
    )
    m = importlib.import_module("shop")
    with ExitStack() as stack:
        if request.param == "direct":
            policy = m.DirectConnectionPolicy(
                clean_db.address,
                clean_db.database_name,
                http_port=clean_db.http_port,
                username=clean_db.username,
                password=clean_db.password,
            )
            db = m.connect(policy)
            stack.callback(db.close)
            open_async = functools.partial(m.connect_async, policy)
        else:
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)
            open_async = functools.partial(m.connect_proxy_async, endpoint)
        yield m, db, open_async


@pytest.mark.parametrize("asynchronous", [False, True], ids=["sync", "async"])
def test_generated_step_purchase_live(
    step_shop: ModuleType,
    shop_connections: tuple[
        ModuleType, StepConnection, Callable[[], Awaitable[AsyncStepConnection]]
    ],
    asynchronous: bool,
) -> None:
    m, db, open_async = shop_connections
    db.write(m.Item.insert(sku="I1", price=3, stock=0))
    db.write(m.Account.insert(account_id="A1", balance=9))
    item, buyer = m.Item.get("I1"), m.Account.get("A1")

    def state() -> tuple[int, int, int]:
        return (
            db.read(item).stock.value,
            db.read(buyer).balance.value,
            db.read(m.OrderLine.all().count()),
        )

    async def check() -> None:
        adb = await open_async() if asynchronous else None

        async def buy() -> Any:
            return step_shop.buy(db) if adb is None else await step_shop.buy_async(adb)

        try:
            assert await buy() is None
            assert state() == (0, 9, 0)
            db.write(item.set(stock=2))
            db.write(buyer.set(balance=2))
            assert await buy() is None
            assert state() == (2, 2, 0)
            db.write(buyer.set(balance=9))
            line = await buy()
            assert type(line) is m.OrderLine and line.iid is not None
            assert (line.order_id.value, line.quantity.value) == ("O1", 1)
            assert (line.buyer.account_id.value, line.item.sku.value) == ("A1", "I1")
            assert state() == (1, 6, 1)
            with pytest.raises(TypeBridgeError) as refused:
                await buy()
            assert refused.value.code == "commit_definitely_aborted"
            assert (
                refused.value.failure is not None and refused.value.failure.reason == "cardinality"
            )
            assert state() == (1, 6, 1)
        finally:
            if adb is not None:
                await adb.close()

    asyncio.run(check())


def test_generated_step_joined_sort_live(
    shop_connections: tuple[
        ModuleType, StepConnection, Callable[[], Awaitable[AsyncStepConnection]]
    ],
) -> None:
    m, db, _ = shop_connections
    db.write(m.Account.insert(account_id="A"))
    for sku, order, stock in [("Z", "O1", 1), ("B", "O2", 3), ("M", "O3", 2)]:
        db.write(m.Item.insert(sku=sku, stock=stock))
        db.write(m.OrderLine.insert(order_id=order, buyer=m.Account.get("A"), item=m.Item.get(sku)))
    items = m.Item.where(m.Item.stock > 0)
    lines = m.OrderLine.where(m.OrderLine.item == items)
    assert [line.order_id.value for line in db.read(lines.sort(items.sku))] == ["O2", "O3", "O1"]
    assert [item.stock.value for item in db.read(items.sort(items.stock.desc()))] == [3, 2, 1]


def test_generated_step_collect_live(
    shop_connections: tuple[
        ModuleType, StepConnection, Callable[[], Awaitable[AsyncStepConnection]]
    ],
) -> None:
    m, db, open_async = shop_connections
    for name in ("C", "A", "B"):
        db.write(m.Account.insert(account_id=name))
    expected: dict[str, list[str]] = {"A": [], "B": [], "C": []}
    for order, customer in (("C3", "C"), ("B1", "B"), ("C1", "C"), ("C2", "C")):
        db.write(m.Item.insert(sku=order))
        (line,) = db.write(
            m.OrderLine.insert(
                order_id=order, buyer=m.Account.get(customer), item=m.Item.get(order)
            )
        )
        expected[customer].append(str(line.iid))
    parents = m.Account.all().sort(m.Account.account_id)
    page = parents.offset(1).limit(2)

    def columns(root: Any) -> Any:
        lines = m.OrderLine.where(m.OrderLine.buyer == root)
        others = m.OrderLine.where(m.OrderLine.buyer == root, m.OrderLine.order_id != "C1")
        # Two independent many columns repeat a member across join rows.
        return m.select(root, m.collect(lines), m.collect(others))

    all_rows, page_rows = columns(parents), columns(page)
    lines = m.OrderLine.where(m.OrderLine.buyer == parents)
    only = m.OrderLine.where(m.OrderLine.buyer == parents, m.OrderLine.order_id == "C1")
    mixed = m.select(parents, m.optional(only), m.collect(lines))

    def verify(rows: Any, names: list[str]) -> None:
        assert [p.account_id.value for p, _, _ in rows] == names
        for p, members, others in rows:
            assert [str(member.iid) for member in members] == sorted(expected[p.account_id.value])
            assert others == [member for member in members if member.order_id.value != "C1"]

    rows = db.read(all_rows)
    verify(rows, ["A", "B", "C"])
    window = db.read(page_rows)
    verify(window, ["B", "C"])
    mixed_rows = db.read(mixed)
    assert [(p.account_id.value, o.order_id.value if o else None) for p, o, _ in mixed_rows] == [
        ("A", None),
        ("B", None),
        ("C", "C1"),
    ]
    assert [members for _, _, members in mixed_rows] == [members for _, members, _ in rows]
    assert (db.read(parents.count()), db.read(page.count())) == (3, 2)
    budget = QueryExecutionResourceLimits(collection_members=5)
    with pytest.raises(TypeBridgeError) as refused:
        db.with_limits(budget).read(all_rows)
    assert refused.value.code == "collected_concept_limit"

    async def check() -> None:
        adb = await open_async()
        try:
            assert await adb.read(all_rows) == rows
            assert await adb.read(page_rows) == window
            assert await adb.read(mixed) == mixed_rows
            assert (await adb.read(parents.count()), await adb.read(page.count())) == (3, 2)
            with pytest.raises(TypeBridgeError) as refused:
                await adb.with_limits(budget).read(all_rows)
            assert refused.value.code == "collected_concept_limit"
        finally:
            await adb.close()

    asyncio.run(check())


def _temporal_person(generated: ModuleType, name: str, score: int) -> _GeneratedPerson:
    person: Any = _make_generated_person(generated, name, score)
    person.val_double = generated.ValDouble(-0.0)
    person.val_date = generated.ValDate("-0001-01-01")
    person.val_datetime = generated.ValDatetime("2024-01-01T00:00:00.123456789")
    person.val_datetime_tz = generated.ValDatetimeTz(
        "2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]"
    )
    person.val_duration = generated.ValDuration("P1M")
    person.val_decimal = generated.ValDecimal(Decimal("1E-7"))
    return person


def test_generated_temporal_fidelity_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    person: Any = _temporal_person(generated, "temporal-fidelity", 2**63 - 1)
    people.insert(person)
    assert person.iid is not None
    query = (
        'match $p isa person, has identifier "temporal-fidelity", '
        "has val_datetime $d, has val_datetime_tz $z, has val_date $day, "
        'has val_duration $duration; fetch {"d": $d, "z": $z, "day": $day, "duration": $duration};'
    )
    before = clean_db.execute_query(query)
    stored = people.get_by_iid(person.iid)
    assert stored is not None
    assert stored.val_datetime.canonical == person.val_datetime.canonical
    assert stored.val_datetime_tz.canonical == person.val_datetime_tz.canonical
    assert stored.val_date.canonical == "-0001-01-01"
    assert stored.val_duration.canonical == "P1M"
    assert stored.val_decimal.value == Decimal("0.0000001")
    models = importlib.import_module("..models", generated.__package__)
    projected = models.Person.decode_snapshot(stored.encode_snapshot())
    assert projected.model_copy(deep=True) == projected
    read = models.Person.get("temporal-fidelity")
    from_step = clean_db.read(read)
    assert from_step == projected
    assert getattr(from_step, "model_dump")() == projected.model_dump()
    assert math.copysign(1.0, getattr(from_step, "val_double").value) == -1.0
    dumped = projected.model_dump()
    assert dumped["score"] == 2**63 - 1
    assert math.copysign(1.0, dumped["val_double"]) == -1.0
    for field in ("val_datetime", "val_datetime_tz", "val_duration", "val_date"):
        assert dumped[field] == getattr(stored, field).canonical
    assert models.Person.model_validate_json(projected.model_dump_json()).model_dump() == dumped

    for attribute in (
        stored.val_datetime,
        stored.val_datetime_tz,
        stored.val_date,
        stored.val_duration,
    ):
        with pytest.raises(ValueError, match="canonical"):
            _ = attribute.value
    stored.score = generated.Score(2)
    people.filter(val_datetime=stored.val_datetime).update(stored)
    people.update(stored)
    assert clean_db.execute_query(query) == before
    people.put(stored)
    assert clean_db.execute_query(query) == before
    assert people.get_by_iid(person.iid).score.value == 2

    offset_timestamp = "2024-01-01T00:00:00.123456789+02:00"
    stored.val_datetime_tz = generated.ValDatetimeTz(offset_timestamp)
    stored.score = generated.Score(-(2**63))
    people.update(stored)
    offset_snapshot = models.Person.decode_snapshot(people.get_by_iid(person.iid).encode_snapshot())
    assert offset_snapshot.val_datetime_tz.canonical == offset_timestamp
    assert offset_snapshot.score.value == -(2**63)


@pytest.mark.parametrize("form", ["hydrated", "canonical", "native"])
def test_temporal_wrappers_work_across_manager_terminals_live(
    clean_db: Database,
    generated_package: ModuleType,
    form: str,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    person: Any = _make_generated_person(generated, "temporal-filter", 1)
    native_values = {
        "val_date": (generated.ValDate, date(2024, 1, 2)),
        "val_datetime": (generated.ValDatetime, datetime(2024, 1, 2, 3, 4, 5, 123456)),
        "val_datetime_tz": (generated.ValDatetimeTz, datetime(2024, 1, 2, 3, 4, 5, tzinfo=UTC)),
        "val_duration": (generated.ValDuration, timedelta(seconds=123)),
    }
    for name, (attribute, value) in native_values.items():
        setattr(person, name, attribute(value))
    people.insert(person)
    stored = people.get_by_iid(person.iid)
    assert stored is not None

    def wrapper(name: str, row: Any) -> Any:
        attribute, value = native_values[name]
        candidate = (
            getattr(row, name)
            if form == "hydrated"
            else attribute(getattr(row, name).canonical if form == "canonical" else value)
        )
        raw = candidate.runtime_attribute_value()
        assert type(raw) is (type(value) if form == "native" else str)
        return candidate

    for name, (attribute, _) in native_values.items():
        candidate = wrapper(name, stored)
        selected = people.filter(**{name: candidate})
        assert [row.iid for row in selected.all()] == [person.iid]
        assert selected.first().iid == person.iid
        assert selected.count() == 1
        assert selected.exists() is True
        assert [row.iid for row in attribute.owners(clean_db, candidate, kind="entity")] == [
            person.iid
        ]
        setattr(stored, name, candidate)
    stored.score = generated.Score(2)
    people.update(stored)
    # Writes can hydrate an input in place; rebuild the requested form for put.
    for name in native_values:
        setattr(stored, name, wrapper(name, stored))
    people.put(stored)
    assert people.get_by_iid(person.iid).score.value == 2
    for name in native_values:
        assert (
            getattr(people.get_by_iid(person.iid), name).canonical
            == getattr(stored, name).canonical
        )
    delete_value = wrapper("val_datetime", people.get_by_iid(person.iid))
    people.filter(val_datetime=delete_value).delete()
    assert people.get_by_iid(person.iid) is None


@pytest.mark.parametrize("form", ["authored", "hydrated"])
@pytest.mark.parametrize(
    "field", ["val_decimal", "val_datetime", "val_datetime_tz", "val_duration"]
)
@pytest.mark.parametrize("entry", ["query", "function"])
def test_typed_inputs_retain_exact_scalars_live(
    clean_db: Database,
    generated_package: ModuleType,
    form: str,
    field: str,
    entry: str,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    person: Any = _make_generated_person(generated, "typed-exact-input", 1)
    person.val_decimal = generated.ValDecimal(Decimal("1E-7"))
    person.val_datetime = generated.ValDatetime("2024-01-01T00:00:00.123456789")
    person.val_datetime_tz = generated.ValDatetimeTz("2024-01-01T00:00:00.123456789Z")
    person.val_duration = generated.ValDuration("P1M")
    people.insert(person)
    source = people.get_by_iid(person.iid) if form == "hydrated" else person
    attribute = getattr(source, field)

    async def check() -> None:
        session = generated.Person.query(clean_db)
        try:
            if entry == "function":
                # Generated schema-function input factories delegate to this entry point.
                assert session._function_input(attribute, object) is not None
            else:
                selected = session.exact(generated.Person)
                result = (
                    await session.select(selected)
                    .where(selected.field(getattr(generated.Person, field)).eq(attribute))
                    .one()
                )
                assert result is not None and result.iid == person.iid
        finally:
            session.close()

    asyncio.run(check())


@pytest.mark.parametrize("text", ["-0001-01-02", "+10000-01-02"])
def test_canonical_year_filters_live(
    clean_db: Database,
    generated_package: ModuleType,
    text: str,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    person: Any = _make_generated_person(generated, "canonical-year", 1)
    person.val_date = generated.ValDate(text)
    people.insert(person)
    stored = people.get_by_iid(person.iid)
    assert people.filter(val_date=stored.val_date).first().iid == person.iid

    async def check() -> None:
        session = generated.Person.query(clean_db)
        bound = session.exact(generated.Person)
        try:
            found = (
                await session.select(bound)
                .where(bound.field(generated.Person.val_date).eq(stored.val_date))
                .one()
            )
            assert found is not None and found.iid == person.iid
        finally:
            session.close()

    asyncio.run(check())


def test_named_zone_filters_match_raw_typeql_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    person: Any = _make_generated_person(generated, "named-filter", 1)
    person.val_datetime_tz = generated.ValDatetimeTz("2024-01-01T00:00:00+09:00[Asia/Seoul]")
    people.insert(person)
    stored = people.get_by_iid(person.iid)

    async def check() -> None:
        for attribute in (
            stored.val_datetime_tz,
            generated.ValDatetimeTz(datetime.fromisoformat("2024-01-01T00:00:00+09:00")),
        ):
            text = attribute.canonical
            literal = "2024-01-01T00:00:00 Asia/Seoul" if text.endswith("]") else text
            raw = f'match $p isa person, has val_datetime_tz $a; $a == {literal}; fetch {{"iid": iid($p)}};'
            expected = clean_db.execute_query(raw)["answers"]
            assert isinstance(expected, list)
            actual = people.filter(val_datetime_tz=attribute).all()
            session = generated.Person.query(clean_db)
            bound = session.exact(generated.Person)
            try:
                typed = (
                    await session.select(bound)
                    .where(bound.field(generated.Person.val_datetime_tz).eq(attribute))
                    .first()
                )
                typed_count = int(typed is not None)
                print(
                    f"named-zone equality: {raw} => raw={expected!r}, manager={len(actual)}, typed={typed_count}"
                )
                if text.endswith("]"):
                    assert len(actual) == typed_count == len(expected) == 1
                # Record the fixed-offset case without asserting instant equality:
                # TypeDB's answer can depend on the query plan (orm-read finding 7).
                assert typed is None or typed.iid == person.iid
                assert all(value.iid == person.iid for value in actual)
            finally:
                session.close()

    asyncio.run(check())


def test_reentering_transaction_preserves_pending_writes_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    person = _make_generated_person(generated_package, "context-reentry", 17)
    with clean_db.transaction("write") as transaction:
        generated_package.Person.manager(transaction).insert(person)
        with pytest.raises(RuntimeError, match="already entered"):
            transaction.__enter__()
    assert generated_package.Person.manager(clean_db).get_by_iid(person.iid) is not None
    with pytest.raises(ValueError, match="transaction type"):
        clean_db.transaction("wirte")


@pytest.mark.parametrize(
    "credentials",
    [
        {"username": "admin"},
        {"password": "password"},
        {"username": "alice", "password": ""},
        {"username": "", "password": "secret"},
    ],
)
def test_generated_partial_credentials_never_substitute_admin_live(
    clean_db: Database,
    generated_package: ModuleType,
    credentials: dict[str, str],
) -> None:
    policy = generated_package.DirectConnectionPolicy(
        clean_db.address,
        clean_db.database_name,
        http_port=clean_db.http_port,
        **credentials,
    )
    connection = None
    try:
        with pytest.raises(ValueError, match="username.*password"):
            connection = generated_package.connect(policy)
    finally:
        if connection is not None:
            connection.close()


def test_generated_omitted_credentials_use_default_pair_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    connection = generated_package.connect(
        generated_package.DirectConnectionPolicy(
            clean_db.address, clean_db.database_name, http_port=clean_db.http_port
        )
    )
    try:
        assert connection.database_exists() is True
    finally:
        connection.close()


def test_rejected_generated_query_releases_owned_transaction_before_close_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")

    async def check() -> None:
        for _ in range(20):
            database = Database(
                address=clean_db.address,
                database=clean_db.database_name,
                http_port=clean_db.http_port,
            )
            database.connect()
            session = generated_package.Person.query(database)
            person = session.exact(generated_package.Person)
            try:
                with pytest.raises(TypeBridgeError) as refused:
                    await session.select(person).one()
                assert refused.value.code == "no_result"
                # Exercise the native close as well: the facade logs and masks
                # provider close failures for compatibility.
                getattr(database, "_native_database").close()
            finally:
                session.close()
                database.close()

    asyncio.run(check())


def test_generated_filter_reads_uncommitted_writes_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    with clean_db.transaction("write") as transaction:
        pending = _make_generated_person(generated, "borrowed-filter-read", 17)
        transaction_people = generated.Person.manager(transaction)
        transaction_people.insert(pending)
        keyword = transaction_people.filter(identifier=generated.Identifier("borrowed-filter-read"))
        assert [value.iid for value in keyword.all()] == [pending.iid]
        selection = keyword.where(
            generated.Person.score,
            generated.ProjectedManagerComparison.EQ,
            generated.Score(17),
        )
        assert selection.count() == 1
        assert selection.exists() is True
        assert [value.iid for value in selection.all()] == [pending.iid]
        assert selection.first().iid == pending.iid
        assert (
            people.filter(identifier=generated.Identifier("borrowed-filter-read")).exists() is False
        )
    assert people.get_by_iid(pending.iid) is not None
    with clean_db.transaction("schema") as transaction:
        with pytest.raises(TypeBridgeError) as refused:
            generated.Person.manager(transaction).where().all()
        assert refused.value.code == "borrowed_target_not_read_only"


def test_explain_views_send_nothing_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    stored = _make_generated_person(generated, "explain-stored", 3)
    people.insert(stored)
    pending = _make_generated_person(generated, "explain-pending", 4)
    other = _make_generated_person(generated, "explain-other", 5)
    explain = people.explain
    filtered = people.filter(identifier=generated.Identifier("explain-stored"))
    selection = people.where(
        generated.Person.score, generated.ProjectedManagerComparison.GE, generated.Score(1)
    )
    programs = {
        "insert": explain.insert(pending),
        "put": explain.put(pending),
        "insert_many": explain.insert_many([pending, other]),
        "put_many": explain.put_many([pending, other]),
        "update": explain.update(stored),
        "update_many": explain.update_many([stored]),
        "delete": explain.delete(stored),
        "delete_iid": explain.delete(stored.iid),
        "delete_returning": explain.delete_returning(stored),
        "delete_many_returning": explain.delete_many_returning([stored]),
        "delete_many": explain.delete_many([stored]),
        "all": explain.all(),
        "first": explain.first(),
        "count": explain.count(),
        "exists": explain.exists(),
        "get_by_iid": explain.get_by_iid(stored.iid),
        "filtered_update": filtered.explain.update(stored),
        "filtered_delete": filtered.explain.delete(),
        "filter_update": selection.explain.update(stored),
        "filter_delete": selection.explain.delete(),
        "filter_all": selection.explain.all(),
        "filter_key_first": people.where(
            generated.Person.identifier,
            generated.ProjectedManagerComparison.EQ,
            generated.Identifier("explain-stored"),
        ).explain.first(),
        "filter_count": selection.explain.count(),
        "filter_exists": selection.explain.exists(),
    }
    for name, program in programs.items():
        assert program.format == "typebridge.execution-program-explanation/v1", name
        assert program.steps, name
        statements = program.read_statements["min"] + program.write_statements["min"]
        assert statements > 0, name
    for name in ("insert", "put", "update", "delete", "filter_update", "filter_delete"):
        assert programs[name].write_statements["min"] > 0, name
    assert pending.iid is None and other.iid is None
    assert people.count() == 1
    assert people.get_by_iid(stored.iid).score.value == 3
    # Identity-strict first refuses a field selection the same way when explained.
    with pytest.raises(TypeBridgeError) as executed_first:
        selection.first()
    with pytest.raises(TypeBridgeError) as explained_first:
        selection.explain.first()
    assert explained_first.value.code == executed_first.value.code
    # The delete redirects explain the redirect's program.
    assert programs["delete_iid"] == people.filter(iid=stored.iid).where().explain.delete()
    assert programs["get_by_iid"] == people.filter(iid=stored.iid).where().explain.first()

    session = generated.QuerySession(clean_db)
    person = session.exact(generated.Person)
    query = session.select(person)
    view = query.explain
    for program in (
        view.one(),
        view.first(),
        view.rows(limit=3),
        view.page_by(person, limit=2),
        view.count(),
        view.exists(),
        view.count_by(person),
        view.exists_by(person),
        view.reduce(generated.count(person)),
    ):
        assert program.provisional is None
        assert program.read_statements["min"] > 0
    with pytest.raises(TypeBridgeError) as executed:
        asyncio.run(query.rows(limit=0))
    with pytest.raises(TypeBridgeError) as explained:
        view.rows(limit=0)
    assert explained.value.code == executed.value.code
    session.close()


def test_explain_refuses_what_its_terminal_refuses_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    generated.Person.manager(clean_db).insert(_make_generated_person(generated, "explain-limit", 1))

    def same_refusal(query: Any, explained: Callable[[], object], code: str) -> None:
        with pytest.raises(TypeBridgeError) as executed:
            asyncio.run(query)
        with pytest.raises(TypeBridgeError) as refused:
            explained()
        assert executed.value.code == code
        assert refused.value.code == code

    # A typed query does not read the caller's write transaction.
    with clean_db.transaction("write") as transaction:
        session = generated.QuerySession(transaction)
        query = session.select(session.exact(generated.Person))
        same_refusal(
            query.rows(limit=1),
            lambda: query.explain.rows(limit=1),
            "borrowed_target_not_read_only",
        )
        session.close()

    # A page with its total has two fixed reads: one statement refuses both.
    session = generated.QuerySession(clean_db, resources=QueryExecutionResourceLimits(statements=1))
    person = session.exact(generated.Person)
    query = session.select(person)
    same_refusal(
        query.page_by(person, limit=2, include_total=True),
        lambda: query.explain.page_by(person, limit=2, include_total=True),
        "statement_count_limit",
    )
    assert query.explain.rows(limit=1).read_statements["min"] == 1
    session.close()


def test_generated_iid_keyword_selection_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    selected = _make_generated_person(generated, "iid-selected", 10)
    excluded = _make_generated_person(generated, "iid-excluded", 20)
    people.insert_many([selected, excluded])
    selection = people.filter(iid__in=(value.iid for value in [selected, excluded]))
    assert {value.iid for value in selection.all()} == {selected.iid, excluded.iid}
    assert selection.count() == 2
    assert selection.exists() is True
    assert selection.first().iid in {selected.iid, excluded.iid}
    assert selection.filter(identifier__contains="selected").first().iid == selected.iid
    assert people.filter(iid=selected.iid).first().iid == selected.iid
    assert people.get_by_iid(selected.iid).iid == selected.iid
    assert (
        people.filter(identifier=generated.Identifier("iid-excluded")).get_by_iid(selected.iid)
        is None
    )
    empty = people.filter(iid__in=[]).filter(identifier__contains="iid")
    assert empty.all() == []
    assert empty.first() is None
    assert empty.count() == 0
    assert empty.exists() is False
    with clean_db.transaction("write") as transaction:
        borrowed = generated.Person.manager(transaction)
        replacement = _make_generated_person(generated, "iid-selected", 11)
        result = borrowed.filter(iid=selected.iid).update(replacement)
        assert result.count == 1
        assert result.item.iid == selected.iid
        assert borrowed.filter(iid=selected.iid).first().score.value == 11
        assert people.filter(iid=selected.iid).first().score.value == 10
        borrowed.filter(iid__in=[excluded.iid]).delete()
    assert people.filter(iid=selected.iid).first().score.value == 11
    assert people.filter(iid=excluded.iid).first() is None
    selected.score = generated.Score(12)
    updated = people.update(selected)
    assert updated.item is selected
    assert people.get_by_iid(selected.iid).score.value == 12
    people.delete(selected.iid)
    assert people.get_by_iid(selected.iid) is None


def test_generated_keyword_then_canonical_filter_preserves_scope_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    matching = _make_generated_person(generated, "chain-matching", 10, nickname="selected")
    keyword_excluded = _make_generated_person(
        generated, "chain-keyword-excluded", 20, nickname="selected"
    )
    canonical_excluded = _make_generated_person(
        generated, "chain-canonical-excluded", 10, nickname="other"
    )
    people.insert_many([matching, keyword_excluded, canonical_excluded])
    selection = people.filter(score=generated.Score(10)).where(
        generated.Person.nickname,
        generated.ProjectedManagerComparison.EQ,
        generated.Nickname("selected"),
    )
    assert selection.count() == 1
    assert [value.iid for value in selection.all()] == [matching.iid]
    replacement = _make_generated_person(generated, "chain-matching", 11, nickname="selected")
    updated = selection.update(replacement)
    assert updated.count == 1
    assert updated.item is replacement
    assert updated.item.iid == matching.iid
    assert updated.item.score.value == 11
    assert selection.count() == 0
    assert people.get_by_iid(keyword_excluded.iid).score.value == 20
    assert people.get_by_iid(canonical_excluded.iid).score.value == 10
    selection = people.filter(score=generated.Score(11)).where(
        generated.Person.nickname,
        generated.ProjectedManagerComparison.EQ,
        generated.Nickname("selected"),
    )
    assert selection.count() == 1
    selection.delete()
    assert selection.count() == 0
    assert people.get_by_iid(matching.iid) is None
    survivors = {value.identifier.value: value for value in people.all()}
    assert set(survivors) == {"chain-keyword-excluded", "chain-canonical-excluded"}
    assert survivors["chain-keyword-excluded"].score.value == 20
    assert survivors["chain-keyword-excluded"].nickname.value == "selected"
    assert survivors["chain-canonical-excluded"].score.value == 10
    assert survivors["chain-canonical-excluded"].nickname.value == "other"


def test_generated_delete_returning_preserves_stored_values_and_players_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    people = generated.Person.manager(clean_db)
    memberships = generated.Membership.manager(clean_db)
    person = _make_generated_person(generated, "delete-snapshot", 17)
    people.insert(person)
    relation = generated.Membership(member=person)
    memberships.insert(relation)

    deleted_relation = memberships.delete_returning(relation).item
    assert type(deleted_relation) is generated.Membership
    assert deleted_relation is not relation
    assert deleted_relation.deleted is True
    assert deleted_relation.member.iid == person.iid
    assert memberships.get_by_iid(relation.iid) is None
    assert people.get_by_iid(person.iid) is not None
    assert deleted_relation.member.deleted is False
    assert memberships.delete(relation) is relation

    person.score = generated.Score(99)
    deleted_person = people.delete_returning(person).item
    assert type(deleted_person) is generated.Person
    assert deleted_person is not person
    assert deleted_person.deleted is True
    assert deleted_person.score.value == 17
    assert people.get_by_iid(person.iid) is None
    assert people.delete_many_returning([person]).items == []
    with pytest.raises(TypeBridgeError, match="thing_deleted"):
        deleted_person.score = generated.Score(30)
    with pytest.raises(TypeBridgeError, match="thing_deleted") as raised:
        people.delete(deleted_person)
    # The same refusal reads the same in every SDK.
    assert str(raised.value) == "thing_deleted: A deleted snapshot cannot be mutated"
    with pytest.raises(TypeBridgeError, match="thing_deleted"):
        memberships.delete(deleted_relation)

    batch_people = [
        _make_generated_person(generated, "delete-snapshot-batch-a", 20),
        _make_generated_person(generated, "delete-snapshot-batch-b", 21),
    ]
    people.insert_many(batch_people)
    for batch_person in batch_people:
        batch_person.score = generated.Score(99)
    deleted_batch = people.delete_many_returning([batch_people[1], person, batch_people[0]]).items
    assert [snapshot.iid for snapshot in deleted_batch] == [
        batch_people[1].iid,
        batch_people[0].iid,
    ]
    assert [snapshot.score.value for snapshot in deleted_batch] == [21, 20]
    for snapshot, original in zip(deleted_batch, reversed(batch_people), strict=True):
        assert type(snapshot) is generated.Person
        assert snapshot is not original
        assert snapshot.deleted is True
        assert people.get_by_iid(snapshot.iid) is None
        with pytest.raises(TypeBridgeError, match="thing_deleted"):
            snapshot.score = generated.Score(30)
        with pytest.raises(TypeBridgeError, match="thing_deleted"):
            people.delete(snapshot)


def test_generated_package_preserves_application_operation_outcomes_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")

    person_manager = generated.Person.manager(clean_db)

    batch_people = [
        _make_generated_person(generated, "parity-batch-a", 20),
        _make_generated_person(generated, "parity-batch-b", 21),
    ]
    assert person_manager.insert_many([]).items == []
    assert person_manager.put_many([]).items == []
    assert person_manager.update_many([]).items == []
    assert person_manager.delete_many([]) == []
    assert person_manager.insert_many(batch_people).items == batch_people
    batch_people[0].score = generated.Score(30)
    batch_people[1].score = generated.Score(31)
    assert person_manager.update_many(batch_people).items == batch_people

    key_mutation = _make_generated_person(generated, "parity-key-preserved", 32)
    person_manager.insert(key_mutation)

    def snapshot_person(person: Any) -> tuple[Any, ...]:
        fields = (
            "identifier",
            "nickname",
            "score",
            "foo__bar",
            "score__gte",
            "val_bool",
            "val_constrained",
            "val_date",
            "val_datetime",
            "val_datetime_tz",
            "val_decimal",
            "val_double",
            "val_duration",
        )
        return (
            person.iid,
            tuple(
                None if (value := getattr(person, field)) is None else value.value
                for field in fields
            ),
            tuple(sorted(value.value for value in person.aliases)),
        )

    before_key_change = snapshot_person(person_manager.get_by_iid(key_mutation.iid))
    key_mutation.identifier = generated.Identifier("parity-key-mutated")
    key_mutation.score = generated.Score(99)
    key_mutation.nickname = generated.Nickname("refused")
    with pytest.raises(TypeBridgeError) as key_change:
        person_manager.update(key_mutation)
    assert key_change.value.code == "query_plan_key_update"
    assert snapshot_person(person_manager.get_by_iid(key_mutation.iid)) == before_key_change

    stale_update = _make_generated_person(generated, "parity-stale-update", 33)
    person_manager.insert(stale_update)
    person_manager.delete(stale_update)
    stale_update.score = generated.Score(34)
    stale_result = person_manager.update(stale_update)
    assert stale_result.count == 0
    assert stale_result.items == []
    assert stale_result.item is None

    detached_update = _make_generated_person(
        generated,
        "parity-batch-a",
        40,
        nickname="detached-update",
    )
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        person_manager.update(detached_update)
    assert detached_update.iid is None
    assert batch_people[0].iid is not None
    detached_update.attach_runtime_iid(batch_people[0].iid)
    assert person_manager.update(detached_update).item is detached_update
    assert detached_update.iid == batch_people[0].iid
    detached_stored = person_manager.get_by_iid(batch_people[0].iid)
    assert detached_stored.score.value == 40
    assert detached_stored.nickname.value == "detached-update"

    missing_update = _make_generated_person(generated, "parity-missing-update", 99)
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        person_manager.update(missing_update)
    assert missing_update.iid is None
    assert (
        person_manager.filter(identifier=generated.Identifier("parity-missing-update")).exists()
        is False
    )

    missing_delete = _make_generated_person(generated, "parity-missing-delete", 99)
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        person_manager.delete(missing_delete)
    assert missing_delete.iid is None
    with pytest.raises(TypeBridgeError) as missing_batch:
        person_manager.delete_many([missing_delete])
    assert missing_batch.value.code == "batch_iid_type_mismatch"

    mutation_edge = _make_generated_person(
        generated,
        "parity-ownership-update",
        98,
        nickname="remove-me",
    )
    mutation_edge.aliases = [generated.Aliases("initial-a"), generated.Aliases("initial-b")]
    assert person_manager.insert(mutation_edge).item is mutation_edge
    mutation_edge.nickname = None
    special_alias = "quote'\"\\line\nunicode-λ"
    mutation_edge.aliases = [generated.Aliases(special_alias)]
    assert person_manager.update(mutation_edge).item is mutation_edge
    replaced_ownerships = person_manager.get_by_iid(mutation_edge.iid)
    assert replaced_ownerships.nickname is None
    assert [alias.value for alias in replaced_ownerships.aliases] == [special_alias]
    mutation_edge.aliases = []
    assert person_manager.update(mutation_edge).item is mutation_edge
    cleared_ownerships = person_manager.get_by_iid(mutation_edge.iid)
    assert cleared_ownerships.nickname is None
    assert cleared_ownerships.aliases == ()

    strict_missing = _make_generated_person(generated, "parity-strict-missing", 99)
    with pytest.raises(TypeBridgeError) as strict_batch:
        person_manager.delete_many([batch_people[0], strict_missing], strict=True)
    assert strict_batch.value.code == "batch_iid_type_mismatch"
    assert strict_batch.value.path[1] == {"kind": "index", "value": 1}
    assert person_manager.get_by_iid(batch_people[0].iid) is not None

    updated = person_manager.filter(
        identifier__in=[
            generated.Identifier("parity-batch-a"),
            generated.Identifier("parity-batch-b"),
        ]
    ).all()
    for value in updated:
        value.nickname = generated.Nickname("filtered")
    updated = person_manager.update_many(updated).items
    assert {value.iid for value in updated} == {value.iid for value in batch_people}
    assert {
        value.nickname.value
        for value in person_manager.filter(
            identifier__in=[
                generated.Identifier("parity-batch-a"),
                generated.Identifier("parity-batch-b"),
            ]
        ).all()
    } == {"filtered"}

    atomic_people = [
        _make_generated_person(generated, "parity-atomic-a", 52),
        _make_generated_person(generated, "parity-atomic-b", 53),
    ]
    person_manager.insert_many(atomic_people)
    stale_atomic_iid = atomic_people[1].iid
    person_manager.delete(atomic_people[1])
    atomic_people[0].score = generated.Score(62)
    atomic_people[1].score = generated.Score(63)
    matched = person_manager.update_many(atomic_people)
    assert matched.count == 1
    assert matched.input_indexes == [0]
    assert matched.items == [atomic_people[0]]
    assert person_manager.get_by_iid(atomic_people[0].iid).score.value == 62
    assert person_manager.get_by_iid(stale_atomic_iid) is None
    person_manager.delete(atomic_people[0])

    detached_delete_source = _make_generated_person(generated, "parity-detached-delete", 70)
    person_manager.insert(detached_delete_source)
    detached_delete = _make_generated_person(generated, "parity-detached-delete", 70)
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        person_manager.delete(detached_delete)
    assert detached_delete.iid is None
    assert detached_delete_source.iid is not None
    detached_delete.attach_runtime_iid(detached_delete_source.iid)
    assert person_manager.delete(detached_delete) is detached_delete
    assert detached_delete.iid == detached_delete_source.iid
    assert person_manager.get_by_iid(detached_delete_source.iid) is None

    role_player = _make_generated_person(generated, "parity-player", 10)
    assert person_manager.put(role_player).item is role_player
    membership_manager = generated.Membership.manager(clean_db)
    membership = generated.Membership(member=role_player)
    membership_manager.insert(membership)
    detached_membership_update = generated.Membership(member=role_player)
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        membership_manager.update(detached_membership_update)
    assert detached_membership_update.iid is None
    detached_membership_update.attach_runtime_iid(membership.iid)
    assert membership_manager.update(detached_membership_update).item is detached_membership_update
    assert detached_membership_update.iid == membership.iid
    detached_membership_delete = generated.Membership(member=role_player)
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        membership_manager.delete(detached_membership_delete)
    assert detached_membership_delete.iid is None
    detached_membership_delete.attach_runtime_iid(membership.iid)
    assert membership_manager.delete(detached_membership_delete) is detached_membership_delete
    assert detached_membership_delete.iid == membership.iid
    assert membership_manager.get_by_iid(membership.iid) is None
    missing_membership = generated.Membership(member=role_player)
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        membership_manager.delete(missing_membership)
    assert missing_membership.iid is None
    assert membership_manager.insert_many([]).items == []
    assert membership_manager.put_many([]).items == []
    assert membership_manager.update_many([]).items == []
    assert membership_manager.delete_many([]) == []

    network_manager = generated.NetworkLink.manager(clean_db)
    assert network_manager.insert_many([]).items == []
    assert network_manager.put_many([]).items == []
    assert network_manager.update_many([]).items == []
    assert network_manager.delete_many([]) == []
    networks = [
        generated.NetworkLink(
            identifier=generated.Identifier("parity-network-a"),
            origin=role_player,
            destination=batch_people[0],
        ),
        generated.NetworkLink(
            identifier=generated.Identifier("parity-network-b"),
            origin=batch_people[0],
            destination=role_player,
        ),
    ]
    network_manager.insert_many(networks)
    networks[0].nickname = generated.Nickname("batch-updated-a")
    networks[1].nickname = generated.Nickname("batch-updated-b")
    assert network_manager.update_many(networks).items == networks
    detached_network = generated.NetworkLink(
        identifier=generated.Identifier("parity-network-a"),
        nickname=generated.Nickname("detached-relation"),
        origin=role_player,
        destination=batch_people[0],
    )
    with pytest.raises(ValueError, match="require an attached TypeDB IID"):
        network_manager.update(detached_network)
    assert detached_network.iid is None
    detached_network.attach_runtime_iid(networks[0].iid)
    assert network_manager.update(detached_network).item is detached_network
    assert detached_network.iid == networks[0].iid
    assert network_manager.get_by_iid(networks[0].iid).nickname.value == "detached-relation"

    updated_networks = network_manager.filter(
        identifier__in=[
            generated.Identifier("parity-network-a"),
            generated.Identifier("parity-network-b"),
        ]
    ).all()
    for value in updated_networks:
        value.nickname = generated.Nickname("filtered-relation")
    updated_networks = network_manager.update_many(updated_networks).items
    assert {value.iid for value in updated_networks} == {value.iid for value in networks}
    assert {
        value.nickname.value
        for value in network_manager.filter(
            identifier__in=[
                generated.Identifier("parity-network-a"),
                generated.Identifier("parity-network-b"),
            ]
        ).all()
    } == {"filtered-relation"}
    assert network_manager.delete_many(networks) == networks

    relation_delete_batch = [
        generated.NetworkLink(
            identifier=generated.Identifier("parity-network-delete-a"),
            origin=role_player,
            destination=batch_people[0],
        ),
        generated.NetworkLink(
            identifier=generated.Identifier("parity-network-delete-b"),
            origin=batch_people[0],
            destination=role_player,
        ),
    ]
    network_manager.insert_many(relation_delete_batch)
    assert network_manager.delete_many(relation_delete_batch) == relation_delete_batch

    assert person_manager.delete_many(batch_people) == batch_people
    for value in batch_people:
        assert person_manager.get_by_iid(value.iid) is None
    for value in (role_player, mutation_edge, key_mutation):
        person_manager.delete(value)
        assert person_manager.get_by_iid(value.iid) is None


def test_generated_single_delete_by_iid_live(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    """Single deletes by IID or instance remove the thing; an absent IID is a no-op.

    The fixture package has no ordered collections (handler version 1), so these
    deletes run on the released dynamic path, not as delete plans. A delete in a
    borrowed transaction is visible inside it, undone by its rollback, and stored
    by its commit.
    """
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    person_manager = generated.Person.manager(clean_db)
    membership_manager = generated.Membership.manager(clean_db)

    owner = _make_generated_person(generated, "single-delete-owner", 1)
    person_manager.insert(owner)
    membership = generated.Membership(member=owner)
    membership_manager.insert(membership)
    assert membership_manager.delete(membership.iid) is None
    assert membership_manager.get_by_iid(membership.iid) is None
    assert membership_manager.delete(membership.iid) is None
    assert person_manager.delete(owner) is owner
    assert person_manager.get_by_iid(owner.iid) is None
    assert person_manager.delete(owner.iid) is None

    staged = _make_generated_person(generated, "single-delete-staged", 2)
    person_manager.insert(staged)
    staged_membership = generated.Membership(member=staged)
    membership_manager.insert(staged_membership)
    with pytest.raises(RuntimeError, match="single delete rollback sentinel"):
        with clean_db.transaction("write") as transaction:
            generated.Person.manager(transaction).delete(staged.iid)
            assert generated.Person.manager(transaction).get_by_iid(staged.iid) is None
            raise RuntimeError("single delete rollback sentinel")
    assert person_manager.get_by_iid(staged.iid) is not None

    with clean_db.transaction("write") as transaction:
        transaction_people = generated.Person.manager(transaction)
        transaction_memberships = generated.Membership.manager(transaction)
        assert transaction_memberships.delete(staged_membership) is staged_membership
        assert transaction_memberships.delete(staged_membership.iid) is None
        assert transaction_people.delete(staged.iid) is None
        assert transaction_people.delete(staged.iid) is None
        assert transaction_people.delete(owner.iid) is None
        assert person_manager.get_by_iid(staged.iid) is not None
    assert person_manager.get_by_iid(staged.iid) is None
    assert membership_manager.get_by_iid(staged_membership.iid) is None


def test_generated_managers_share_direct_and_http_proxy_terminals(
    clean_db: Database,
    generated_package: ModuleType,
    tmp_path: Path,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    workers = [
        _make_generated_person(generated, f"manager-seed-{index}", index) for index in range(2)
    ]
    generated.Person.manager(clean_db).insert_many(workers)
    players = [
        _make_generated_person(generated, worker.identifier.value, index)
        for index, worker in enumerate(workers)
    ]
    trace = tmp_path / "manager-events.jsonl"

    def program(connection: Any, *, remote: bool) -> list[dict[str, int]]:
        before_empty = trace.read_text() if remote else ""
        empty = generated.Membership.manager(connection).put_many([])
        assert empty.count == 0 and empty.items == [] and list(empty.input_indexes) == []
        if remote:
            assert trace.read_text() == before_empty

        def exercise(model: Any, make: Callable[[str, str], Any]) -> dict[str, int]:
            manager = model.manager(connection)
            calls = 0

            def terminal(
                call: Callable[[], Any],
                *,
                writes: bool = False,
                key_guard: Literal["single", "batch"] | None = None,
            ) -> Any:
                nonlocal calls
                before = trace.read_text().splitlines() if remote else []
                result = call()
                calls += 1
                if remote:
                    events = [
                        json.loads(line) for line in trace.read_text().splitlines()[len(before) :]
                    ]
                    expected_writes = (
                        [False, False, True]
                        if key_guard == "batch"
                        else [True, False]
                        if key_guard == "single"
                        else [writes]
                    )
                    assert [event["event"] for event in events] == [
                        "request",
                        *["plan"] * len(expected_writes),
                        "commit",
                    ]
                    assert len({event["id"] for event in events}) == 1
                    plans = [event for event in events if event["event"] == "plan"]
                    assert [plan["index"] for plan in plans] == list(range(len(plans)))
                    assert [plan["writes"] for plan in plans] == expected_writes
                    assert [plan["result_refs"] for plan in plans] == (
                        [0, 1, 0] if key_guard == "batch" else [0] * len(plans)
                    )
                    if key_guard is not None:
                        assert [plan["operation"]["kind"] for plan in plans] == (
                            ["rows", "rows", "write"]
                            if key_guard == "batch"
                            else ["write", "exists"]
                        )
                    assert events[-1]["committed"] is True
                    assert events[-1]["kind"] == ("write" if writes else "read")
                    assert events[-1]["code"] == "ok"
                return result

            baseline = len(terminal(manager.all))
            assert terminal(manager.count) == baseline
            assert terminal(manager.exists) is (baseline != 0)
            assert terminal(lambda: manager.get_by_iid(Iid("0xffff"))) is None
            canonical = manager.where()
            assert len(terminal(canonical.all)) == baseline
            assert terminal(canonical.count) == baseline
            assert terminal(canonical.exists) is (baseline != 0)
            absent = generated.Identifier("manager-absent")
            assert (
                terminal(
                    manager.where(
                        model.identifier, generated.ProjectedManagerComparison.EQ, absent
                    ).first
                )
                is None
            )
            compatibility = manager.filter()
            assert len(terminal(compatibility.all)) == baseline
            assert terminal(compatibility.count) == baseline
            assert terminal(compatibility.exists) is (baseline != 0)
            assert terminal(manager.filter(identifier=absent).first) is None

            def single(result: Any, version: str) -> Any:
                assert result.count == 1
                assert len(result.items) == 1
                assert result.item is result.items[0]
                assert type(result.item) is model
                assert result.item.nickname.value == version
                return result.item

            inserted = single(
                terminal(lambda: manager.insert(make("a", "insert")), writes=True), "insert"
            )
            first_iid = inserted.iid
            put = single(terminal(lambda: manager.put(make("a", "put")), writes=True), "put")
            assert put.iid == first_iid
            put.nickname = generated.Nickname("update")
            updated = single(
                terminal(lambda: manager.update(put), writes=True, key_guard="single"), "update"
            )
            assert updated.iid == first_iid
            assert terminal(lambda: manager.delete(updated), writes=True) is updated

            many = terminal(
                lambda: manager.insert_many([make(key, "many-insert") for key in ("b", "c", "d")]),
                writes=True,
            )
            assert many.count == 3
            assert sorted(many.input_indexes) == [0, 1, 2]
            iids = {
                index: item.iid for item, index in zip(many.items, many.input_indexes, strict=True)
            }
            assert all(item.nickname.value == "many-insert" for item in many.items)
            put_many = terminal(
                lambda: manager.put_many([make(key, "many-put") for key in ("b", "c", "d")]),
                writes=True,
            )
            assert put_many.count == 3
            assert sorted(put_many.input_indexes) == [0, 1, 2]
            for item, index in zip(put_many.items, put_many.input_indexes, strict=True):
                assert item.iid == iids[index]
                assert item.nickname.value == "many-put"
                item.nickname = generated.Nickname("many-update")
            update_many = terminal(
                lambda: manager.update_many(put_many.items), writes=True, key_guard="batch"
            )
            assert update_many.count == 3
            assert sorted(update_many.input_indexes) == [0, 1, 2]
            by_index = dict(zip(update_many.input_indexes, update_many.items, strict=True))
            for index, item in by_index.items():
                assert item.iid == iids[index]
                assert item.nickname.value == "many-update"
            assert terminal(lambda: manager.delete_many([by_index[0]]), writes=True) == [
                by_index[0]
            ]
            by_index[1].nickname = generated.Nickname("caller-only")
            deleted = single(
                terminal(lambda: manager.delete_returning(by_index[1]), writes=True), "many-update"
            )
            assert deleted.iid == iids[1]
            assert deleted.deleted
            by_index[2].nickname = generated.Nickname("caller-only")
            deleted_many = terminal(
                lambda: manager.delete_many_returning([by_index[2]]), writes=True
            )
            assert deleted_many.count == 1
            assert list(deleted_many.input_indexes) == [0]
            assert deleted_many.items[0].iid == iids[2]
            assert deleted_many.items[0].nickname.value == "many-update"
            assert deleted_many.items[0].deleted
            assert calls == 22
            return {"baseline": baseline, "terminals": calls, "batch_count": 3, "snapshots": 2}

        return [
            exercise(
                generated.Person,
                lambda key, version: _make_generated_person(
                    generated, f"manager-person-{key}", 7, nickname=version
                ),
            ),
            exercise(
                generated.NetworkLink,
                lambda key, version: generated.NetworkLink(
                    identifier=generated.Identifier(f"manager-link-{key}"),
                    nickname=generated.Nickname(version),
                    origin=players[0],
                    destination=players[1],
                    participant=players,
                ),
            ),
        ]

    direct = program(clean_db, remote=False)
    with _generated_proxy_server(clean_db, generated, tmp_path, trace) as endpoint:
        proxy = generated.connect_proxy(endpoint)
        assert program(proxy, remote=True) == direct
        events = [json.loads(line) for line in trace.read_text().splitlines()]
        assert sum(event["event"] == "request" for event in events) == 44
        assert (
            sum(event["event"] == "commit" and event["kind"] == "write" for event in events) == 20
        )


@contextmanager
def _generated_proxy_server(
    clean_db: Database, generated: ModuleType, tmp_path: Path, trace: Path
) -> Iterator[str]:
    package = generated.__name__.partition(".")[0]
    authority = files(package).joinpath("typebridge", "authority.json").read_bytes()
    port = _free_port()
    supplied_server = os.environ.get("TYPE_BRIDGE_SMOKE_SERVER")
    command = (
        [supplied_server]
        if supplied_server
        else [
            "cargo",
            "run",
            "--quiet",
            "-p",
            "type-bridge-server",
            "--example",
            "staged_smoke_server",
        ]
    )
    with (tmp_path / "staged-server.log").open("w+") as server_log:
        server = subprocess.Popen(
            command,
            cwd=ROOT if supplied_server else CORE,
            env={
                **os.environ,
                "SMOKE_TYPEDB_ADDRESS": clean_db.address,
                "SMOKE_TYPEDB_USERNAME": clean_db.username or "admin",
                "SMOKE_TYPEDB_PASSWORD": clean_db.password or "password",
                "SMOKE_TYPEDB_HTTP_PORT": str(clean_db.http_port),
                "SMOKE_DATABASE": clean_db.database_name,
                "SMOKE_AUTHORITY_B64": base64.b64encode(authority).decode(),
                "SMOKE_PORT": str(port),
                "SMOKE_ALLOW_STAGED_WRITES": "true",
                "SMOKE_TRACE_FILE": str(trace),
            },
            stdout=server_log,
            stderr=server_log,
        )
        try:
            _wait_for_port(port, server, timeout=300)
            yield f"http://127.0.0.1:{port}"
        except BaseException:
            server_log.seek(0)
            print(f"staged server status={server.poll()}: {server_log.read()}")
            raise
        finally:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait(timeout=10)


def test_generated_projection_round_trips_live_models(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, semantic_profile = _acceptance_contract(clean_db)
    sdk_queries_report_path = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_REPORT")
    sdk_queries_catalog_raw: bytes | None = None
    sdk_queries_catalog: dict[str, object] | None = None
    sdk_queries_journey_raw: bytes | None = None
    sdk_queries_journey: dict[str, object] | None = None
    sdk_queries_results: list[dict[str, object]] | None = None
    sdk_queries_proof_observations: dict[tuple[str, str], dict[str, object]] | None = None
    sdk_queries_identity: Any = None
    if sdk_queries_report_path is not None:
        sdk_queries_identity = _requested_sdk_profile(
            "queries", semantic_profile, clean_db.detected_server_version()
        )
        _validate_sdk_report_path(sdk_queries_report_path)
        sdk_queries_catalog_raw, sdk_queries_catalog = _load_json_object(SDK_QUERIES_CATALOG)
        sdk_queries_journey_raw, sdk_queries_journey = _load_json_object(SDK_QUERIES_JOURNEY)
        sdk_queries_proof_observations = _load_sdk_queries_proof_observations(
            sdk_queries_identity.semantic_profile
        )
        assert sdk_queries_journey["format"] == "typebridge.sdk-queries-journey/v1"
        sdk_queries_fixture = sdk_queries_catalog["fixture"]
        assert isinstance(sdk_queries_fixture, dict)
        assert sdk_queries_journey["fixture_id"] == sdk_queries_fixture["id"]
        assert sdk_queries_journey["version"] == sdk_queries_fixture["version"]
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")

    runtime_projection = json.loads(generated.RUNTIME_PROJECTION_JSON)
    assert runtime_projection["semantic_fingerprint"] == json.loads(
        generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON
    )
    assert runtime_projection["projection_fingerprint"] == json.loads(
        generated.PROJECTION_FINGERPRINT_JSON
    )

    installed = generated.Person.__runtime_projection__
    assert installed is not None
    for model in (
        generated.Actor,
        generated.Aliases,
        generated.Container,
        generated.Counter,
        generated.CounterValue,
        generated.Employment,
        generated.Event,
        generated.Identifier,
        generated.Interaction,
        generated.Membership,
        generated.NetworkLink,
        generated.Nickname,
        generated.Party,
        generated.Person,
        generated.PlainActivity,
        generated.Robot,
        generated.RobotId,
    ):
        assert model.__runtime_projection__ is installed

    person_manager = generated.Person.manager(clean_db)
    with pytest.raises(TypeError):
        person_manager.get_by_iid("not-a-valid-iid")
    assert person_manager.get_by_iid(Iid("0xdeadbeefdeadbeefdeadbeef")) is None

    person = generated.Person(
        identifier=generated.Identifier("person-1"),
        nickname=generated.Nickname("alice"),
        aliases=[generated.Aliases("alpha"), generated.Aliases("beta")],
        score=generated.Score(3),
        foo__bar=generated.FooBar(7),
        score__gte=generated.ScoreGte(8),
        val_bool=generated.ValBool(True),
        val_constrained=generated.ValConstrained(20),
        val_date=generated.ValDate(date(2026, 7, 29)),
        val_datetime=generated.ValDatetime(datetime(2026, 7, 29)),
        val_datetime_tz=generated.ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
        val_decimal=generated.ValDecimal(Decimal("3.5")),
        val_double=generated.ValDouble(3.5),
        val_duration=generated.ValDuration(timedelta(seconds=3)),
    )
    assert person_manager.put(person).item is person
    # The core checks the member count at assignment, with its own code.
    with pytest.raises(TypeBridgeError) as too_many_aliases:
        person.aliases = [generated.Aliases(name) for name in ("a", "b", "c", "d")]
    assert too_many_aliases.value.code == "field_cardinality_violation"
    assert too_many_aliases.value.details["actual_count"] == {"kind": "count", "value": 4}
    assert too_many_aliases.value.details["maximum_count"] == {"kind": "count", "value": 3}
    with pytest.raises(TypeBridgeError) as missing_score:
        person.score = None
    assert missing_score.value.code == "missing_required_field"
    assert len(person.aliases) == 2
    assert person.iid

    query_session = generated._adapters.blocking(generated.Person.query(clean_db))
    person_var = query_session.exact(generated.Person)

    scalar_predicates = (
        (
            "identifier",
            person_var.field(generated.Person.identifier).eq(generated.Identifier("person-1")),
        ),
        ("boolean", person_var.field(generated.Person.val_bool).eq(generated.ValBool(True))),
        (
            "double",
            person_var.field(generated.Person.val_double).ge(generated.ValDouble(3.5)),
        ),
        (
            "decimal",
            person_var.field(generated.Person.val_decimal).ge(generated.ValDecimal(Decimal("3.5"))),
        ),
        (
            "date",
            person_var.field(generated.Person.val_date).ge(generated.ValDate(date(2026, 7, 29))),
        ),
        (
            "datetime",
            person_var.field(generated.Person.val_datetime).ge(
                generated.ValDatetime(datetime(2026, 7, 29))
            ),
        ),
        (
            "datetime-tz",
            person_var.field(generated.Person.val_datetime_tz).ge(
                generated.ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC))
            ),
        ),
        (
            "duration-equality",
            person_var.field(generated.Person.val_duration).eq(
                generated.ValDuration(timedelta(seconds=3))
            ),
        ),
    )
    for scalar_name, predicate in scalar_predicates:
        try:
            count = query_session.select(person_var).where(predicate).count_by(person_var)
        except Exception as error:
            raise AssertionError(
                (scalar_name, getattr(error, "code", None), getattr(error, "details", None))
            ) from error
        assert count == 1, scalar_name
    scalar_domain_person = (
        query_session.select(person_var)
        .where(*(predicate for _, predicate in scalar_predicates))
        .one()
    )
    assert scalar_domain_person.iid == person.iid
    assert [
        candidate.iid
        for candidate in person_manager.filter(
            val_bool=generated.ValBool(True),
            val_double__gte=generated.ValDouble(3.5),
            val_decimal__gte=generated.ValDecimal(Decimal("3.5")),
            val_date__gte=generated.ValDate(date(2026, 7, 29)),
            val_datetime__gte=generated.ValDatetime(datetime(2026, 7, 29)),
            val_datetime_tz__gte=generated.ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
            val_duration=generated.ValDuration(timedelta(seconds=3)),
        ).all()
    ] == [person.iid]

    counter_manager = generated.Counter.manager(clean_db)
    detached_counter = generated.Counter(counter_value=generated.CounterValue(42))
    with pytest.raises(
        ValueError,
        match="^generated manager update and delete require an attached TypeDB IID$",
    ):
        counter_manager.delete(detached_counter)
    assert counter_manager.insert(detached_counter).item is detached_counter
    assert detached_counter.iid
    stored_counter = counter_manager.get_by_iid(detached_counter.iid)
    assert type(stored_counter) is generated.Counter
    assert type(stored_counter.counter_value) is generated.CounterValue
    assert stored_counter.counter_value.value == 42
    counter_var = query_session.exact(generated.Counter)
    counter_query = query_session.select(counter_var).where(
        counter_var.field(generated.Counter.counter_value).eq(generated.CounterValue(42))
    )
    queried_counter = counter_query.one()
    assert type(queried_counter) is generated.Counter
    assert queried_counter.iid == detached_counter.iid
    bounded_counters = counter_query.rows(limit=2)
    assert [item.iid for item in bounded_counters] == [detached_counter.iid]
    counter_manager.delete(detached_counter)
    assert counter_manager.get_by_iid(detached_counter.iid) is None
    assert counter_manager.count() == 0

    plain_activity_manager = generated.PlainActivity.manager(clean_db)
    plain_activity = generated.PlainActivity(participant=person)
    assert plain_activity_manager.insert(plain_activity).item is plain_activity
    assert plain_activity.iid
    stored_plain_activity = plain_activity_manager.get_by_iid(plain_activity.iid)
    assert type(stored_plain_activity) is generated.PlainActivity
    assert type(stored_plain_activity.participant) is generated.Person
    assert stored_plain_activity.participant.iid == person.iid
    plain_activity_var = query_session.exact(generated.PlainActivity)
    plain_participant_var = query_session.exact(generated.Person)
    queried_plain_activity, queried_plain_participant = (
        query_session.select(plain_activity_var, plain_participant_var)
        .where(
            plain_activity_var.role(generated.PlainActivity.participant).links(
                plain_participant_var
            ),
            plain_participant_var.field(generated.Person.identifier).eq(
                generated.Identifier("person-1")
            ),
        )
        .one()
    )
    assert queried_plain_activity.iid == plain_activity.iid
    assert queried_plain_participant.iid == person.iid
    plain_activity_manager.delete(plain_activity)
    assert plain_activity_manager.get_by_iid(plain_activity.iid) is None

    matching_people = query_session.select(person_var).where(
        person_var.field(generated.Person.score).ge(generated.Score(3))
    )
    assert matching_people.count_by(person_var) == 1
    assert matching_people.exists_by(person_var) is True
    query_rows = matching_people.rows(limit=10)
    assert len(query_rows) == 1
    assert type(query_rows[0]) is generated.Person
    assert query_rows[0].iid == person.iid
    assert type(query_rows[0].score) is generated.Score
    assert query_rows[0].score.value == 3
    query_one = matching_people.one()
    assert type(query_one) is generated.Person
    assert query_one.iid == person.iid
    present_aliases = query_session.select(person_var).where(
        person_var.field(generated.Person.aliases).is_present()
    )
    assert [candidate.iid for candidate in present_aliases.rows(limit=10)] == [person.iid]
    assert (
        query_session.select(person_var).where(person_var.iid(person.iid)).one().iid == person.iid
    )
    assert [
        candidate.iid
        for candidate in query_session.select(person_var)
        .where(person_var.iid_in([person.iid]))
        .rows(limit=10)
    ] == [person.iid]
    missing_people = query_session.select(person_var).where(
        person_var.field(generated.Person.score).gt(generated.Score(3))
    )
    assert missing_people.count_by(person_var) == 0
    assert missing_people.exists_by(person_var) is False

    filtered_people = person_manager.filter(score__gte=generated.Score(3)).all()
    assert [candidate.iid for candidate in filtered_people] == [person.iid]
    assert [
        candidate.iid
        for candidate in person_manager.filter(
            score__in=[generated.Score(2), generated.Score(3)]
        ).all()
    ] == [person.iid]
    assert [candidate.iid for candidate in person_manager.filter(aliases__isnull=False).all()] == [
        person.iid
    ]
    assert [candidate.iid for candidate in person_manager.filter(iid__in=[person.iid]).all()] == [
        person.iid
    ]
    filtered_manager = person_manager.filter(score__gte=generated.Score(3))
    assert filtered_manager.first().iid == person.iid
    assert filtered_manager.count() == 1
    assert filtered_manager.exists() is True
    assert person_manager.filter(score__gt=generated.Score(3)).first() is None
    assert person_manager.filter(score__gt=generated.Score(3)).count() == 0
    assert person_manager.filter(score__gt=generated.Score(3)).exists() is False
    assert [candidate.iid for candidate in person_manager.filter(score__gte=3).all()] == [
        person.iid
    ]
    assert [
        candidate.iid for candidate in person_manager.filter(score__gte=generated.Score(3)).all()
    ] == [person.iid]
    assert [
        candidate.iid
        for candidate in person_manager.filter(**{"score__gte__eq": generated.ScoreGte(8)}).all()
    ] == [person.iid]
    generated_dunder = person_manager.filter(**{"foo__bar": generated.FooBar(7)}).all()
    assert [candidate.iid for candidate in generated_dunder] == [person.iid]
    with pytest.raises(TypeError, match="exact attribute wrapper"):
        person_manager.filter(score__gte=generated.Identifier("wrong-wrapper"))
    with pytest.raises(ValueError, match="unsupported generated manager lookup"):
        person_manager.filter(score__contains=generated.Score(3))
    with pytest.raises(TypeBridgeError) as unknown_lookup:
        person_manager.filter(score__iexact=generated.Score(3))
    assert unknown_lookup.value.code == "unknown_enum_value"
    kind_detail = unknown_lookup.value.details["kind"]
    assert isinstance(kind_detail, dict)
    assert kind_detail["value"] == "manager_lookup"

    stored_person = person_manager.get_by_iid(person.iid)
    assert type(stored_person) is generated.Person
    assert stored_person.iid == person.iid
    assert type(stored_person.identifier) is generated.Identifier
    assert stored_person.identifier.value == "person-1"
    assert type(stored_person.nickname) is generated.Nickname
    assert stored_person.nickname.value == "alice"
    assert type(stored_person.aliases) is tuple
    assert {alias.value for alias in stored_person.aliases} == {"alpha", "beta"}
    assert all(type(alias) is generated.Aliases for alias in stored_person.aliases)

    person.nickname = generated.Nickname("ada")
    assert person_manager.update(person).item is person
    updated_person = person_manager.get_by_iid(person.iid)
    assert type(updated_person) is generated.Person
    assert updated_person.nickname.value == "ada"

    batch_people = [
        _make_generated_person(generated, "person-2", 5),
        _make_generated_person(generated, "person-3", 7),
    ]
    assert person_manager.insert_many(batch_people).items == batch_people
    assert all(candidate.iid for candidate in batch_people)
    batch_iids = [candidate.iid for candidate in batch_people]
    assert {
        candidate.iid for candidate in person_manager.filter(aliases__isnull=True).all()
    } == set(batch_iids)
    missing_aliases = query_session.select(person_var).where(
        person_var.field(generated.Person.aliases).is_missing()
    )
    assert {candidate.iid for candidate in missing_aliases.rows(limit=10)} == set(batch_iids)
    assert [
        candidate.iid for candidate in person_manager.put_many(batch_people).items
    ] == batch_iids

    with clean_db.transaction("write") as transaction:
        transaction_person = _make_generated_person(generated, "person-4", 9)
        transaction_manager = generated.Person.manager(transaction)
        assert transaction_manager.insert(transaction_person).item is transaction_person

    rolled_back_person = _make_generated_person(generated, "person-rollback", 11)
    with pytest.raises(RuntimeError, match="generated rollback sentinel"):
        with clean_db.transaction("write") as transaction:
            rollback_manager = generated.Person.manager(transaction)
            assert rollback_manager.insert(rolled_back_person).item is rolled_back_person
            assert rollback_manager.get_by_iid(rolled_back_person.iid).iid == rolled_back_person.iid
            raise RuntimeError("generated rollback sentinel")
    assert (
        person_manager.filter(identifier=generated.Identifier("person-rollback")).exists() is False
    )

    with clean_db.transaction("read") as transaction:
        transaction_session = generated._adapters.blocking(generated.Person.query(transaction))
        transaction_person_var = transaction_session.exact(generated.Person)
        transaction_query = transaction_session.select(transaction_person_var).where(
            transaction_person_var.field(generated.Person.identifier).eq(
                generated.Identifier("person-4")
            )
        )
        assert transaction_query.count_by(transaction_person_var) == 1
        # Every terminal borrows the caller's transaction; none consumes it.
        transaction_page = transaction_query.page_by(
            transaction_person_var, limit=1, include_total=True
        )
        assert [candidate.iid for candidate in transaction_page] == [transaction_person.iid]
        assert transaction_page.total == 1
        assert transaction_query.exists_by(transaction_person_var) is True
        assert transaction_query.first().iid == transaction_person.iid

    assert person_manager.count() == 4
    all_people_query = query_session.select(person_var)
    sorted_people_query = all_people_query.sort(person_var.field(generated.Person.identifier).asc())
    assert sorted_people_query.first().iid == person.iid
    assert all_people_query.count() == 4
    assert all_people_query.exists() is True
    assert [
        candidate.identifier.value
        for candidate in sorted_people_query.rows(
            limit=2,
            offset=1,
        )
    ] == ["person-2", "person-3"]
    identifier_field = person_var.field(generated.Person.identifier)
    identifier_value = generated.Identifier("person-1")
    generated_expression = (
        identifier_field.starts_with(generated.Identifier("person-"))
        & identifier_field.contains(generated.Identifier("son-"))
        & identifier_field.ends_with(generated.Identifier("-1"))
        & identifier_field.like(generated.Identifier("^person-1$"))
        & ~identifier_field.ne(identifier_value)
        & (
            identifier_field.eq(identifier_value)
            | identifier_field.eq(generated.Identifier("does-not-exist"))
        )
    )
    expression_person = all_people_query.where(generated_expression).one()
    assert type(expression_person) is generated.Person
    assert expression_person.iid == person.iid
    same_person_var = query_session.exact(generated.Person)
    same_identifier_pair = (
        query_session.select(person_var, same_person_var)
        .where(
            identifier_field.eq(same_person_var.field(generated.Person.identifier)),
            identifier_field.eq(identifier_value),
        )
        .one()
    )
    assert tuple(candidate.iid for candidate in same_identifier_pair) == (person.iid, person.iid)
    cross_left = query_session.exact(generated.Person)
    cross_right = query_session.exact(generated.Person)
    cross_pair = (
        query_session.select(cross_left, cross_right)
        .allow_cross_join(cross_left, cross_right)
        .where(
            cross_left.field(generated.Person.identifier).eq(generated.Identifier("person-1")),
            cross_right.field(generated.Person.identifier).eq(generated.Identifier("person-2")),
        )
        .one()
    )
    assert tuple(candidate.iid for candidate in cross_pair) == (person.iid, batch_people[0].iid)
    score_field = person_var.field(generated.Person.score)
    direct_aggregate = all_people_query.reduce(
        generated.count(person_var),
        generated.sum_(score_field),
        generated.min_(score_field),
        generated.max_(score_field),
        generated.mean(score_field),
        generated.median(score_field),
        generated.std(score_field),
    )
    assert direct_aggregate[:6] == (4, 24, 3, 9, 6.0, 6.0)
    assert isinstance(direct_aggregate[6], float)
    direct_field_grouped = all_people_query.group_by(
        person_var.field(generated.Person.val_bool),
    ).reduce(
        generated.count(person_var),
        generated.sum_(score_field),
    )
    assert len(direct_field_grouped) == 1
    direct_field_group, direct_field_values = direct_field_grouped[0]
    assert type(direct_field_group) is generated.ValBool
    assert direct_field_group.value is True
    assert direct_field_values == (4, 24)
    direct_tuple_field_grouped = all_people_query.group_by(
        person_var.field(generated.Person.val_bool),
        score_field,
    ).reduce(
        generated.count(person_var),
        generated.sum_(score_field),
    )
    assert [
        (bool_group.value, score_group.value, values)
        for (bool_group, score_group), values in direct_tuple_field_grouped
    ] == [
        (True, 3, (1, 3)),
        (True, 5, (1, 5)),
        (True, 7, (1, 7)),
        (True, 9, (1, 9)),
    ]
    with pytest.raises(TypeBridgeError, match="reduce_input_domain") as non_numeric_reducer_error:
        all_people_query.reduce(
            generated.sum_(person_var.field(generated.Person.identifier)),
        )
    assert non_numeric_reducer_error.value.category == "invalid_plan"
    assert non_numeric_reducer_error.value.code == "reduce_input_domain"

    employee = generated.Employee(
        identifier=generated.Identifier("employee-1"),
        party_name=generated.PartyName("employee"),
        rank=generated.Rank(1),
    )
    manager = generated.Manager(
        identifier=generated.Identifier("manager-1"),
        manager_note=generated.ManagerNote("lead"),
        party_name=generated.PartyName("manager"),
        rank=generated.Rank(2),
    )
    generated.Employee.manager(clean_db).insert(employee)
    generated.Manager.manager(clean_db).insert(manager)
    party_var = query_session.subtypes(generated.Party)
    party_rows = (
        query_session.select(party_var)
        .sort(party_var.field(generated.Party.identifier).asc())
        .rows(
            limit=10,
        )
    )
    assert [type(candidate) for candidate in party_rows] == [
        generated.Employee,
        generated.Manager,
    ]
    assert [candidate.iid for candidate in party_rows] == [employee.iid, manager.iid]

    membership_manager = generated.Membership.manager(clean_db)
    membership = generated.Membership(member=person)
    assert membership_manager.insert(membership).item is membership
    assert membership.iid

    stored_membership = membership_manager.get_by_iid(membership.iid)
    assert type(stored_membership) is generated.Membership
    assert stored_membership.iid == membership.iid
    assert type(stored_membership.member) is generated.Person
    assert stored_membership.member.iid == person.iid

    membership_session = generated._adapters.blocking(generated.Membership.query(clean_db))
    membership_var = membership_session.exact(generated.Membership)
    # Membership is intentionally keyless. The shared plan contract permits
    # singular execution but rejects bounded-many windows without a stable key.
    queried_membership = membership_session.select(membership_var).one()
    assert type(queried_membership) is generated.Membership
    assert queried_membership.iid == membership.iid
    assert type(queried_membership.member) is generated.Person
    assert queried_membership.member.iid == person.iid

    robot_manager = generated.Robot.manager(clean_db)
    integer_key_values = (-42, 1, 100, 9999)
    robots = [
        generated.Robot(
            nickname=generated.Nickname("actor-robot") if value == -42 else None,
            robot_id=generated.RobotId(value),
            val_constrained=generated.ValConstrained(index + 1),
        )
        for index, value in enumerate(integer_key_values)
    ]
    assert robot_manager.insert_many(robots).items == robots
    assert robot_manager.count() == len(integer_key_values)
    for expected, value in zip(robots, integer_key_values, strict=True):
        integer_key_match = robot_manager.filter(robot_id=generated.RobotId(value))
        assert integer_key_match.count() == 1
        assert integer_key_match.first().iid == expected.iid
        assert integer_key_match.first().robot_id.value == value
    assert {
        candidate.robot_id.value
        for candidate in robot_manager.filter(
            robot_id__in=[generated.RobotId(-42), generated.RobotId(9999)]
        ).all()
    } == {-42, 9999}

    robot = robots[0]
    robot_membership = generated.Membership(member=robot)
    assert membership_manager.insert(robot_membership).item is robot_membership
    stored_robot_membership = membership_manager.get_by_iid(robot_membership.iid)
    assert type(stored_robot_membership) is generated.Membership
    assert type(stored_robot_membership.member) is generated.Robot
    assert stored_robot_membership.member.iid == robot.iid
    assert stored_robot_membership.member.robot_id.value == -42

    interaction_manager = generated.Interaction.manager(clean_db)
    robot_interaction = generated.Interaction(
        identifier=generated.Identifier("interaction-robot"),
        nickname=generated.Nickname("assist"),
        actor=robot,
        target=person,
    )
    person_interaction = generated.Interaction(
        identifier=generated.Identifier("interaction-person"),
        nickname=generated.Nickname("read"),
        actor=person,
        target=batch_people[0],
    )
    assert interaction_manager.insert_many([robot_interaction, person_interaction]).items == [
        robot_interaction,
        person_interaction,
    ]

    actor_var = query_session.subtypes(generated.Actor)
    interaction_var = query_session.exact(generated.Interaction)
    polymorphic_actor_rows = (
        query_session.select(interaction_var)
        .match(actor_var)
        .where(
            interaction_var.role(generated.Interaction.actor).links(actor_var),
            actor_var.field(generated.Actor.nickname).contains(generated.Nickname("a")),
        )
        .sort(interaction_var.field(generated.Interaction.identifier).asc())
        .rows(
            limit=10,
        )
    )
    assert {type(relation.actor) for relation in polymorphic_actor_rows} == {
        generated.Person,
        generated.Robot,
    }
    assert {relation.iid for relation in polymorphic_actor_rows} == {
        robot_interaction.iid,
        person_interaction.iid,
    }

    robot_var = query_session.exact(generated.Robot)
    target_var = query_session.exact(generated.Person)
    queried_robot_interaction, queried_robot, queried_target = (
        query_session.select(interaction_var, robot_var, target_var)
        .where(
            interaction_var.role(generated.Interaction.actor).links(robot_var),
            interaction_var.role(generated.Interaction.target).links(target_var),
            interaction_var.field(generated.Interaction.nickname).eq(generated.Nickname("assist")),
            robot_var.field(generated.Robot.robot_id).eq(generated.RobotId(-42)),
            robot_var.field(generated.Robot.val_constrained).lt(generated.ValConstrained(10)),
            target_var.field(generated.Person.identifier).eq(generated.Identifier("person-1")),
        )
        .one()
    )
    assert queried_robot_interaction.iid == robot_interaction.iid
    assert type(queried_robot) is generated.Robot
    assert queried_robot.iid == robot.iid
    assert queried_target.iid == person.iid

    person_actor_var = query_session.exact(generated.Person)
    queried_person_interaction, queried_person_actor = (
        query_session.select(interaction_var, person_actor_var)
        .where(
            interaction_var.role(generated.Interaction.actor).links(person_actor_var),
            interaction_var.field(generated.Interaction.nickname).eq(generated.Nickname("read")),
            person_actor_var.field(generated.Person.score).ge(generated.Score(3)),
        )
        .one()
    )
    assert queried_person_interaction.iid == person_interaction.iid
    assert queried_person_actor.iid == person.iid
    interaction_manager.delete(queried_person_interaction)
    assert interaction_manager.get_by_iid(person_interaction.iid) is None

    membership_manager.delete(robot_membership)
    assert membership_manager.get_by_iid(robot_membership.iid) is None
    robot_manager.delete(robot)
    assert robot_manager.get_by_iid(robot.iid) is None
    surviving_interaction = interaction_manager.get_by_iid(robot_interaction.iid)
    assert type(surviving_interaction) is generated.Interaction
    assert surviving_interaction.iid == robot_interaction.iid
    assert surviving_interaction.actor is None
    assert type(surviving_interaction.target) is generated.Person
    assert surviving_interaction.target.iid == person.iid
    interaction_manager.delete(surviving_interaction)
    assert interaction_manager.get_by_iid(robot_interaction.iid) is None
    assert robot_manager.delete_many(robots[1:]) == robots[1:]
    assert robot_manager.count() == 0

    employment_manager = generated.Employment.manager(clean_db)
    employment = generated.Employment(employee=person)
    assert employment_manager.insert(employment).item is employment
    assert employment.iid

    stored_employment = employment_manager.get_by_iid(employment.iid)
    assert type(stored_employment) is generated.Employment
    assert stored_employment.iid == employment.iid
    assert type(stored_employment.employee) is generated.Person
    assert stored_employment.employee.iid == person.iid
    assert not hasattr(stored_employment, "member")

    employment_session = generated._adapters.blocking(generated.Employment.query(clean_db))
    employment_var = employment_session.exact(generated.Employment)
    queried_employment = employment_session.select(employment_var).one()
    assert type(queried_employment) is generated.Employment
    assert queried_employment.iid == employment.iid
    assert type(queried_employment.employee) is generated.Person
    assert queried_employment.employee.iid == person.iid
    assert not hasattr(queried_employment, "member")

    membership_subtype_var = membership_session.subtypes(generated.Membership)
    membership_family = membership_session.select(membership_subtype_var)
    assert membership_family.count_by(membership_subtype_var) == 2
    queried_base_relation = membership_family.where(
        membership_subtype_var.iid(membership.iid)
    ).one()
    assert type(queried_base_relation) is generated.Membership
    assert queried_base_relation.member.iid == person.iid
    queried_subtype_relation = membership_family.where(
        membership_subtype_var.iid(employment.iid)
    ).one()
    assert type(queried_subtype_relation) is generated.Employment
    assert queried_subtype_relation.employee.iid == person.iid
    assert not hasattr(queried_subtype_relation, "member")

    aggregate_employment_var = query_session.exact(generated.Employment)
    direct_grouped_aggregate = (
        query_session.select(person_var)
        .match(aggregate_employment_var)
        .where(aggregate_employment_var.role(generated.Employment.employee).links(person_var))
        .group_by(aggregate_employment_var)
        .reduce(
            generated.count(person_var),
            generated.sum_(score_field),
        )
    )
    assert len(direct_grouped_aggregate) == 1
    direct_group, direct_group_values = direct_grouped_aggregate[0]
    assert type(direct_group) is generated.Employment
    assert direct_group.iid == employment.iid
    assert direct_group_values == (1, 3)

    network_manager = generated.NetworkLink.manager(clean_db)
    network = generated.NetworkLink(
        identifier=generated.Identifier("network-1"),
        nickname=generated.Nickname("primary"),
        origin=person,
        destination=batch_people[0],
        participant=[person, batch_people[0]],
    )
    assert network_manager.insert(network).item is network
    assert network.iid
    network_iid = network.iid
    assert network_manager.put(network).item is network
    assert network.iid == network_iid
    network.nickname = generated.Nickname("updated")
    assert network_manager.update(network).item is network
    stored_network = network_manager.get_by_iid(network_iid)
    assert type(stored_network) is generated.NetworkLink
    assert stored_network.nickname.value == "updated"
    filtered_networks = network_manager.filter(identifier=generated.Identifier("network-1"))
    assert [candidate.iid for candidate in filtered_networks.all()] == [network_iid]
    assert filtered_networks.first().iid == network_iid
    assert filtered_networks.count() == 1
    assert filtered_networks.exists() is True

    cross_type_entity_owners = generated.Identifier.owners(
        clean_db,
        "person-1",
        kind="entity",
    )
    assert [type(candidate) for candidate in cross_type_entity_owners] == [generated.Person]
    assert [candidate.iid for candidate in cross_type_entity_owners] == [person.iid]
    assert {
        candidate.iid
        for candidate in generated.Identifier.owners(
            clean_db,
            "person-",
            kind="entity",
            lookup="startswith",
        )
    } == {person.iid, *batch_iids, transaction_person.iid}
    party_attribute_owners = generated.Party.has(
        clean_db,
        generated.Identifier,
        lookup="present",
    )
    with pytest.raises(TypeBridgeError) as unknown_owner_lookup:
        generated.Party.has(clean_db, generated.Identifier, lookup="like")  # pyright: ignore[reportArgumentType]
    kind_detail = unknown_owner_lookup.value.details["kind"]
    assert isinstance(kind_detail, dict)
    assert kind_detail["value"] == "owner_lookup"
    assert [type(candidate) for candidate in party_attribute_owners] == [
        generated.Employee,
        generated.Manager,
    ]
    assert {candidate.iid for candidate in party_attribute_owners} == {
        employee.iid,
        manager.iid,
    }
    narrowed_person_owners = generated.Person.has(
        clean_db,
        generated.Identifier,
        generated.Identifier("person-1"),
    )
    assert [candidate.iid for candidate in narrowed_person_owners] == [person.iid]
    relation_attribute_owners = generated.Identifier.owners(
        clean_db,
        generated.Identifier("network-1"),
        kind="relation",
    )
    assert [type(candidate) for candidate in relation_attribute_owners] == [generated.NetworkLink]
    assert [candidate.iid for candidate in relation_attribute_owners] == [network_iid]
    assert relation_attribute_owners[0].origin.iid == person.iid
    assert relation_attribute_owners[0].destination.iid == batch_people[0].iid

    network_session = generated._adapters.blocking(generated.NetworkLink.query(clean_db))
    network_var = network_session.exact(generated.NetworkLink)
    queried_network = (
        network_session.select(network_var)
        .where(
            network_var.iid(network_iid),
            network_var.field(generated.NetworkLink.nickname).is_present(),
        )
        .one()
    )
    assert type(queried_network) is generated.NetworkLink
    assert queried_network.iid == network_iid
    participant_var = network_session.exact(generated.Person)
    participant = network_var.role(generated.NetworkLink.participant).links(participant_var)
    network_rows = (
        network_session.select(network_var)
        .sort(network_var.field(generated.NetworkLink.identifier).asc())
        .rows(
            limit=10,
        )
    )
    assert [candidate.iid for candidate in network_rows] == [network.iid]

    reachable_source = network_session.exact(generated.Person)
    reachable_target = network_session.exact(generated.Person)
    reachable = network_session.reachable(
        reachable_source,
        reachable_target,
        generated.NetworkLink,
        generated.NetworkLink.origin,
        generated.NetworkLink.destination,
        min_depth=1,
        max_depth=1,
    )
    reachable_pair = (
        network_session.select(reachable_source, reachable_target)
        .where(
            reachable,
            reachable_source.field(generated.Person.identifier).eq(
                generated.Identifier("person-1")
            ),
            reachable_target.field(generated.Person.identifier).eq(
                generated.Identifier("person-2")
            ),
        )
        .one()
    )
    assert tuple(candidate.iid for candidate in reachable_pair) == (
        person.iid,
        batch_people[0].iid,
    )

    network_row = make_dataclass(
        "NetworkRow",
        [
            ("network", generated.NetworkLink),
            ("participants", tuple[generated.Person, ...]),
        ],
        frozen=True,
        slots=True,
    )
    network_page = (
        network_session.query_as(
            network_row,
            network=network_var,
            participants=participant_var.collect()
            .distinct()
            .sort(participant_var.field(generated.Person.identifier).asc()),
        )
        .where(participant)
        .sort(network_var.field(generated.NetworkLink.identifier).asc())
        .page_by(
            network_var,
            limit=10,
            include_total=True,
        )
    )
    assert network_page.total == 1
    assert len(network_page.items) == 1
    named_network = network_page.items[0]
    assert type(named_network) is network_row
    assert type(named_network.network) is generated.NetworkLink
    assert named_network.network.iid == network.iid
    assert len(named_network.participants) == 2
    assert all(type(candidate) is generated.Person for candidate in named_network.participants)
    assert tuple(candidate.iid for candidate in named_network.participants) == (
        person.iid,
        batch_people[0].iid,
    )

    event_manager = generated.Event.manager(clean_db)
    event = generated.Event(subject=person)
    assert event_manager.insert(event).item is event
    assert event.iid
    assert type(event_manager.get_by_iid(event.iid)) is generated.Event

    container_manager = generated.Container.manager(clean_db)
    container = generated.Container(item=[generated.EventRef(event.iid)])
    assert container_manager.insert(container).item is container
    assert container.iid

    stored_container = container_manager.get_by_iid(container.iid)
    assert type(stored_container) is generated.Container
    assert stored_container.iid == container.iid
    assert type(stored_container.item) is tuple
    assert len(stored_container.item) == 1
    stored_event = stored_container.item[0]
    assert type(stored_event) is generated.EventRef
    assert not isinstance(stored_event, generated.Event)
    assert stored_event.iid == event.iid

    container_session = generated._adapters.blocking(generated.Container.query(clean_db))
    container_var = container_session.exact(generated.Container)
    queried_container = container_session.select(container_var).one()
    assert type(queried_container) is generated.Container
    assert queried_container.iid == container.iid
    assert type(queried_container.item) is tuple
    assert len(queried_container.item) == 1
    assert type(queried_container.item[0]) is generated.EventRef
    assert queried_container.item[0].iid == event.iid

    generated_file = generated.__file__
    assert generated_file is not None
    generated_path = Path(generated_file).resolve()
    authority = generated_path.parents[2].joinpath("schema-authority.json").read_bytes()
    remote_port = _free_port()
    supplied_server = os.environ.get("TYPE_BRIDGE_SMOKE_SERVER")
    if supplied_server is None:
        server_command = [
            "cargo",
            "run",
            "--quiet",
            "-p",
            "type-bridge-server",
            "--example",
            "staged_smoke_server",
        ]
        server_cwd = CORE
    else:
        server_path = Path(supplied_server).resolve()
        if not server_path.is_file() or server_path.is_symlink():
            raise AssertionError(f"supplied V2 smoke server is invalid: {server_path}")
        server_command = [str(server_path)]
        server_cwd = ROOT
    server = subprocess.Popen(
        server_command,
        cwd=server_cwd,
        env={
            **os.environ,
            "SMOKE_TYPEDB_ADDRESS": clean_db.address,
            "SMOKE_TYPEDB_USERNAME": clean_db.username or "admin",
            "SMOKE_TYPEDB_PASSWORD": clean_db.password or "password",
            "SMOKE_TYPEDB_HTTP_PORT": str(clean_db.http_port),
            "SMOKE_DATABASE": clean_db.database_name,
            "SMOKE_AUTHORITY_B64": base64.b64encode(authority).decode(),
            "SMOKE_PORT": str(remote_port),
            "SMOKE_ALLOW_STAGED_WRITES": "true",
        },
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        _wait_for_port(remote_port, server, timeout=300)
        with urllib_request.urlopen(
            f"http://127.0.0.1:{remote_port}/v3/capabilities",
            timeout=30,
        ) as response:
            advertisement = response.read()

        remote_requests: list[bytes] = []

        async def exchange(request: bytes) -> bytes:
            remote_requests.append(request)
            capture = getattr(exchange, "_plan_witness", None)
            if capture is not None:
                capture.exchange(request)

            def post() -> bytes:
                http_request = urllib_request.Request(
                    f"http://127.0.0.1:{remote_port}/v3/staged",
                    data=request,
                    headers={"content-type": "application/json"},
                    method="POST",
                )
                with urllib_request.urlopen(http_request, timeout=30) as response:
                    return response.read()

            reply = await asyncio.to_thread(post)
            _capture_v2_exchange(request, reply, advertisement)
            return reply

        remote_session = generated.QuerySession(
            generated.ExchangeConnection(advertisement, exchange),
            resources=_REMOTE_RESOURCES,
        )
        remote_person = remote_session.exact(generated.Person)
        remote_people = remote_session.select(remote_person).where(
            remote_person.field(generated.Person.identifier).eq(generated.Identifier("person-1"))
        )
        ordered_remote_people = remote_people.sort(
            remote_person.field(generated.Person.identifier).asc()
        )
        if os.environ.get("TYPE_BRIDGE_CAPTURE_DIRECTORY") is not None:
            capture_party = remote_session.subtypes(generated.Party)
            capture_parties = asyncio.run(
                remote_session.select(capture_party)
                .sort(capture_party.field(generated.Party.identifier).asc())
                .rows(limit=10)
            )
            assert [type(value) for value in capture_parties] == [
                generated.Employee,
                generated.Manager,
            ]
            capture_page = asyncio.run(
                ordered_remote_people.page_by(
                    remote_person,
                    limit=1,
                    include_total=False,
                )
            )
            assert capture_page.total is None
            assert len(capture_page.items) == 1
        remote_person_one = asyncio.run(remote_people.one())
        assert type(remote_person_one) is generated.Person
        assert remote_person_one.iid == person.iid
        remote_person_first = asyncio.run(ordered_remote_people.first())
        assert type(remote_person_first) is generated.Person
        assert remote_person_first.iid == person.iid
        remote_present_aliases = asyncio.run(
            remote_session.select(remote_person)
            .where(remote_person.field(generated.Person.aliases).is_present())
            .sort(remote_person.field(generated.Person.identifier).asc())
            .rows(
                limit=10,
            )
        )
        assert [candidate.iid for candidate in remote_present_aliases] == [person.iid]
        remote_missing_aliases = asyncio.run(
            remote_session.select(remote_person)
            .where(remote_person.field(generated.Person.aliases).is_missing())
            .sort(remote_person.field(generated.Person.identifier).asc())
            .rows(
                limit=10,
            )
        )
        assert {candidate.iid for candidate in remote_missing_aliases} == {
            *batch_iids,
            transaction_person.iid,
        }
        assert (
            asyncio.run(
                remote_session.select(remote_person).where(remote_person.iid(person.iid)).one()
            ).iid
            == person.iid
        )
        remote_iid_set = asyncio.run(
            remote_session.select(remote_person)
            .where(remote_person.iid_in((person.iid, batch_people[0].iid)))
            .sort(remote_person.field(generated.Person.identifier).asc())
            .rows(
                limit=10,
            )
        )
        assert [candidate.iid for candidate in remote_iid_set] == [
            person.iid,
            batch_people[0].iid,
        ]
        remote_network = remote_session.exact(generated.NetworkLink)
        remote_network_one = asyncio.run(
            remote_session.select(remote_network)
            .where(
                remote_network.iid(network_iid),
                remote_network.field(generated.NetworkLink.nickname).is_present(),
            )
            .one()
        )
        assert type(remote_network_one) is generated.NetworkLink
        assert remote_network_one.iid == network_iid
        remote_person_rows = asyncio.run(
            ordered_remote_people.rows(
                limit=10,
            )
        )
        assert [candidate.iid for candidate in remote_person_rows] == [person.iid]
        remote_person_page = asyncio.run(
            ordered_remote_people.page_by(
                remote_person,
                limit=10,
                include_total=True,
            )
        )
        assert [candidate.iid for candidate in remote_person_page.items] == [person.iid]
        assert remote_person_page.total == 1
        assert asyncio.run(remote_people.count_by(remote_person)) == 1
        assert asyncio.run(remote_people.exists_by(remote_person)) is True

        remote_party = remote_session.subtypes(generated.Party)
        remote_party_rows = asyncio.run(
            remote_session.select(remote_party)
            .sort(remote_party.field(generated.Party.identifier).asc())
            .rows(
                limit=10,
            )
        )
        assert [type(candidate) for candidate in remote_party_rows] == [
            generated.Employee,
            generated.Manager,
        ]
        assert [candidate.iid for candidate in remote_party_rows] == [employee.iid, manager.iid]

        remote_all_people = remote_session.select(remote_person)
        remote_score_field = remote_person.field(generated.Person.score)
        requests_before_reduction = len(remote_requests)
        remote_aggregate = asyncio.run(
            remote_all_people.reduce(
                generated.count(remote_person),
                generated.sum_(remote_score_field),
                generated.min_(remote_score_field),
                generated.max_(remote_score_field),
                generated.mean(remote_score_field),
                generated.median(remote_score_field),
                generated.std(remote_score_field),
            )
        )
        assert remote_aggregate[:6] == direct_aggregate[:6]
        assert isinstance(remote_aggregate[6], float)
        assert len(remote_requests) == requests_before_reduction + 1

        remote_field_grouped = asyncio.run(
            remote_all_people.group_by(
                remote_person.field(generated.Person.val_bool),
            ).reduce(
                generated.count(remote_person),
                generated.sum_(remote_score_field),
            )
        )
        assert [(group.value, values) for group, values in remote_field_grouped] == [
            (group.value, values) for group, values in direct_field_grouped
        ]

        remote_tuple_field_grouped = asyncio.run(
            remote_all_people.group_by(
                remote_person.field(generated.Person.val_bool),
                remote_score_field,
            ).reduce(
                generated.count(remote_person),
                generated.sum_(remote_score_field),
            )
        )
        assert [
            (bool_group.value, score_group.value, values)
            for (bool_group, score_group), values in remote_tuple_field_grouped
        ] == [
            (bool_group.value, score_group.value, values)
            for (bool_group, score_group), values in direct_tuple_field_grouped
        ]

        remote_employment = remote_session.exact(generated.Employment)
        remote_person_employment = remote_session.select(
            remote_person,
            remote_employment,
        ).where(remote_employment.role(generated.Employment.employee).links(remote_person))
        remote_person_value, remote_employment_value = asyncio.run(remote_person_employment.one())
        assert type(remote_person_value) is generated.Person
        assert remote_person_value.iid == person.iid
        assert type(remote_employment_value) is generated.Employment
        assert remote_employment_value.iid == employment.iid
        requests_before_grouped_reduction = len(remote_requests)
        remote_grouped_aggregate = asyncio.run(
            remote_session.select(remote_person)
            .match(remote_employment)
            .where(remote_employment.role(generated.Employment.employee).links(remote_person))
            .group_by(remote_employment)
            .reduce(
                generated.count(remote_person),
                generated.sum_(remote_score_field),
            )
        )
        assert len(remote_grouped_aggregate) == 1
        remote_group, remote_group_values = remote_grouped_aggregate[0]
        assert type(remote_group) is generated.Employment
        assert remote_group.iid == direct_group.iid
        assert remote_group_values == direct_group_values
        assert len(remote_requests) == requests_before_grouped_reduction + 1

        remote_network = remote_session.exact(generated.NetworkLink)
        remote_participant = remote_session.exact(generated.Person)
        remote_network_page = asyncio.run(
            remote_session.query_as(
                network_row,
                network=remote_network,
                participants=remote_participant.collect()
                .distinct()
                .sort(remote_participant.field(generated.Person.identifier).asc()),
            )
            .where(remote_network.role(generated.NetworkLink.participant).links(remote_participant))
            .sort(remote_network.field(generated.NetworkLink.identifier).asc())
            .page_by(
                remote_network,
                limit=10,
                include_total=True,
            )
        )
        assert remote_network_page.total == network_page.total
        assert len(remote_network_page.items) == len(network_page.items)
        remote_named_network = remote_network_page.items[0]
        assert type(remote_named_network) is network_row
        assert type(remote_named_network.network) is generated.NetworkLink
        assert remote_named_network.network.iid == named_network.network.iid
        assert tuple(value.iid for value in remote_named_network.participants) == tuple(
            value.iid for value in named_network.participants
        )
        assert all(type(value) is generated.Person for value in remote_named_network.participants)

        remote_source = remote_session.exact(generated.Person)
        remote_target = remote_session.exact(generated.Person)
        remote_reachable = remote_session.reachable(
            remote_source,
            remote_target,
            generated.NetworkLink,
            generated.NetworkLink.origin,
            generated.NetworkLink.destination,
            min_depth=1,
            max_depth=1,
        )
        remote_reachable_pair = asyncio.run(
            remote_session.select(remote_source, remote_target)
            .where(
                remote_reachable,
                remote_source.field(generated.Person.identifier).eq(
                    generated.Identifier("person-1")
                ),
                remote_target.field(generated.Person.identifier).eq(
                    generated.Identifier("person-2")
                ),
            )
            .one()
        )
        assert tuple(candidate.iid for candidate in remote_reachable_pair) == tuple(
            candidate.iid for candidate in reachable_pair
        )
        remote_cross_left = remote_session.exact(generated.Person)
        remote_cross_right = remote_session.exact(generated.Person)
        remote_cross_pair = asyncio.run(
            remote_session.select(remote_cross_left, remote_cross_right)
            .allow_cross_join(remote_cross_left, remote_cross_right)
            .where(
                remote_cross_left.field(generated.Person.identifier).eq(
                    generated.Identifier("person-1")
                ),
                remote_cross_right.field(generated.Person.identifier).eq(
                    generated.Identifier("person-2")
                ),
            )
            .one()
        )
        assert tuple(candidate.iid for candidate in remote_cross_pair) == tuple(
            candidate.iid for candidate in cross_pair
        )

        # One program under the direct database, the built-in proxy route,
        # and a caller exchange: only the connection object differs.
        requests_before_program = len(remote_requests)
        program_results = [
            asyncio.run(_one_program(generated, connection))
            for connection in (
                clean_db,
                generated.connect_proxy(f"http://127.0.0.1:{remote_port}"),
                generated.ExchangeConnection(advertisement, exchange),
            )
        ]
        assert program_results[0]["one"] == person.iid
        limit_refusal = program_results[0]["limit_refusal"]
        assert isinstance(limit_refusal, tuple)
        assert limit_refusal[0] == "resource_limit"
        assert program_results[1] == program_results[0]
        assert program_results[2] == program_results[0]
        assert len(remote_requests) - requests_before_program == 10

        # Staged typed terminals share the write snapshot and survive their session.
        Plan = generated._adapters.Plan
        Pending = generated._adapters.Pending

        proxy = generated.connect_proxy(f"http://127.0.0.1:{remote_port}")
        for key, transaction in (
            (27004051, clean_db.staged_transaction(commit_on_exit=False)),
            (27004052, proxy.transaction(commit_on_exit=False)),
        ):
            with Plan():
                created = generated.Robot.insert(robot_id=key, val_constrained=7)
            transaction.stage(created)
            session = generated.Robot.query(transaction)
            root = session.exact(generated.Robot)
            query = session.select(root).where(
                root.field(generated.Robot.robot_id).eq(generated.RobotId(key))
            )
            pending = asyncio.run(query.one())
            rows = asyncio.run(query.sort(root.field(generated.Robot.robot_id).asc()).rows(limit=2))
            first = asyncio.run(query.sort(root.field(generated.Robot.robot_id).asc()).first())
            page = asyncio.run(
                query.sort(root.field(generated.Robot.robot_id).asc()).page_by(
                    root,
                    limit=2,
                    include_total=True,
                )
            )
            count = asyncio.run(query.count_by(root))
            exists = asyncio.run(query.exists_by(root))
            reduced = asyncio.run(query.reduce(generated.count(root)))
            grouped = asyncio.run(
                query.group_by(root.field(generated.Robot.robot_id)).reduce(generated.count(root))
            )
            assert isinstance(pending, Pending)
            with pytest.raises(TypeBridgeError, match="transaction_not_committed"):
                pending.result()
            session.close()
            del query, session
            transaction.commit()
            result = pending.result()
            assert type(result) is generated.Robot
            assert result.robot_id.value == key
            assert rows.result()[0].iid == result.iid
            assert first.result().iid == result.iid
            assert page.result().total == 1
            assert count.result() == 1
            assert exists.result() is True
            assert reduced.result() == (1,)
            groups = grouped.result()
            assert len(groups) == 1
            assert type(groups[0][0]) is generated.RobotId
            assert groups[0][0].value == key
            assert groups[0][1] == (1,)
            transaction.close()
            generated.Robot.manager(clean_db).delete(result)

        # A proxy connection's answer ceiling binds a session that asks for
        # the defaults, and refuses as a session asking for the same budget.
        ceiling = QueryExecutionResourceLimits(role_players=0)
        for ceilinged in (
            generated.connect_proxy(f"http://127.0.0.1:{remote_port}", answer_limits=ceiling),
            generated.ExchangeConnection(advertisement, exchange, answer_limits=ceiling),
        ):
            ceiling_session = generated.QuerySession(ceilinged)
            ceiling_employment = ceiling_session.exact(generated.Employment)
            with pytest.raises(TypeBridgeError) as ceiling_refusal:
                asyncio.run(ceiling_session.select(ceiling_employment).one())
            ceiling_session.close()
            assert (
                ceiling_refusal.value.category,
                ceiling_refusal.value.code,
                ceiling_refusal.value.path,
                ceiling_refusal.value.details,
            ) == program_results[0]["limit_refusal"]

        if sdk_queries_catalog is not None and sdk_queries_journey is not None:
            assert sdk_queries_proof_observations is not None
            sdk_queries_results = _run_sdk_queries_journey(
                generated,
                clean_db,
                remote_session,
                remote_requests,
                advertisement,
                exchange,
                sdk_queries_catalog,
                sdk_queries_journey,
                sdk_queries_proof_observations,
            )
        if (capture_directory := os.environ.get("TYPE_BRIDGE_CAPTURE_DIRECTORY")) is not None:
            for name in ["page-with-total", "page-without-total", "abstract-party"]:
                assert (Path(capture_directory) / name / "reply.json").is_file()
    finally:
        server.terminate()
        try:
            server.wait(timeout=30)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=30)

    relation_batch = [
        generated.NetworkLink(
            identifier=generated.Identifier("network-2"),
            origin=batch_people[0],
            destination=batch_people[1],
            participant=[batch_people[0], batch_people[1]],
        ),
        generated.NetworkLink(
            identifier=generated.Identifier("network-3"),
            origin=batch_people[1],
            destination=person,
            participant=[batch_people[1], person],
        ),
    ]
    assert network_manager.insert_many(relation_batch).items == relation_batch
    relation_batch_iids = [candidate.iid for candidate in relation_batch]
    assert all(relation_batch_iids)
    assert [candidate.iid for candidate in network_manager.put_many(relation_batch).items] == (
        relation_batch_iids
    )
    for relation in relation_batch:
        network_manager.delete(relation)
        assert network_manager.get_by_iid(relation.iid) is None

    membership_manager.delete(membership)
    assert membership_manager.get_by_iid(membership.iid) is None
    network_manager.delete(network)
    assert network_manager.get_by_iid(network.iid) is None
    person_manager.delete(transaction_person)
    assert person_manager.get_by_iid(transaction_person.iid) is None

    if sdk_queries_report_path is not None:
        assert sdk_queries_catalog_raw is not None
        assert sdk_queries_catalog is not None
        assert sdk_queries_journey_raw is not None
        assert sdk_queries_results is not None
        _publish_sdk_report(
            sdk_queries_report_path,
            _sdk_queries_report(
                generated,
                sdk_queries_identity,
                sdk_queries_catalog_raw,
                sdk_queries_catalog,
                sdk_queries_journey_raw,
                sdk_queries_results,
            ),
        )


def test_generated_direct_terminals_run_under_the_connection_answer_ceiling(
    clean_db: Database,
    generated_package: ModuleType,
) -> None:
    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    clean_db.execute_query(
        "insert $a isa counter, has counter_value 1; $b isa counter, has counter_value 2;",
        transaction_type="write",
    )
    projection = generated.Counter.__runtime_projection__
    tls_root_ca = os.getenv("TYPEDB_TLS_ROOT_CA")

    def connect(answer_limits: QueryExecutionResourceLimits | None) -> Any:
        return projection.connect_direct(
            clean_db.address,
            clean_db.database_name,
            clean_db.username or "admin",
            clean_db.password or "password",
            clean_db.http_port,
            tls_mode="disabled" if tls_root_ca is None else "custom_root",
            tls_root_ca=tls_root_ca,
            answer_limits=answer_limits,
        )

    # The session asks for every default; each connection allows less.
    session = projection.match_session_with_resources(
        QueryExecutionResourceLimits(), QueryCancellation()
    )
    counter = session.exact("counter")
    query = session.query(session.positional([counter.one()]))

    unbounded = connect(None)
    assert query.execute_count_by_owned(unbounded, counter).count_value() == 2
    unbounded.close()

    # A zero timeout ceiling means no deadline, not an expired one.
    no_deadline = connect(QueryExecutionResourceLimits(timeout_milliseconds=0))
    transaction = no_deadline.transaction("read")
    try:
        for terminal in (
            lambda: query.execute_count_by_owned(no_deadline, counter),
            lambda: query.execute_count_by_borrowed(transaction, counter),
        ):
            assert terminal().count_value() == 2
    finally:
        transaction.close()
        no_deadline.close()

    # A one-item ceiling refuses exactly as a session asking for one item.
    unbounded = connect(None)
    asking = projection.match_session_with_resources(
        QueryExecutionResourceLimits(items=1), QueryCancellation()
    )
    asked_counter = asking.exact("counter")
    asked = asking.query(asking.positional([asked_counter.one()]))
    with pytest.raises(TypeBridgeError) as session_refusal:
        asked.execute_fetch_rows_owned(unbounded, [], 0, 10, "bounded_many")
    unbounded.close()
    one_item = connect(QueryExecutionResourceLimits(items=1))
    with pytest.raises(TypeBridgeError) as ceiling_refusal:
        query.execute_fetch_rows_owned(one_item, [], 0, 10, "bounded_many")
    one_item.close()
    assert (ceiling_refusal.value.category, ceiling_refusal.value.code) == (
        session_refusal.value.category,
        session_refusal.value.code,
    )


def test_generated_raw_pair_live(
    clean_db: Database, generated_package: ModuleType, tmp_path: Path
) -> None:
    from typedb.driver import TransactionType as DriverTransactionType

    generated = generated_package
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(), "schema")
    answer = clean_db.execute_query("define entity raw-atomic; entity raw-oracle;", "schema")
    assert answer["answerType"] == "ok"
    assert answer["queryType"] == "schema"

    def driver_documents(query: str, kind: DriverTransactionType) -> list[dict[str, Any]]:
        tx = clean_db.driver.transaction(clean_db.database_name, kind)
        try:
            documents = list(tx.query(query).resolve().as_concept_documents())
            if kind == DriverTransactionType.WRITE:
                tx.commit()
            return documents
        finally:
            tx.close()

    insert = "insert $x isa raw-oracle; fetch { 'value': 7 };"
    driver_insert = driver_documents(insert, DriverTransactionType.WRITE)
    assert clean_db.execute_query(insert, "write")["answers"] == driver_insert
    fetch = "match $x isa raw-oracle; fetch { 'value': 7 };"
    driver_fetch = driver_documents(fetch, DriverTransactionType.READ)
    assert clean_db.execute_query(fetch)["answers"] == driver_fetch
    fetch_atomic = "match $x isa raw-atomic; fetch { 'value': 1 };"
    with clean_db.raw_transaction("write") as tx:
        tx.execute_query("insert $x isa raw-atomic;")
        tx.execute_query("insert $x isa raw-atomic;")
        answers = tx.execute_query(fetch_atomic)["answers"]
        assert isinstance(answers, list) and len(answers) == 2
        tx.rollback()
    assert clean_db.execute_query(fetch_atomic)["answers"] == []
    with pytest.raises(RuntimeError, match="rollback context"):
        with clean_db.raw_transaction("write") as tx:
            tx.execute_query("insert $x isa raw-atomic;")
            raise RuntimeError("rollback context")
    assert clean_db.execute_query(fetch_atomic)["answers"] == []
    with clean_db.raw_transaction("write", commit_on_exit=False) as tx:
        tx.execute_query("insert $x isa raw-atomic;")
    assert clean_db.execute_query(fetch_atomic)["answers"] == []

    assert generated.__file__ is not None
    authority = (
        Path(generated.__file__).resolve().parents[2].joinpath("schema-authority.json").read_bytes()
    )
    supplied_server = os.environ.get("TYPE_BRIDGE_SMOKE_SERVER")
    command = (
        [supplied_server]
        if supplied_server
        else [
            "cargo",
            "run",
            "--quiet",
            "-p",
            "type-bridge-server",
            "--example",
            "staged_smoke_server",
        ]
    )
    port = _free_port()
    for enabled in (True, False):
        trace = tmp_path / f"raw-{enabled}.jsonl"
        with (tmp_path / f"raw-{enabled}.log").open("w+") as log:
            server = subprocess.Popen(
                command,
                cwd=ROOT if supplied_server else CORE,
                env={
                    **os.environ,
                    "SMOKE_TYPEDB_ADDRESS": clean_db.address,
                    "SMOKE_TYPEDB_USERNAME": clean_db.username or "admin",
                    "SMOKE_TYPEDB_PASSWORD": clean_db.password or "password",
                    "SMOKE_TYPEDB_HTTP_PORT": str(clean_db.http_port),
                    "SMOKE_DATABASE": clean_db.database_name,
                    "SMOKE_AUTHORITY_B64": base64.b64encode(authority).decode(),
                    "SMOKE_PORT": str(port),
                    "SMOKE_ALLOW_STAGED_WRITES": "true",
                    "SMOKE_ALLOW_RAW": str(enabled).lower(),
                    "SMOKE_TRACE_FILE": str(trace),
                },
                stdout=log,
                stderr=log,
            )
            try:
                _wait_for_port(port, server, 300)
                proxy = generated.connect_proxy(f"http://127.0.0.1:{port}")
                if not enabled:
                    for kind in ("read", "write", "schema"):
                        with pytest.raises(RawQueryError) as refused:
                            proxy.execute_query("unchecked text", kind)
                        assert refused.value.code == "raw_disabled"
                        with proxy.raw_transaction(kind) as tx:
                            with pytest.raises(RawQueryError) as refused:
                                tx.execute_query("unchecked text")
                            assert refused.value.code == "raw_disabled"
                            tx.close()
                    continue
                assert proxy.execute_query(fetch)["answers"] == driver_fetch
                assert proxy.execute_query(insert, "write")["answers"] == driver_insert
                assert (
                    proxy.execute_query("define entity raw-schema-proxy;", "schema")["queryType"]
                    == "schema"
                )

                def requests() -> int:
                    return sum(
                        json.loads(line)["event"] == "raw_request"
                        for line in trace.read_text().splitlines()
                    )

                before = requests()
                with proxy.raw_transaction("write") as tx:
                    tx.execute_query("insert $x isa raw-atomic;")
                    assert requests() == before + 1
                    with pytest.raises(RawQueryError) as refused:
                        tx.execute_query("insert $x isa raw-atomic;")
                    assert refused.value.code == "raw_transaction_single_query"
                    tx.commit()
                    with pytest.raises(RawQueryError) as refused:
                        tx.rollback()
                    assert refused.value.code == "raw_transaction_already_committed"
                assert requests() == before + 1
                answers = clean_db.execute_query(fetch_atomic)["answers"]
                assert isinstance(answers, list) and len(answers) == 1
                with proxy.raw_transaction("read") as tx:
                    tx.execute_query(fetch_atomic)
                    tx.commit()
                    tx.rollback()
            except BaseException:
                log.seek(0)
                print(log.read())
                raise
            finally:
                server.terminate()
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait(timeout=10)
