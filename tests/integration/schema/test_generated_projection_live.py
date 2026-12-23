"""Live TypeDB smoke for the Phase 3 generated Python runtime projection."""

from __future__ import annotations

import asyncio
import base64
import functools
import hashlib
import importlib
import importlib.util
import itertools
import json
import logging
import math
import os
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import time
from collections import Counter
from collections.abc import Awaitable, Callable, Iterator, Mapping, Sequence
from contextlib import ExitStack, contextmanager
from dataclasses import make_dataclass
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from functools import partial
from importlib.resources import files
from pathlib import Path
from types import ModuleType
from typing import Any, Protocol, cast
from urllib import request as urllib_request

import pytest
from type_bridge_core import (
    JsonValue,
    QueryCancellation,
    QueryExecutionResourceLimits,
    QueryLimits,
    TypeBridgeError,
    _StepProgram,
)

from type_bridge import Database, Iid, RawQueryError, debug, model_values
from type_bridge._native import core_database_for
from type_bridge.migration import MigrationTransaction
from type_bridge.session import TransactionContext
from type_bridge.steps import AsyncStepConnection, StepConnection
from type_bridge.typedb_driver import TransactionType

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
# workspaces and the default TypeDB image use TypeDB 3.16.0-rc1.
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
    expected: dict[str, object],
    observed: dict[tuple[str, str], dict[str, object]],
) -> list[dict[str, object]]:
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
    # The lane answers what the journey expects even when no report is asked for.
    _, journey = _load_json_object(SDK_MODELS_JOURNEY)
    expected = _python_expected_observations(journey)
    for (observation_ref, _), observation in observations.items():
        assert observation == expected[observation_ref]
    raw_path = os.environ.get("TYPE_BRIDGE_SDK_MODELS_PYTHON_SUPPLEMENT")
    if raw_path is None:
        return
    identity = _requested_sdk_profile("models", _generated_profile(generated), detected)
    semantic_fingerprint, projection_fingerprint = _sdk_python_fingerprints(identity, generated)
    results = [
        {
            "observation_ref": observation_ref,
            "proof_kind": proof_kind,
            "outcome": "passed",
            "observation": observation,
        }
        for (observation_ref, proof_kind), observation in sorted(observations.items())
    ]
    assert len(results) == 7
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


def _sdk_queries_cardinality_diagnostic(error: TypeBridgeError) -> dict[str, object]:
    message = error.message
    path = error.path
    details = error.details
    actual = details.get("actual")
    assert isinstance(actual, dict)
    actual_value = actual.get("value")
    assert isinstance(actual_value, int)
    serialized = json.dumps(
        {"message": message, "path": path, "details": details},
        sort_keys=True,
    )
    return {
        "category": error.category,
        "code": error.code,
        "message": message,
        "path": list(path),
        # The error form's integers are decimal strings; Python makes them ints.
        "details": {"actual": {"kind": actual.get("kind"), "value": str(actual_value)}},
        "redacted": all(
            secret not in serialized
            for secret in ("query-ada", "query-dana", "localhost", "password")
        ),
    }


def _sdk_queries_resource_limits(
    m: ModuleType, db: StepConnection, membership: Iid
) -> dict[str, object]:
    assert m.QueryExecutionResourceLimits().timeout_milliseconds == 60_000
    historical = m.QueryExecutionResourceLimits(**_HISTORICAL_QUERY_POLICY, statements=3)
    defaults = _resource_policy(historical)
    assert defaults == _HISTORICAL_QUERY_POLICY | {"statements": 3}
    # Every dimension but the statement count may be raised past its
    # default and is kept as given.
    raisable = {name: value + 1 for name, value in defaults.items() if name != "statements"}
    plus = m.QueryExecutionResourceLimits(**raisable)
    zero = m.QueryExecutionResourceLimits(**dict.fromkeys(defaults, 0))
    # Past a supported maximum a value is refused by name, never clamped.
    try:
        m.QueryExecutionResourceLimits(statements=4097)
    except ValueError as error:
        past_maximum_refused = "statements" in str(error)
    else:
        past_maximum_refused = False
    # A membership answers its member: a budget of no role players refuses it.
    no_players = db.with_limits(m.QueryExecutionResourceLimits(role_players=0))
    with pytest.raises(TypeBridgeError) as refused:
        no_players.read(m.Membership.where(m.Membership.iid == membership).one())
    return {
        "defaults": defaults,
        "plus_one_kept_all": all(getattr(plus, name) == value for name, value in raisable.items())
        and plus.statements is None,
        "past_maximum_refused": past_maximum_refused,
        "zero_tightening_all": all(getattr(zero, name) == 0 for name in defaults),
        "enforced": {
            "dimension": "role_players",
            "category": refused.value.category,
            "code": refused.value.code,
            "no_partial_result": True,
        },
    }


def _sdk_queries_observe(
    m: ModuleType, db: StepConnection, iids: dict[str, Iid], requests: Callable[[], int] | None
) -> dict[str, dict[str, object]]:
    """Every queries lane both connections answer, read with step statements on ``db``."""
    person = m.Person
    ada_or_dana = (person.identifier == "query-ada") | (person.identifier == "query-dana")
    people = person.where(ada_or_dana)

    def read(call: str | None, query: Any) -> Any:
        """Read ``query``; on the direct connection the capture build records
        the plans it sends as the twin call ``call``."""
        label = call if requests is None else None
        if label is not None:
            _model_plan_mark(label)
        try:
            return db.read(query)
        finally:
            if label is not None:
                _model_plan_mark()

    def keys(call: str, query: Any) -> list[str]:
        return _sdk_queries_keys(read(call, query.sort(person.identifier)))

    def model_key(value: object) -> dict[str, str]:
        return _sdk_queries_model_key(m, value)

    observed: dict[str, dict[str, object]] = {}

    ada = read("model_values_and_references.person", person.get("query-ada").one())
    membership = read(
        "roles.membership", m.Membership.where(m.Membership.iid == iids["query-membership"]).one()
    )
    link = read("roles.network", m.NetworkLink.get("query-link").one())
    scalars = {
        "boolean": ada.val_bool,
        "date": ada.val_date,
        "datetime": ada.val_datetime,
        "datetime_tz": ada.val_datetime_tz,
        "decimal": ada.val_decimal,
        "double": ada.val_double,
        "duration": ada.val_duration,
        "long": ada.score,
        "string": ada.identifier,
    }
    observed["model_values_and_references"] = {
        "aliases": [alias.value for alias in ada.aliases],
        "key": _sdk_queries_key(ada),
        "model": _sdk_queries_model(m, ada),
        "nickname": ada.nickname.value,
        "reference": model_key(membership.member),
        "scalar_domains": [domain for domain, field in scalars.items() if field.value is not None],
    }

    observed["owner_iid_set"] = {
        "owner_field": "score",
        "owner_keys": keys("owner_iid_set.owner_keys", people.where(person.score.present())),
        "optional_field": "nickname",
        "optional_present_keys": keys(
            "owner_iid_set.optional_present_keys", people.where(person.nickname.present())
        ),
        "iid_set_keys": keys(
            "owner_iid_set.iid_set_keys",
            person.where(person.iid.in_([iids["query-ada"], iids["query-dana"]])),
        ),
    }

    employee = m.Employee
    staff = (employee.identifier == "query-employee") | (employee.identifier == "query-manager")
    observed["exact_subtypes"] = {
        "declared_model": "employee",
        "exact": [
            model_key(value)
            for value in read(
                "exact_subtypes.exact", employee.exact().where(staff).sort(employee.identifier)
            )
        ],
        "subtypes": [
            model_key(value)
            for value in read(
                "exact_subtypes.subtypes", employee.where(staff).sort(employee.identifier)
            )
        ],
    }

    # Both labels contain two underscores. The name after them is part of the field.
    filtered = people.where((person.foo__bar == 138) & (person.score__gte == 40))
    if requests is None:
        _model_plan_mark("single_type_filter.staged")
    try:
        with db.read() as tx:
            number = tx.stage(filtered.count())
            conflict = tx.stage(
                people.where((person.foo__bar == 145) & (person.score__gte == 45)).exists()
            )
    finally:
        if requests is None:
            _model_plan_mark()
    observed["single_type_filter"] = {
        "eq": keys("single_type_filter.eq", people.where(person.foo__bar == 138)),
        "ne": keys("single_type_filter.ne", people.where(person.foo__bar != 138)),
        "lt": keys("single_type_filter.lt", people.where(person.foo__bar < 138)),
        "le": keys("single_type_filter.le", people.where(person.foo__bar <= 138)),
        "gt": keys("single_type_filter.gt", people.where(person.foo__bar > 138)),
        "ge": keys("single_type_filter.ge", people.where(person.foo__bar >= 138)),
        "first": _sdk_queries_key(
            read("single_type_filter.first", filtered.sort(person.identifier).first())
        ),
        "count": number.result(),
        "exists_conflict": conflict.result(),
    }
    observed["scalar_boolean"] = {
        "and_keys": keys(
            "scalar_boolean.and",
            people.where((person.score >= 40) & (person.val_bool == True)),  # noqa: E712
        ),
        "or_keys": keys("scalar_boolean.or", people),
        "not_keys": keys("scalar_boolean.not", people.where(~(person.val_bool == True))),  # noqa: E712
        "field_comparison_keys": keys(
            "scalar_boolean.field_comparison", people.where(person.score >= person.score__gte)
        ),
    }

    observed["roles"] = {
        "membership": {
            "relation": _sdk_queries_model(m, membership),
            "role": "member",
            "players": [model_key(membership.member)],
        },
        "network_link": {
            "relation": _sdk_queries_model(m, link),
            "origin": _sdk_queries_key(link.origin),
            "destination": _sdk_queries_key(link.destination),
            "participants": sorted(_sdk_queries_keys(link.participant)),
        },
    }

    source = person.get("query-ada")
    target = person.where(person.identifier == "query-dana")
    one_hop = m.reachable(
        source,
        target,
        m.NetworkLink,
        m.NetworkLink.origin,
        m.NetworkLink.destination,
        minimum=1,
        maximum=1,
    )
    ((start, end),) = db.read(m.select(source, target.where(one_hop)))

    # Inside `not` and an `or` branch, as raw TypeQL answers on 3.16: Ada
    # reaches Dana in one hop and herself in none; no person is the
    # employee, so that branch adds nobody.
    def from_ada(condition: Callable[[Any, Any], Any]) -> list[str]:
        ada, someone = person.get("query-ada"), person.all()
        rows = db.read(m.select(ada, someone.where(condition(ada, someone))))
        return sorted(_sdk_queries_key(other) for _, other in rows)

    def hops(ada: Any, someone: Any, minimum: int, maximum: int) -> Any:
        return m.reachable(
            ada,
            someone,
            m.NetworkLink,
            m.NetworkLink.origin,
            m.NetworkLink.destination,
            minimum=minimum,
            maximum=maximum,
        )

    employee = person.identifier == "query-employee"
    assert from_ada(lambda ada, someone: ~hops(ada, someone, 1, 1)) == ["query-ada"]
    assert from_ada(lambda ada, someone: ~hops(ada, someone, 0, 2)) == []
    assert from_ada(lambda ada, someone: hops(ada, someone, 1, 1) | employee) == ["query-dana"]
    assert from_ada(lambda ada, someone: hops(ada, someone, 0, 2) | employee) == [
        "query-ada",
        "query-dana",
    ]
    left, right = person.where(ada_or_dana), person.where(ada_or_dana)
    observed["topology"] = {
        "reachable": [
            {"from": _sdk_queries_key(start), "to": _sdk_queries_key(end), "max_hops": 1}
        ],
        "cross_join_pairs": [
            [_sdk_queries_key(a), _sdk_queries_key(b)]
            for a, b in read(
                "topology.cross_join", m.cross(left, right).sort(left.identifier, right.identifier)
            )
        ],
    }

    # The link's origin with its participants collected: TypeDB orders no
    # collected list, so the members compare as a set.
    origin, participant = person.all(), person.all()
    linked = m.NetworkLink.where(
        m.NetworkLink.iid == iids["query-link"], m.NetworkLink.origin == origin
    )
    ((first_origin, members),) = read(
        "selection_shapes.positional",
        m.plan(
            linked,
            m.select(origin, m.collect(participant.where(linked.participant == participant))),
        ),
    )
    observed["selection_shapes"] = {
        "positional": [_sdk_queries_key(first_origin), sorted(_sdk_queries_keys(members))],
        "collected_distinct": len({member.iid for member in members}) == len(members),
    }

    dana = person.where(person.identifier == "query-dana").one()
    before = requests() if requests is not None else 0
    one = _sdk_queries_key(read("terminals.one", dana))
    if requests is not None:
        observed["remote_one_exchange"] = {"exchange_count": requests() - before, "terminal": "one"}
    offset, limit = 0, 1
    observed["terminals"] = {
        "one": one,
        "first": _sdk_queries_key(read("terminals.first", people.sort(person.identifier).first())),
        "rows": _sdk_queries_keys(read("terminals.rows", people.sort(person.identifier).limit(2))),
        "page": {
            "items": _sdk_queries_keys(
                read("terminals.page", people.sort(person.identifier).offset(offset).limit(limit))
            ),
            "offset": offset,
            "limit": limit,
        },
        "count": read("terminals.count", people.count()),
        "exists": read("terminals.exists", people.exists()),
    }

    count, total, low, high, mean, median, std = read(
        "grouped_reducer.global",
        people.reduce(
            m.count(),
            m.sum_(people.score),
            m.min_(people.score),
            m.max_(people.score),
            m.mean(people.score),
            m.median(people.score),
            m.std(people.score),
        ),
    )
    # A binding key groups by the person, TypeDB's `groupby $p`.
    by_person = read("grouped_reducer.binding", people.group_by(people).reduce(m.count()))
    by_score = read("grouped_reducer.field", people.group_by(people.score).reduce(m.count()))
    by_pair = read(
        "grouped_reducer.field_tuple",
        people.group_by(people.score, people.score__gte).reduce(m.count()),
    )

    def bits(value: Any) -> str:
        return struct.pack(">d", value.value).hex()

    observed["grouped_reducer"] = {
        "reducers": {
            "count": count,
            "sum": total.value,
            "min": low.value,
            "max": high.value,
            "mean_bits": bits(mean),
            "median_bits": bits(median),
            "std_bits": bits(std),
        },
        "groups": {
            "binding": sorted(
                (
                    {
                        "model": _sdk_queries_model(m, person),
                        "key": _sdk_queries_key(person),
                        "count": n,
                    }
                    for person, (n,) in by_person
                ),
                key=lambda group: group["key"],
            ),
            "field": sorted(
                ({"key": score.value, "count": n} for score, (n,) in by_score),
                key=lambda group: group["key"],
            ),
            "field_tuple": sorted(
                (
                    {"key": [score.value, floor.value], "count": n}
                    for (score, floor), (n,) in by_pair
                ),
                key=lambda group: group["key"],
            ),
        },
    }

    observed["hydrated_result"] = {
        "rows": [
            {"model": _sdk_queries_model(m, row), "roles": {"member": [model_key(row.member)]}}
            for row in db.read(m.Membership.where(m.Membership.iid == iids["query-membership"]))
        ]
    }

    operand = 40
    observed["scalar_domain"] = {
        "domain": "long",
        "operator": "gte",
        "operand": operand,
        "keys": keys("scalar_domain.rows", people.where(person.score >= operand)),
    }

    minimum = 30
    qualifying = m.functions.qualifying_score
    observed["schema_function"] = {
        "minimum": minimum,
        "values": [
            row.score.value
            for row in read(
                "schema_function.simple",
                people.where(qualifying(people, minimum) >= people.score).sort(person.identifier),
            )
        ],
        "nested_values": [
            row.score.value
            for row in read(
                "schema_function.nested",
                people.where(qualifying(people, qualifying(people, minimum)) >= people.score).sort(
                    person.identifier
                ),
            )
        ],
    }

    observed["resource_limits"] = _sdk_queries_resource_limits(m, db, iids["query-membership"])
    return observed


def _python_expected_observations(journey: dict[str, object]) -> dict[str, object]:
    """The journey's observations less the fields Python records as gaps."""
    expected = json.loads(json.dumps(journey["expected_observations"]))
    gaps = journey["binding_gaps"]
    assert isinstance(expected, dict) and isinstance(gaps, list)
    for gap in gaps:
        if "python" not in gap["bindings"]:
            continue
        if not gap["path"]:
            expected[gap["observation_ref"]] = {}
            continue
        *parents, field = gap["path"].split("/")[1:]
        owner = expected[gap["observation_ref"]]
        for token in parents:
            owner = owner[token]
        del owner[field]
    return expected


def test_sdk_queries_journey_live(
    clean_db: Database, generated_models: ModuleType, tmp_path: Path
) -> None:
    """The queries journey on step statements, direct and over the proxy.

    Each connection reads the journey's records with steps; both must answer
    what the journey expects, less the fields Python records as gaps. With
    ``TYPE_BRIDGE_SDK_QUERIES_REPORT`` set, the answers and the proof
    fragments become Python's conformance report.
    """
    m = generated_models
    catalog_raw, catalog = _load_json_object(SDK_QUERIES_CATALOG)
    journey_raw, journey = _load_json_object(SDK_QUERIES_JOURNEY)
    fixture = catalog["fixture"]
    assert isinstance(fixture, dict)
    assert journey["format"] == "typebridge.sdk-queries-journey/v1"
    assert (journey["fixture_id"], journey["version"]) == (fixture["id"], fixture["version"])
    expected = _python_expected_observations(journey)
    records = journey["records"]
    assert isinstance(records, dict)

    models = {
        "person": m.Person,
        "employee": m.Employee,
        "manager": m.Manager,
        "membership": m.Membership,
        "network-link": m.NetworkLink,
    }

    def fields(record: dict[str, Any]) -> dict[str, object]:
        values: dict[str, object] = {}
        for name, field in record.get("fields", {}).items():
            if isinstance(field, list):
                values[name] = [member["value"] for member in field]
            elif field["kind"] == "long":
                values[name] = int(field["value"])
            elif field["kind"] == "double":
                values[name] = struct.unpack(">d", bytes.fromhex(field["bits"]))[0]
            elif field["kind"] == "decimal":
                values[name] = Decimal(field["value"])
            elif field["kind"] in ("date", "datetime", "datetime_tz"):
                values[name] = field["value"]
            elif field["kind"] == "duration":
                values[name] = timedelta(seconds=int(field["value"][2:-1]))
            else:
                values[name] = field["value"]
        for role, players in record.get("roles", {}).items():
            bound = [models[player["model"]].get(player["key"]) for player in players]
            values[role] = bound if len(bound) > 1 else bound[0]
        return values

    people = records["people"]
    assert isinstance(people, list)
    inserts: dict[str, dict[str, Any]] = dict(
        zip(
            cast(list[str], journey["create_order"]),
            cast(
                list[dict[str, Any]],
                [
                    *people,
                    *(
                        records[name]
                        for name in ("employee", "manager", "membership", "network_link")
                    ),
                ],
            ),
            strict=True,
        )
    )

    with ExitStack() as stack:
        db = m.connect(_direct_policy(m, clean_db))
        stack.callback(db.close)
        iids: dict[str, Iid] = {}
        for name, record in inserts.items():
            (row,) = db.write(models[record["model"]].insert(**fields(record)))
            iids[name] = row.iid
            _model_plan_identity(name, row.iid)
        ada = m.Person.where(m.Person.iid == iids["query-ada"])
        membership = m.Membership.where(m.Membership.iid == iids["query-membership"])
        read_after_create = (db.read(ada.exists()), db.read(membership.one()).member)

        direct = _sdk_queries_observe(m, db, iids, None)
        trace = tmp_path / "requests.jsonl"
        proxy = m.connect_proxy(
            stack.enter_context(_generated_proxy_server(clean_db, m, tmp_path, trace))
        )

        def requests() -> int:
            return sum(
                json.loads(line)["event"] == "request" for line in trace.read_text().splitlines()
            )

        remote = _sdk_queries_observe(m, proxy, iids, requests)
        exchange = remote.pop("remote_one_exchange")

        # A step one() over Ada and Dana answers two rows; the capture build
        # records its plan for the twin.
        _model_plan_mark("structured_query_diagnostic.one")
        with pytest.raises(TypeBridgeError) as two_rows:
            db.read(m.Person.where(m.Person.iid.in_([iids["query-ada"], iids["query-dana"]])).one())
        _model_plan_mark()

        for name in cast(list[str], journey["cleanup_order"]):
            model = models[inserts[name]["model"]]
            assert db.write(model.where(model.iid == iids[name]).delete().count()) == 1
        deleted = (db.read(ada.exists()), db.read(membership.exists()))

    assert remote == direct
    observed: dict[tuple[str, str], dict[str, object]] = {}
    for ref, value in direct.items():
        observed[(ref, "direct_runtime")] = value
        observed[(ref, "remote_runtime")] = value
    observed[("remote_one_exchange", "remote_runtime")] = exchange
    observed[("structured_query_diagnostic", "diagnostic")] = _sdk_queries_cardinality_diagnostic(
        two_rows.value
    )
    ada_record = inserts["query-ada"]
    observed[("entity_lifecycle", "direct_runtime")] = {
        "created": isinstance(iids["query-ada"], Iid),
        "deleted": deleted[0] is False,
        "key": ada_record["fields"]["identifier"]["value"],
        "model": ada_record["model"],
        "read_after_create": read_after_create[0],
    }
    observed[("relation_lifecycle", "direct_runtime")] = {
        "created": isinstance(iids["query-membership"], Iid),
        "deleted": deleted[1] is False,
        "model": inserts["query-membership"]["model"],
        "player_key": _sdk_queries_key(read_after_create[1]),
        "role": "member",
    }
    for (ref, _), value in observed.items():
        assert value == expected[ref], ref
    assert len(observed) == 32, "queries measures 32 live lanes"

    report_path = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_REPORT")
    if report_path is None:
        return
    identity = _requested_sdk_profile(
        "queries", _generated_profile(m), clean_db.detected_server_version()
    )
    proofs = _load_sdk_queries_proof_observations(identity.semantic_profile)
    assert len(proofs) == 3 and not set(proofs) & set(observed)
    observed |= proofs
    _publish_sdk_report(
        report_path,
        _sdk_queries_report(
            m,
            identity,
            catalog_raw,
            catalog,
            journey_raw,
            _sdk_results(catalog, expected, observed),
        ),
    )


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
    for profile, server in (("typedb-3.13.6/v1", "3.16.0-rc1"),):
        assert _require_profile_server_version(profile, server).semantic_profile == profile
        for detected in (None, "3.12.3", "3.13.6", "3.14.0"):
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

    monkeypatch.setenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION", "3.16.0-rc1")
    assert (
        _require_profile_server_version("typedb-3.13.6/v1", "3.16.0-rc1").live_server_version
        == "3.16.0-rc1"
    )
    monkeypatch.setenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION", "3.14.0")
    with pytest.raises(AssertionError, match="server_profile_mismatch"):
        _require_profile_server_version("typedb-3.13.6/v1", "3.14.0")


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
    identity = _requested_sdk_profile(suite, "typedb-3.13.6/v1", "3.16.0-rc1", requested)
    assert (identity.semantic_profile, identity.live_server_version) == (
        "typedb-3.13.6/v1",
        "3.16.0-rc1",
    )
    with pytest.raises(AssertionError, match="actual detected TypeDB server version 3.16.0-rc1"):
        _requested_sdk_profile(suite, "typedb-3.13.6/v1", "3.12.3", requested)
    with pytest.raises(AssertionError, match="the generated package uses"):
        _requested_sdk_profile(suite, "typedb-3.12.1/v1", "3.16.0-rc1", requested)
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
def generated_root(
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
    generated = importlib.import_module("generated_package")
    generated_semantics = json.loads(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON)
    assert generated_semantics["semantic_profile"] == semantic_profile
    try:
        yield generated
    finally:
        for module_name in tuple(sys.modules):
            if module_name == "generated_package" or module_name.startswith("generated_package."):
                del sys.modules[module_name]


@pytest.fixture
def generated_package(generated_root: ModuleType) -> ModuleType:
    """The generated package's legacy query family."""
    return importlib.import_module(f"{generated_root.__name__}._legacy")


@pytest.fixture
def sdk_models_package(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    clean_db: Database,
) -> Iterator[ModuleType]:
    """Import the public root of the Models Python projection generated for this run."""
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
    generated = importlib.import_module("generated_ordered")
    semantics = json.loads(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON)
    assert semantics["semantic_profile"] == semantic_profile
    try:
        yield generated
    finally:
        for module_name in tuple(sys.modules):
            if module_name == "generated_ordered" or module_name.startswith("generated_ordered."):
                del sys.modules[module_name]


@pytest.fixture
def generated_models(clean_db: Database, generated_root: ModuleType) -> ModuleType:
    """The generated package's public root, over a database holding its provider schema."""
    _, provider_schema, _ = _acceptance_contract(clean_db)
    clean_db.execute_query(provider_schema.read_text(encoding="utf-8"), transaction_type="schema")
    return generated_root


def _direct_policy(m: ModuleType, db: Database, **options: object) -> Any:
    return m.DirectConnectionPolicy(
        db.address,
        db.database_name,
        http_port=db.http_port,
        username=db.username,
        password=db.password,
        **options,
    )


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


class _ProviderRecords(logging.Handler):
    """Counts the native records of statements sent to TypeDB."""

    def __init__(self) -> None:
        super().__init__(level=logging.DEBUG)
        self.count = 0

    def emit(self, record: logging.LogRecord) -> None:
        if json.loads(record.getMessage())["name"] == "type_bridge.io.provider":
            self.count += 1


def _sdk_models_provider_calls[T](send: Callable[[], T]) -> tuple[T, int]:
    """Run one write and count the provider records it emits."""
    logger = logging.getLogger("type_bridge.io")
    level, handler = logger.level, _ProviderRecords()
    debug.flush()
    logger.setLevel(logging.DEBUG)
    logger.addHandler(handler)
    try:
        result = send()
        debug.flush()
    finally:
        logger.removeHandler(handler)
        logger.setLevel(level)
    return result, handler.count


def _sdk_models_entity_batch(m: ModuleType, db: Database) -> dict[str, object]:
    """Ada and Dana written in one write. Person owns an ordered list, so
    every SDK writes its rows one statement each."""
    refs = ["data-ada", "data-dana"]

    def rows(verb: str, keys: list[str]) -> list[Any]:
        with db.write() as tx:
            staged = [
                tx.stage(getattr(m.Person, verb)(_make_generated_person(m, key, 30)))
                for key in keys
            ]
        return [row for pending in staged for row in pending.result()]

    def stored(keys: list[str]) -> list[str]:
        return [key for key in keys if db.read(m.Person.get(key).exists())]

    empty, empty_calls = _sdk_models_provider_calls(lambda: rows("insert", []))
    # Two rows with one key: TypeDB refuses the commit and keeps neither.
    with pytest.raises(TypeBridgeError) as duplicate:
        rows("insert", ["data-ada", "data-ada"])
    duplicate_kept = stored(["data-ada"])
    inserted, insert_calls = _sdk_models_provider_calls(lambda: rows("insert", refs))
    assert insert_calls > 0, "the records count a write that sends"
    ada, dana = inserted
    db.write(m.Person.where(m.Person.iid == dana.iid).delete())
    # Put matches Ada as stored and inserts Dana.
    put = rows("put", refs)
    with pytest.raises(TypeBridgeError):
        rows("insert", ["data-prefix", "data-ada"])
    return {
        "empty": {"result_count": len(empty), "provider_calls": empty_calls},
        "insert": {
            "input_order": refs,
            "result_order": [row.identifier.value for row in inserted],
            "persisted_keys": stored(refs),
        },
        "duplicate_key": {
            "key": "data-ada",
            **_sdk_models_cause(duplicate.value),
            "persisted_keys": duplicate_kept,
        },
        "put": {
            "input_order": refs,
            "result_order": [row.identifier.value for row in put],
            "stored_keys": stored(refs),
            "existing_iid_kept": put[0].iid == ada.iid,
        },
        "late_failure": {"persisted_keys": stored(["data-prefix"])},
    }


def _sdk_models_link_players(m: ModuleType, db: Database) -> list[tuple[str, str, str]]:
    """Every link's key with its origin's and destination's keys, read
    through player columns."""
    origin, destination = m.Person.all(), m.Person.all()
    linked = m.NetworkLink.where(
        m.NetworkLink.origin == origin, m.NetworkLink.destination == destination
    )
    return sorted(
        (link.identifier.value, start.identifier.value, end.identifier.value)
        for link, start, end in db.read(m.select(linked, origin, destination))
    )


def _sdk_models_answered(rows: list[Any], refs: Mapping[str, Iid]) -> list[str]:
    names = {iid: name for name, iid in refs.items()}
    return sorted(names.get(row.iid, "unrequested") for row in rows)


def _sdk_models_relation_batch(
    m: ModuleType, db: Database
) -> tuple[dict[str, object], dict[str, object]]:
    """Two links between Ada and Dana in one statement, then updated and
    deleted by IID."""
    ada, dana = m.Person.get("data-ada"), m.Person.get("data-dana")
    refs = ["link-forward", "link-return"]
    keys = ["data-link-forward", "data-link-return"]

    def links(verb: str, *rows: tuple[str, Any, Any]) -> list[Any]:
        build = getattr(m.NetworkLink, verb)
        return db.write(
            build(
                [build(identifier=key, origin=start, destination=end) for key, start, end in rows]
            )
        )

    def stored(wanted: list[str]) -> list[str]:
        return [key for key in wanted if db.read(m.NetworkLink.get(key).exists())]

    forward, back = ("data-link-forward", ada, dana), ("data-link-return", dana, ada)
    empty, empty_calls = _sdk_models_provider_calls(lambda: links("insert"))
    with pytest.raises(TypeBridgeError) as duplicate:
        links("insert", forward, ("data-link-forward", dana, ada))
    duplicate_kept = stored(["data-link-forward"])
    _model_plan_mark("relation_batch_insert_put.insert")
    inserted, insert_calls = _sdk_models_provider_calls(lambda: links("insert", forward, back))
    _model_plan_mark()
    assert insert_calls > 0, "the records count a write that sends"
    for name, row in zip(refs, inserted, strict=True):
        _model_plan_identity(name, row.iid)
    persisted = stored(keys)
    db.write(m.NetworkLink.where(m.NetworkLink.iid == inserted[1].iid).delete())
    # Put matches the forward link as stored and inserts the return link.
    _model_plan_mark("relation_batch_insert_put.put")
    put = links("put", forward, back)
    _model_plan_mark()
    for name, row in zip(refs, put, strict=True):
        _model_plan_identity(name, row.iid)
    players = _sdk_models_link_players(m, db)
    with pytest.raises(TypeBridgeError):
        links("insert", ("data-link-prefix", ada, dana), ("data-link-forward", dana, ada))
    insert_put = {
        "empty": {"result_count": len(empty), "provider_calls": empty_calls},
        "insert": {
            "input_order": refs,
            "result_order": [refs[keys.index(row.identifier.value)] for row in inserted],
            "persisted_keys": persisted,
        },
        "duplicate_key": {
            "key": "data-link-forward",
            **_sdk_models_cause(duplicate.value),
            "persisted_keys": duplicate_kept,
        },
        "put": {
            "input_order": refs,
            "result_order": [refs[keys.index(row.identifier.value)] for row in put],
            "stored_keys": stored(keys),
            "existing_iid_kept": put[0].iid == inserted[0].iid,
            "roles_preserved": players
            == [
                ("data-link-forward", "data-ada", "data-dana"),
                ("data-link-return", "data-dana", "data-ada"),
            ],
        },
        "late_failure": {"persisted_keys": stored(["data-link-prefix"])},
    }

    iids = {name: row.iid for name, row in zip(refs, put, strict=True)}
    targets = m.NetworkLink.where(m.NetworkLink.iid.in_(list(iids.values())))
    _model_plan_mark("relation_batch_update_delete_atomic.update")
    updated = db.write(targets.set(nickname="Ada"))
    _model_plan_mark()
    after = db.read(targets)
    update = {
        "identity_kind": "iid",
        "requested": refs,
        "answered": _sdk_models_answered(updated, iids),
        "replacement_complete": len(after) == 2
        and all(row.nickname is not None and row.nickname.value == "Ada" for row in after),
        "roles_preserved": _sdk_models_link_players(m, db) == players,
    }
    _model_plan_mark("relation_batch_update_delete_atomic.delete")
    deleted = db.write(targets.delete())
    _model_plan_mark()
    delete = {
        "requested": refs,
        "answered": _sdk_models_answered(deleted, iids),
        "all_targets_absent": db.read(targets) == [],
        "missing_identity_noop": db.write(targets.delete()) == [],
    }
    return insert_put, {"update": update, "delete_success": delete}


def _sdk_models_counter_batch(m: ModuleType, db: Database) -> dict[str, object]:
    """Two counters updated and deleted by IID, each in one statement."""
    refs = ["counter-left", "counter-right"]
    _model_plan_mark("insert")
    counters = db.write(m.Counter.insert([m.Counter(counter_value=1), m.Counter(counter_value=2)]))
    _model_plan_mark()
    iids = {name: row.iid for name, row in zip(refs, counters, strict=True)}
    for name, iid in iids.items():
        _model_plan_identity(name, iid)
    targets = m.Counter.where(m.Counter.iid.in_(list(iids.values())))
    _model_plan_mark("entity_batch_update_delete_atomic.update")
    updated = db.write(targets.set(counter_value=22))
    _model_plan_mark()
    after = db.read(targets)
    update = {
        "identity_kind": "iid",
        "requested": refs,
        "answered": _sdk_models_answered(updated, iids),
        "replacement_complete": len(after) == 2
        and all(row.counter_value.value == 22 for row in after),
    }
    _model_plan_mark("delete")
    deleted = db.write(targets.delete())
    _model_plan_mark()
    delete = {
        "requested": refs,
        "answered": _sdk_models_answered(deleted, iids),
        "all_targets_absent": db.read(targets) == [],
        "missing_identity_noop": db.write(targets.delete()) == [],
    }
    return {"update": update, "delete_success": delete}


def _sdk_models_unkeyed_counter(m: ModuleType, db: Database) -> dict[str, object]:
    """Two counters, which have no key, by IID: insert, read, update, delete."""

    def count() -> int:
        return db.read(m.Counter.all().count())

    def by_iid(iid: Iid) -> Any:
        return m.Counter.where(m.Counter.iid == iid)

    left, right = db.write(
        m.Counter.insert([m.Counter(counter_value=1), m.Counter(counter_value=2)])
    )
    _model_plan_identity("counter-left", left.iid)
    _model_plan_identity("counter-right", right.iid)
    stored = {row.iid for row in db.read(m.Counter.where(m.Counter.iid.in_([left.iid, right.iid])))}
    _model_plan_mark("count")
    inserted = {
        "refs": ["counter-left", "counter-right"],
        "count_after": count(),
        "canonical_identity_retained": stored == {left.iid, right.iid},
    }
    _model_plan_mark()
    found = db.read(by_iid(left.iid).first())
    _model_plan_mark("update")
    (updated,) = db.write(by_iid(left.iid).set(counter_value=11))
    _model_plan_mark()
    _model_plan_mark("get_by_iid")
    after_update = db.read(by_iid(left.iid).first())
    _model_plan_mark()
    _model_plan_mark("borrowed_transaction_lifecycle.staged_count")
    with db.read() as tx:
        staged = tx.stage(m.Counter.all().count())
    _model_plan_mark()
    update = {
        "ref": "counter-left",
        "value_before": str(found.counter_value.value),
        "value_after": str(after_update.counter_value.value),
        "identity_preserved": updated.iid == after_update.iid == left.iid,
        "count_after": staged.result(),
    }
    deleted = db.write(by_iid(left.iid).delete())
    delete = {
        "ref": "counter-left",
        "deleted": [row.iid for row in deleted] == [left.iid],
        "read_after_delete": db.read(by_iid(left.iid).first()) is not None,
        "count_after": count(),
        "missing_identity_noop": db.write(by_iid(left.iid).delete()) == [],
    }
    db.write(by_iid(right.iid).delete())
    return {
        "model": "counter",
        "identity_kind": "iid",
        "insert": inserted,
        "get_by_identity": {
            "ref": "counter-left",
            "found": found is not None,
            "value": str(found.counter_value.value),
        },
        "update_by_identity": update,
        "delete_by_identity": delete,
        "count_after_cleanup": count(),
    }


def _sdk_models_unkeyed_membership(m: ModuleType, db: Database) -> dict[str, object]:
    """Two memberships, which have no key, by IID; the member changes in one write."""
    ada, dana = m.Person.get("data-ada"), m.Person.get("data-dana")

    def count() -> int:
        return db.read(m.Membership.all().count())

    def roles(iid: Iid) -> dict[str, list[str]]:
        membership = db.read(m.Membership.where(m.Membership.iid == iid).one())
        return {"member": [membership.member.identifier.value]}

    first, second = db.write(
        m.Membership.insert([m.Membership.insert(member=ada), m.Membership.insert(member=dana)])
    )
    stored = {row.iid for row in db.read(m.Membership.all())}
    inserted = {
        "refs": ["membership-ada", "membership-robot"],
        "count_after": count(),
        "canonical_identity_retained": stored == {first.iid, second.iid},
    }
    found = db.read(m.Membership.where(m.Membership.iid == first.iid).first())
    roles_before = roles(first.iid)
    # Unlink and link in one write, as TypeDB spells a role change. Exact:
    # TypeDB refuses `links (member: ...)` on a membership that may be an
    # employment, which specialises member as employee.
    target = m.Membership.exact().where(m.Membership.iid == first.iid)
    with db.write() as tx:
        tx.stage(target.unlink(member=ada))
        relinked = tx.stage(target.link(member=dana))
    update = {
        "ref": "membership-ada",
        "roles_before": roles_before,
        "roles_after": roles(first.iid),
        "identity_preserved": [row.iid for row in relinked.result()] == [first.iid],
        "count_after": count(),
    }
    by_iid = m.Membership.where(m.Membership.iid == first.iid)
    deleted = db.write(by_iid.delete())
    delete = {
        "ref": "membership-ada",
        "deleted": [row.iid for row in deleted] == [first.iid],
        "read_after_delete": db.read(by_iid.first()) is not None,
        "count_after": count(),
        "missing_identity_noop": db.write(by_iid.delete()) == [],
    }
    db.write(m.Membership.where(m.Membership.iid == second.iid).delete())
    return {
        "model": "membership",
        "identity_kind": "iid",
        "insert": inserted,
        "get_by_identity": {
            "ref": "membership-ada",
            "found": found is not None,
            "roles": roles_before,
        },
        "update_by_identity": update,
        "delete_by_identity": delete,
        "count_after_cleanup": count(),
    }


def _sdk_models_step_blocks(m: ModuleType, db: Database) -> dict[str, object]:
    """What a step write block shows before and after it commits or rolls back."""

    def person(identifier: str) -> Any:
        return _make_generated_person(m, identifier, 30)

    def visible(identifier: str) -> bool:
        return db.read(m.Person.get(identifier).exists())

    with db.write() as tx:
        tx.stage(m.Person.insert(person("data-commit")))
        inside = tx.stage(m.Person.get("data-commit").exists())
        outside_before_commit = visible("data-commit")
    commit_visibility = {
        "before_commit": {
            "same_transaction_visible": inside.result(),
            "outside_transaction_visible": outside_before_commit,
        },
        "after_commit": {"outside_transaction_visible": visible("data-commit")},
    }
    db.write(m.Person.get("data-commit").delete())

    seen_before_rollback: list[bool] = []
    with pytest.raises(RuntimeError, match="rollback sentinel"):
        with db.write() as tx:
            tx.stage(m.Person.insert(person("data-rollback")))
            inside = tx.stage(m.Person.get("data-rollback").exists())
            seen_before_rollback.append(visible("data-rollback"))
            raise RuntimeError("rollback sentinel")
    (outside_before_rollback,) = seen_before_rollback
    # The block sent nothing; its staged read answers that it rolled back.
    with pytest.raises(TypeBridgeError) as rolled_back:
        inside.result()
    rollback_visibility = {
        "before_rollback": {"outside_transaction_visible": outside_before_rollback},
        "after_rollback": {"outside_transaction_visible": visible("data-rollback")},
        "staged_result": _sdk_models_cause(rolled_back.value),
    }

    # A second data-ada breaks its key: the commit raises that failure, and
    # the statement after it is not sent; reading it answers the same failure.
    staged_after_failure = []
    with pytest.raises(TypeBridgeError) as failed:
        with db.write() as tx:
            tx.stage(m.Person.insert(person("data-ada")))
            staged_after_failure.append(tx.stage(m.Person.insert(person("data-poison"))))
    (later,) = staged_after_failure
    with pytest.raises(TypeBridgeError) as later_failed:
        later.result()
    poison = {
        "first_cause": _sdk_models_cause(failed.value),
        "later_result": _sdk_models_cause(later_failed.value),
        "later_persisted": visible("data-poison"),
    }
    return {
        "commit_visibility": commit_visibility,
        "rollback_visibility": rollback_visibility,
        "poison": poison,
    }


def _sdk_models_cause(error: TypeBridgeError) -> dict[str, str]:
    return {"category": error.category, "code": error.code}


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
    m = sdk_models_package
    entity_insert_put = _sdk_models_entity_batch(m, clean_db)
    relation_insert_put, relation_update_delete = _sdk_models_relation_batch(m, clean_db)
    entity_update_delete = _sdk_models_counter_batch(m, clean_db)
    unkeyed_counter = _sdk_models_unkeyed_counter(m, clean_db)
    unkeyed_membership = _sdk_models_unkeyed_membership(m, clean_db)
    step_blocks = _sdk_models_step_blocks(m, clean_db)
    observations: dict[tuple[str, str], dict[str, object]] = {
        ("entity_batch_insert_put", "direct_runtime"): entity_insert_put,
        ("entity_batch_update_delete_atomic", "direct_runtime"): entity_update_delete,
        ("relation_batch_insert_put", "direct_runtime"): relation_insert_put,
        ("relation_batch_update_delete_atomic", "direct_runtime"): relation_update_delete,
        ("unkeyed_entity_iid_lifecycle", "direct_runtime"): unkeyed_counter,
        ("unkeyed_relation_iid_lifecycle", "direct_runtime"): unkeyed_membership,
        ("borrowed_transaction_lifecycle", "lifecycle"): step_blocks,
    }
    _publish_sdk_models_python_supplement(m, detected, observations)
    for key in ("data-ada", "data-dana"):
        clean_db.write(m.Person.get(key).delete())


def test_sdk_models_data_model_runtime_live(
    clean_db: Database,
    sdk_models_package: ModuleType,
) -> None:
    sdk_models_data_model_runtime_live(clean_db, sdk_models_package)


def test_sdk_serialization_live(
    clean_db: Database,
    sdk_models_package: ModuleType,
    tmp_path: Path,
) -> None:
    raw_evidence = os.environ.get("TYPE_BRIDGE_SDK_SERIALIZATION_PYTHON_EVIDENCE")
    if raw_evidence is None:
        pytest.skip("Serialization Python live evidence was not requested")
    m = sdk_models_package
    _requested_sdk_profile(
        "serialization", _generated_profile(m), clean_db.detected_server_version()
    )
    clean_db.execute_query(
        SDK_MODELS_PROVIDER_SCHEMA.read_text(encoding="utf-8"),
        transaction_type="schema",
    )
    person = m.Person(
        aliases=[],
        identifier=m.Identifier("v5-live-person"),
        score=m.Score(70),
        val_bool=m.ValBool(True),
        val_constrained=m.ValConstrained(55),
        val_date=m.ValDate(date(2026, 8, 3)),
        val_datetime=m.ValDatetime(datetime(2026, 8, 3, 3, 55)),
        val_datetime_tz=m.ValDatetimeTz(datetime(2026, 8, 3, 3, 55, tzinfo=UTC)),
        val_decimal=m.ValDecimal(Decimal("128.45")),
        val_double=m.ValDouble(8.14),
        val_duration=m.ValDuration(timedelta(days=6)),
    )
    clean_db.write(m.Person.insert(person))
    employee = m.Person.get("v5-live-person")
    clean_db.write(m.Employment.insert(employee=employee))
    # The employment and its employee, read as one row of a step select.
    pair = m.select(m.Employment.where(m.Employment.employee == employee), employee)

    ((direct_employment, direct_person),) = clean_db.read(pair)
    direct_person_bytes = direct_person.encode_snapshot()
    direct_employment_bytes = direct_employment.encode_snapshot()

    hydrated = m.Person.decode_snapshot(direct_person_bytes)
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
    link = m.Employment.decode_snapshot(direct_employment_bytes)
    assert link.employee.iid == hydrated.iid
    copied = link.model_copy(deep=True)
    assert copied == link and copied.employee is not link.employee
    assert copied.employee.iid is link.employee.iid
    assert link.encode_snapshot() == direct_employment_bytes

    # The same row over a proxy to the staged server encodes the same bytes,
    # in one request the server's trace counts.
    trace = tmp_path / "requests.jsonl"
    with _generated_proxy_server(clean_db, m, tmp_path, trace) as endpoint:
        ((remote_employment, remote_person),) = m.connect_proxy(endpoint).read(pair)
    remote_exchange_count = sum(
        json.loads(line)["event"] == "request" for line in trace.read_text().splitlines()
    )
    assert remote_exchange_count == 1
    assert remote_person.encode_snapshot() == direct_person_bytes
    assert remote_employment.encode_snapshot() == direct_employment_bytes

    _publish_sdk_report(
        raw_evidence,
        {
            "binding": "python",
            "direct_remote_equal": True,
            "entity_snapshot_b64": base64.b64encode(direct_person_bytes).decode(),
            "format": "typebridge.sdk-serialization-live-codec-evidence/v1",
            "relation_snapshot_b64": base64.b64encode(direct_employment_bytes).decode(),
            "remote_exchange_count": remote_exchange_count,
        },
    )
    clean_db.write(m.Employment.where(m.Employment.employee == employee).delete())
    clean_db.write(employee.delete())


def test_generated_step_subtype_default_live(
    clean_db: Database, generated_models: ModuleType
) -> None:
    models = generated_models
    clean_db.execute_query(
        'insert $e isa employee, has identifier "E", has party_name "Staff", has rank 1; '
        '$m isa manager, has identifier "M", has party_name "Staff", has rank 2, '
        'has manager_note "Lead";',
        transaction_type="write",
    )
    employee = models.Employee
    with clean_db.read() as tx:
        inclusive = tx.stage(employee.where(employee.party_name == "Staff"))
        exact = tx.stage(employee.exact())
        # A key lookup answers TypeDB's rows; only one() and first() narrow.
        lookup = tx.stage(models.Party.get("M"))
        missing = tx.stage(models.Party.get("missing"))
        one = tx.stage(models.Party.get("M").one())
        first_missing = tx.stage(models.Party.get("missing").first())

    rows = inclusive.result()
    assert len(rows) == 2 and {type(row) for row in rows} == {employee, models.Manager}
    (direct,) = exact.result()
    assert type(direct) is employee
    (manager,) = lookup.result()
    assert type(manager) is models.Manager
    assert isinstance(manager, employee)
    assert manager.manager_note.value == "Lead"
    assert missing.result() == []
    assert one.result() == manager
    assert first_missing.result() is None
    assert {row.iid for row in rows} == {direct.iid, manager.iid}
    updated = clean_db.write(employee.all().set(rank=employee.rank + 1))
    assert len(updated) == 2
    assert {type(row): row.rank.value for row in clean_db.read(employee.all())} == {
        employee: 2,
        models.Manager: 3,
    }


def test_generated_step_relation_subtype_default_live(
    clean_db: Database, generated_models: ModuleType, tmp_path: Path
) -> None:
    models = generated_models
    clean_db.write(models.Person.insert(_make_generated_person(models, "member", 42)))
    clean_db.execute_query(
        'match $p isa person, has identifier "member"; '
        "insert $m isa membership, links (member: $p); "
        "$e isa employment, links (employee: $p); "
        "$event isa event, links (subject: $p); "
        "$container isa container, links (item: $event);",
        transaction_type="write",
    )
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

    # An employment's `employee` specializes `member`, so the parent's role
    # finds the employment too; the exact parent finds the membership alone.
    joined = relation.member == models.Person.get("member")
    trace = tmp_path / "requests.jsonl"
    with _generated_proxy_server(clean_db, models, tmp_path, trace) as endpoint:
        for db in (clean_db, models.connect_proxy(endpoint)):
            found = db.read(relation.where(joined))
            assert {row.iid: type(row) for row in found} == {row.iid: type(row) for row in rows}
            assert db.read(relation.exact().where(joined)) == [membership]


def test_generated_step_bulk_update_uses_target_row_live(
    clean_db: Database, generated_models: ModuleType
) -> None:
    counter = generated_models.Counter
    loaded = counter(counter_value=3)
    create = counter.insert(counter_value=loaded.counter_value)
    registry = counter.__tb_registry__
    rows = clean_db.write(create)
    assert isinstance(rows, list) and len(rows) == 1

    clean_db.execute_query("insert $c isa counter, has counter_value 5;", transaction_type="write")
    counters = counter.all()
    update = counters.set(counter_value=counter.counter_value * 2)
    with core_database_for(clean_db).staged_transaction() as transaction:
        updated = _StepProgram(update._step, registry).stage(transaction)
    assert json.loads(updated.outcome_json())["rows"] == 2
    stored = clean_db.read(counter.all())
    assert sorted(c.counter_value.value for c in stored) == [6, 10]


def test_generated_step_composition_live(clean_db: Database, generated_models: ModuleType) -> None:
    models = generated_models
    for name in ("A", "B"):
        clean_db.write(models.Person.insert(_make_generated_person(models, name, 1)))
    clean_db.execute_query(
        'match $p isa person, has identifier "A"; insert $e isa event, links (subject: $p);',
        transaction_type="write",
    )
    people = models.Person.all()
    events = models.Event.where(models.Event.subject == people)
    page = people.sort(models.Person.identifier.desc()).limit(1)
    projection = models.select(page, models.collect(events))
    with core_database_for(clean_db).staged_transaction("read") as tx:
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


def test_generated_step_selection_terminals_live(
    clean_db: Database, generated_models: ModuleType
) -> None:
    """A selection's count and existence are one statement each: TypeDB
    counts, and no column is fetched. Rows fetch their models only when
    some came back."""
    m = generated_models
    db: StepConnection = clean_db
    people = m.Person.all()
    events = m.Event.where(m.Event.subject == people)
    pairs = m.select(people, events)
    twice = m.select(people, people)

    class Statements(logging.Handler):
        def emit(self, record: logging.LogRecord) -> None:
            # One event per statement sent; its span carries no outcome.
            event = json.loads(record.getMessage())
            if event["name"] == "type_bridge.io.provider" and "outcome" in event["fields"]:
                sent.append(record)

    sent: list[logging.LogRecord] = []
    logger = logging.getLogger("type_bridge.io")

    def read(statement: Any) -> tuple[Any, int]:
        """The answer and the number of statements sent for it."""
        handler, level = Statements(level=logging.DEBUG), logger.level
        debug.flush()
        sent.clear()
        logger.setLevel(logging.DEBUG)
        logger.addHandler(handler)
        try:
            answer = db.read(statement)
            debug.flush()
        finally:
            logger.removeHandler(handler)
            logger.setLevel(level)
        return answer, len(sent)

    for selection in (pairs, twice):
        assert read(selection) == ([], 1)
        assert read(selection.first()) == (None, 1)
        assert read(selection.count()) == (0, 1)
        assert read(selection.exists()) == (False, 1)
    for name in ("A", "B", "C"):
        db.write(m.Person.insert(_make_generated_person(m, name, 1)))
    for name in ("A", "B"):
        clean_db.execute_query(
            f'match $p isa person, has identifier "{name}"; insert $e isa event, links (subject: $p);',
            transaction_type="write",
        )
    for selection, rows in ((pairs, 2), (twice, 3)):
        assert read(selection.count()) == (rows, 1)
        assert read(selection.exists()) == (True, 1)
        assert read(selection.offset(rows).count()) == (0, 1)
        found, statements = read(selection)
        assert len(found) == rows
        # The selection, then one hydration per model column.
        assert statements == len(selection.explain().steps) > 1
    same = sorted(a.identifier.value for a, b in db.read(twice) if a.iid == b.iid)
    assert same == ["A", "B", "C"]
    # Three persons for each of two events; distinct keeps each person once.
    persons = m.plan(m.cross(people, m.Event.all()), m.select(people))
    assert read(persons.count()) == (6, 1)
    assert read(persons.distinct().count()) == (3, 1)
    # A count reads no collected column's members, so a refusal of how they
    # are read leaves it the number of rows the selection would have.
    others = m.Person.all()
    unread = m.select(people, m.collect(others.where(~(others.score == people.score))))
    with pytest.raises(TypeBridgeError) as refused:
        db.read(unread)
    assert refused.value.code == "query_plan_try_body_unsupported"
    assert read(unread.count()) == (3, 1)
    assert read(unread.exists()) == (True, 1)


# A selection's columns, as the oracle reads them from one person: its model,
# identifier, score, nickname and aliases, the links it originates
# (`out`) or receives (`in`), optional or collected.
_SELECTIONS: dict[str, tuple[str, ...]] = {
    "model+multi": ("model", "aliases"),
    "key+multi": ("id", "aliases"),
    "key": ("id",),
    "model+optvalue": ("model", "nick"),
    "optvalue": ("nick",),
    "model+optional": ("model", "opt:out"),
    "value+optional": ("score", "opt:out"),
    "model+collect": ("model", "collect:out"),
    "mixed-opt": ("id", "aliases", "opt:out"),
    "mixed-collect": ("id", "aliases", "collect:out"),
    "optvalue+multi": ("nick", "aliases"),
    "two-collect": ("id", "aliases", "collect:out", "collect:in"),
    "two-collect-nomulti": ("id", "collect:out", "collect:in"),
    "key+collect": ("id", "collect:out"),
    "score+collect": ("score", "collect:out"),
    "optvalue+collect": ("nick", "collect:out"),
    "multi+collect": ("aliases", "collect:out"),
    "optvalue+multi+collect": ("nick", "aliases", "collect:out"),
    "model+multi+collect": ("model", "aliases", "collect:out"),
    "collect-only": ("collect:out",),
}


class _Facts:
    """What TypeDB stores, read with plain TypeQL: each person's fields,
    each link's fields and the players of its three roles."""

    def __init__(self, db: Database) -> None:
        people = db.execute_query(
            "match $p isa person; fetch { "
            '"iid": iid($p), "id": $p.identifier, "score": $p.score, '
            '"nick": [$p.nickname], "aliases": [$p.aliases] };'
        )["answers"]
        links = db.execute_query(
            "match $l isa network-link; fetch { "
            '"iid": iid($l), "id": $l.identifier, "nick": [$l.nickname] };'
        )["answers"]
        self.people = cast(list[dict[str, Any]], people)
        self.links = cast(list[dict[str, Any]], links)
        for link in self.links:
            for role in ("origin", "destination", "participant"):
                link[role] = []
        by_iid = {link["iid"]: link for link in self.links}
        for role in ("origin", "destination", "participant"):
            players = db.execute_query(
                f"match $l isa network-link, links ({role}: $x); "
                'fetch { "l": iid($l), "x": iid($x) };'
            )["answers"]
            for answer in cast(list[dict[str, str]], players):
                by_iid[answer["l"]][role].append(answer["x"])
        self.ids = {person["iid"]: person["id"] for person in self.people}

    def ends(self, role: str, person: dict[str, Any]) -> tuple[str, ...]:
        """The links that have `person` in `role`, in IID order."""
        return tuple(sorted(x["iid"] for x in self.links if person["iid"] in x[role]))

    def cells(self, person: dict[str, Any], column: str) -> list[object]:
        """The cells of one person's column: one per row it makes."""
        return {
            "model": lambda: [person["iid"]],
            "id": lambda: [person["id"]],
            "score": lambda: [person["score"]],
            "nick": lambda: person["nick"] or [None],
            "aliases": lambda: person["aliases"] or [None],
            "opt:out": lambda: list(self.ends("origin", person)) or [None],
            "collect:out": lambda: [self.ends("origin", person)],
            "collect:in": lambda: [self.ends("destination", person)],
        }[column]()

    def rows(self, columns: tuple[str, ...]) -> list[tuple[str, tuple[object, ...]]]:
        """The rule's rows: per person (the thing in scope), each combination
        of its columns' cells; a collected column is one cell, its members."""
        return [
            (person["iid"], row)
            for person in self.people
            for row in itertools.product(*(self.cells(person, c) for c in columns))
        ]


def _row_key(row: Sequence[Any]) -> tuple[object, ...]:
    # A collected list keeps its order and its duplicates.
    def cell(value: Any) -> object:
        if value is None:
            return None
        if isinstance(value, list):
            return tuple(str(member.iid) for member in cast(list[Any], value))
        if hasattr(value, "iid"):
            return str(value.iid)
        return getattr(value, "value", value)

    return tuple(cell(value) for value in row)


# One answer of the match: the things in scope by name, `p` a person, `o`
# another person, `l` a link; `None` for an optional column without one.
type _Answer = dict[str, dict[str, Any] | None]


class _Shape:
    """A selection, the things in scope it answers over, and its cells."""

    def __init__(
        self,
        name: str,
        selection: Any,
        scope: list[_Answer],
        cells: list[Callable[[_Answer], list[object]]],
        *,
        prefix: tuple[Any, ...] = (),
        shown: frozenset[str] = frozenset(),
        joined: frozenset[str] = frozenset(),
        keys: dict[str, tuple[Any, Any, Callable[[_Answer], list[object]], int | None, str]],
    ) -> None:
        self.name, self.selection, self.scope, self.cells = name, selection, scope, cells
        self.prefix, self.shown, self.joined, self.keys = prefix, shown, joined, keys

    def plan(self, step: Any, m: ModuleType) -> Any:
        return m.plan(*self.prefix, step) if self.prefix else step

    def answers(self) -> list[tuple[_Answer, tuple[object, ...]]]:
        """The rule's rows: per answer, each combination of its cells."""
        return [
            (answer, row)
            for answer in self.scope
            for row in itertools.product(*(cell(answer) for cell in self.cells))
        ]


def _ordered(
    items: list[tuple[_Answer, tuple[object, ...]]],
    values: Callable[[_Answer, tuple[object, ...]], list[object]],
    descending: bool,
) -> list[list[tuple[_Answer, tuple[object, ...]]]]:
    """Rows sorted by a key: groups of rows with equal keys, in order. A row
    has a key per value; with none it is not a row. Absent sorts first
    ascending, last descending."""
    return _ordered_by(items, [(values, descending)])


def _ordered_by(
    items: list[tuple[_Answer, tuple[object, ...]]],
    keys: list[tuple[Callable[[_Answer, tuple[object, ...]], list[object]], bool]],
) -> list[list[tuple[_Answer, tuple[object, ...]]]]:
    """Rows sorted by several keys, each ascending or descending: a row per
    combination of the keys' values, grouped by equal combinations."""
    pairs = [
        (item, combination)
        for item in items
        for combination in itertools.product(*(values(*item) for values, _ in keys))
    ]

    def compare(left: tuple[object, ...], right: tuple[object, ...]) -> int:
        for (_, descending), x, y in zip(keys, left, right, strict=True):
            a: Any = (x is not None, x)
            b: Any = (y is not None, y)
            if a != b:
                order = -1 if a < b else 1
                return -order if descending else order
        return 0

    ordered = sorted(
        set(combination for _, combination in pairs), key=functools.cmp_to_key(compare)
    )
    return [[item for item, combination in pairs if combination == k] for k in ordered]


def _expected(shape: _Shape, ops: tuple[tuple[str, ...], ...]) -> list[list[tuple[object, ...]]]:
    """The rule's rows after `ops` (sorts and `distinct`, as written): groups
    of rows in order; rows within a group are in any order."""
    groups = [shape.answers()]
    for op in ops:
        items = [item for group in groups for item in group]
        if op[0] == "sort":
            # ("sort", key, direction, key, direction, ...)
            sorts: list[tuple[Callable[[_Answer, tuple[object, ...]], list[object]], bool]] = []
            for name, direction in zip(op[1::2], op[2::2], strict=True):
                _, _, values, column, _ = shape.keys[name]

                def key(
                    answer: _Answer,
                    row: tuple[object, ...],
                    values: Callable[[_Answer], list[object]] = values,
                    column: int | None = column,
                ) -> list[object]:
                    # A column's cell, else the key's values where it is read.
                    return [row[column]] if column is not None else values(answer)

                sorts.append((key, direction == "desc"))
            groups = _ordered(items, *sorts[0]) if len(sorts) == 1 else _ordered_by(items, sorts)
        else:
            seen: set[tuple[object, ...]] = set()
            merged: list[list[tuple[_Answer, tuple[object, ...]]]] = []
            for group in groups:
                fresh = []
                for answer, row in group:
                    if row not in seen:
                        seen.add(row)
                        fresh.append((answer, row))
                if fresh:
                    merged.append(fresh)
            groups = merged
    return [[row for _, row in group] for group in groups]


def _cut(
    got: list[tuple[object, ...]],
    groups: list[list[tuple[object, ...]]],
    offset: int,
    limit: int | None,
) -> str | None:
    """Whether `got` is rows `offset` to `offset + limit` of `groups` in
    order: each position holds a row of the group the rule puts there."""
    spans: list[tuple[Counter[tuple[object, ...]], int]] = []
    start = 0
    end = offset + limit if limit is not None else None
    for group in groups:
        low = max(start, offset)
        high = start + len(group) if end is None else min(start + len(group), end)
        if high > low:
            spans.append((Counter(group), high - low))
        start += len(group)
    size = sum(n for _, n in spans)
    if len(got) != size:
        return f"{len(got)} rows, expected {size}: {got} from {groups}"
    at = 0
    for group, n in spans:
        chunk = Counter(got[at : at + n])
        if chunk - group:
            return f"rows {got[at : at + n]} at {at} not from {dict(group)}; all {got}"
        at += n
    return None


def _shapes(m: ModuleType, facts: _Facts) -> list[_Shape]:
    """The selection rule's shapes: one person in scope with each column
    kind, then a second thing in scope, members joining a relation, a role
    player, two things or a value, and an optional column's thing."""
    people, other, part = m.Person.all(), m.Person.all(), m.Person.all()
    links = m.NetworkLink.all()
    out = m.NetworkLink.where(m.NetworkLink.origin == people)
    inb = m.NetworkLink.where(m.NetworkLink.destination == people)
    linked = m.NetworkLink.where(m.NetworkLink.origin == people)
    between = m.NetworkLink.where(
        m.NetworkLink.origin == people, m.NetworkLink.destination == other
    )

    def p(answer: _Answer) -> dict[str, Any]:
        return cast(dict[str, Any], answer["p"])

    def iid(name: str) -> Callable[[_Answer], list[object]]:
        return lambda answer: [cast(dict[str, Any], answer[name])["iid"]]

    def person_keys(columns: tuple[str, ...]) -> dict[str, Any]:
        def at(name: str) -> int | None:
            return columns.index(name) if name in columns else None

        return {
            "id": (
                people.identifier,
                people.identifier.desc(),
                lambda a: [p(a)["id"]],
                at("id"),
                "p",
            ),
            "nick": (
                people.nickname,
                people.nickname.desc(),
                lambda a: list(p(a)["nick"]),
                at("nick"),
                "p",
            ),
            "aliases": (
                people.aliases,
                people.aliases.desc(),
                lambda a: list(p(a)["aliases"]),
                at("aliases"),
                "p",
            ),
        }

    def column(name: str) -> Any:
        if name == "model":
            return people
        if name.startswith(("opt:", "collect:")):
            kind, end = name.split(":")
            return (m.optional if kind == "opt" else m.collect)(out if end == "out" else inb)
        return {
            "id": people.identifier,
            "score": people.score,
            "nick": people.nickname,
            "aliases": people.aliases,
        }[name]

    everyone: list[_Answer] = [{"p": person} for person in facts.people]
    shapes = [
        _Shape(
            name,
            m.select(*(column(c) for c in columns)),
            everyone,
            [lambda a, c=c: facts.cells(p(a), c) for c in columns],
            shown=frozenset({"p"} if "model" in columns else ()),
            joined=frozenset({"p"} if any(c.startswith("collect:") for c in columns) else ()),
            keys=person_keys(columns),
        )
        for name, columns in _SELECTIONS.items()
        if columns != ("collect:out",)
    ]

    def roles(link: dict[str, Any], role: str) -> tuple[str, ...]:
        return tuple(sorted(link[role]))

    def by_link(role: str) -> list[_Answer]:
        return [
            {"p": person, "l": link}
            for person in facts.people
            for link in facts.links
            if person["iid"] in link[role]
        ]

    def participants(answer: _Answer) -> list[object]:
        link = answer["l"]
        return [roles(link, "participant") if link else ()]

    link_scope: list[_Answer] = [{"l": link} for link in facts.links]

    def lk(answer: _Answer) -> dict[str, Any]:
        return cast(dict[str, Any], answer["l"])

    def link_keys(columns: tuple[str, ...]) -> dict[str, Any]:
        def at(name: str) -> int | None:
            return columns.index(name) if name in columns else None

        return {
            "id": (
                links.identifier,
                links.identifier.desc(),
                lambda a: [lk(a)["id"]],
                at("id"),
                "l",
            ),
            "nick": (
                links.nickname,
                links.nickname.desc(),
                lambda a: list(lk(a)["nick"]),
                at("nick"),
                "l",
            ),
        }

    pairs: list[_Answer] = [{"p": a, "o": b} for a in facts.people for b in facts.people]
    with_out: list[_Answer] = [
        {"p": person, "l": link}
        for person in facts.people
        for link in [x for x in facts.links if person["iid"] in x["origin"]] or [None]
    ]

    def same_score(answer: _Answer) -> list[object]:
        return [tuple(sorted(x["iid"] for x in facts.people if x["score"] == p(answer)["score"]))]

    def between_cell(answer: _Answer) -> list[object]:
        o = cast(dict[str, Any], answer["o"])
        return [
            tuple(
                sorted(
                    x["iid"]
                    for x in facts.links
                    if p(answer)["iid"] in x["origin"] and o["iid"] in x["destination"]
                )
            )
        ]

    shapes += [
        # A relation in scope: members join the link.
        _Shape(
            "link: id+collect(origin)",
            m.select(links.identifier, m.collect(part.where(links.origin == part))),
            link_scope,
            [lambda a: [lk(a)["id"]], lambda a: [roles(lk(a), "origin")]],
            joined=frozenset("l"),
            keys=link_keys(("id",)),
        ),
        _Shape(
            "link: model+nick+collect(destination)",
            m.select(links, links.nickname, m.collect(part.where(links.destination == part))),
            link_scope,
            [
                iid("l"),
                lambda a: list(lk(a)["nick"]) or [None],
                lambda a: [roles(lk(a), "destination")],
            ],
            shown=frozenset("l"),
            joined=frozenset("l"),
            keys=link_keys(("model", "nick")),
        ),
        # A link in scope with the person: members are its participants.
        _Shape(
            "linked: model+collect(participant)",
            m.select(people, m.collect(part.where(linked.participant == part))),
            by_link("origin"),
            [iid("p"), participants],
            prefix=(linked,),
            shown=frozenset("p"),
            joined=frozenset("l"),
            keys=person_keys(("model",)),
        ),
        _Shape(
            "linked: model+link+collect(participant)",
            m.select(people, linked, m.collect(part.where(linked.participant == part))),
            by_link("origin"),
            [iid("p"), iid("l"), participants],
            prefix=(linked,),
            shown=frozenset("pl"),
            joined=frozenset("l"),
            keys=person_keys(("model",)),
        ),
        # A link in scope; members join the person.
        _Shape(
            "inbound: score+collect(out)",
            m.select(people.score, m.collect(out)),
            by_link("destination"),
            [lambda a: [p(a)["score"]], lambda a: [facts.ends("origin", p(a))]],
            prefix=(inb,),
            joined=frozenset("p"),
            keys=person_keys(("score",)),
        ),
        _Shape(
            "inbound: model+collect(out)",
            m.select(people, m.collect(out)),
            by_link("destination"),
            [iid("p"), lambda a: [facts.ends("origin", p(a))]],
            prefix=(inb,),
            shown=frozenset("p"),
            joined=frozenset("p"),
            keys=person_keys(("model",)),
        ),
        # Two collected columns joining different things: the person
        # (`out`) and the link (its participants).
        _Shape(
            "inbound: model+collect(out)+collect(participant)",
            m.select(people, m.collect(out), m.collect(part.where(inb.participant == part))),
            by_link("destination"),
            [iid("p"), lambda a: [facts.ends("origin", p(a))], participants],
            prefix=(inb,),
            shown=frozenset("p"),
            joined=frozenset("pl"),
            keys=person_keys(("model",)),
        ),
        _Shape(
            "inbound: model+link+collect(out)+collect(participant)",
            m.select(people, inb, m.collect(out), m.collect(part.where(inb.participant == part))),
            by_link("destination"),
            [iid("p"), iid("l"), lambda a: [facts.ends("origin", p(a))], participants],
            prefix=(inb,),
            shown=frozenset("pl"),
            joined=frozenset("pl"),
            keys=person_keys(("model",)),
        ),
        # Members join two things.
        _Shape(
            "pairs: id+collect(between)",
            m.select(people.identifier, m.collect(between)),
            pairs,
            [lambda a: [p(a)["id"]], between_cell],
            prefix=(m.cross(people, other),),
            joined=frozenset("po"),
            keys=person_keys(("id",)),
        ),
        _Shape(
            "pairs: model+other+collect(between)",
            m.select(people, other, m.collect(between)),
            pairs,
            [iid("p"), iid("o"), between_cell],
            prefix=(m.cross(people, other),),
            shown=frozenset("po"),
            joined=frozenset("po"),
            keys=person_keys(("model",)),
        ),
        # Members join the person through its score.
        _Shape(
            "score-joined: id+collect",
            m.select(people.identifier, m.collect(other.where(other.score == people.score))),
            everyone,
            [lambda a: [p(a)["id"]], same_score],
            joined=frozenset("p"),
            keys=person_keys(("id",)),
        ),
        _Shape(
            "score-joined: model+score+collect",
            m.select(people, people.score, m.collect(other.where(other.score == people.score))),
            everyone,
            [iid("p"), lambda a: [p(a)["score"]], same_score],
            shown=frozenset("p"),
            joined=frozenset("p"),
            keys=person_keys(("model", "score")),
        ),
        # Members join an optional column's thing, absent for C.
        _Shape(
            "optional-joined: model+optional+collect(participant)",
            m.select(people, m.optional(out), m.collect(part.where(out.participant == part))),
            with_out,
            [iid("p"), lambda a: [a["l"]["iid"] if a["l"] else None], participants],
            shown=frozenset("pl"),
            joined=frozenset("l"),
            keys=person_keys(("model",)),
        ),
        # Only an optional column: with nothing else in scope its owner is
        # matched in its `try`, which makes the rows, as TypeDB does; one
        # row with the cell absent when nothing matches. After a step
        # matching the person, a row per person.
        _Shape(
            "optional-only: opt(out)",
            m.select(m.optional(out)),
            [{"l": link} for link in facts.links for _ in link["origin"]] or [{"l": None}],
            [lambda a: [a["l"]["iid"] if a["l"] else None]],
            keys={},
        ),
        _Shape(
            "optional-only: people, opt(out)",
            m.select(m.optional(out)),
            with_out,
            [lambda a: [a["l"]["iid"] if a["l"] else None]],
            prefix=(people,),
            keys={},
        ),
    ]
    return shapes


def _selection_matrix(db: StepConnection, m: ModuleType, facts: _Facts, failures: list[str]) -> int:
    """Read every selection shape under every window, sort and `distinct`,
    and check rows, their order, count and exists against the rule, or the
    refusal the rule gives. Returns the combinations run."""
    with pytest.raises(TypeBridgeError) as refused:
        db.read(m.select(m.collect(m.NetworkLink.all())))
    if refused.value.code != "query_plan_step_collect_scope":
        failures.append(f"collect-only: refused with {refused.value.code}")
    combos = 1
    for shape in _shapes(m, facts):
        selection = shape.selection
        variants: list[tuple[str, Any, tuple[tuple[str, ...], ...], int, int | None]] = [
            # (name, step, sorts and distinct as written, offset, limit)
            ("plain", selection, (), 0, None),
            ("limit0", selection.limit(0), (), 0, 0),
            ("limit1", selection.limit(1), (), 0, 1),
            ("limit3", selection.limit(3), (), 0, 3),
            ("limit50", selection.limit(50), (), 0, 50),
            ("offset1", selection.offset(1), (), 1, None),
            ("offset1.limit2", selection.offset(1).limit(2), (), 1, 2),
            ("offset50", selection.offset(50), (), 50, None),
            ("distinct", selection.distinct(), (("distinct",),), 0, None),
            ("distinct.limit1", selection.distinct().limit(1), (("distinct",),), 0, 1),
            ("distinct.offset1", selection.distinct().offset(1), (("distinct",),), 1, None),
        ]
        for key, (asc, desc, _, _, _) in shape.keys.items():
            up, down = ("sort", key, "asc"), ("sort", key, "desc")
            variants += [
                (f"sort({key})", selection.sort(asc), (up,), 0, None),
                (f"sort({key}.desc)", selection.sort(desc), (down,), 0, None),
                (f"sort({key}).limit2", selection.sort(asc).limit(2), (up,), 0, 2),
                (
                    f"sort({key}.desc).offset1.limit2",
                    selection.sort(desc).offset(1).limit(2),
                    (down,),
                    1,
                    2,
                ),
                (
                    f"sort({key}).distinct.limit2",
                    selection.sort(asc).distinct().limit(2),
                    (up, ("distinct",)),
                    0,
                    2,
                ),
                (
                    f"distinct.sort({key}.desc)",
                    selection.distinct().sort(desc),
                    (("distinct",), down),
                    0,
                    None,
                ),
            ]
        # Two keys, a column and one that is not: the column keeps every
        # row, the other drops or multiplies them.
        columns = [key for key, spec in shape.keys.items() if spec[3] is not None]
        others = [key for key, spec in shape.keys.items() if spec[3] is None]
        for c, n in itertools.product(columns[:1], others):
            (c_asc, c_desc), (n_asc, n_desc) = shape.keys[c][:2], shape.keys[n][:2]
            both, back = ("sort", c, "asc", n, "desc"), ("sort", n, "asc", c, "desc")
            variants += [
                (f"sort({c},{n}.desc)", selection.sort(c_asc, n_desc), (both,), 0, None),
                (
                    f"sort({n},{c}.desc).limit2",
                    selection.sort(n_asc, c_desc).limit(2),
                    (back,),
                    0,
                    2,
                ),
                (
                    f"sort({c},{n}.desc).distinct",
                    selection.sort(c_asc, n_desc).distinct(),
                    (both, ("distinct",)),
                    0,
                    None,
                ),
            ]
        for variant, step, ops, offset, limit in variants:
            combos += 1
            label = f"{shape.name} {variant}"
            plan = shape.plan(step, m)
            distinct = ("distinct",) in ops
            unshown = shape.joined - shape.shown
            for op in ops:
                for name in op[1::2] if op[0] == "sort" else ():
                    if shape.keys[name][3] is None:
                        unshown |= {shape.keys[name][4]} - shape.shown
            if distinct and unshown:
                # The rows, their count and exists are refused alike.
                for terminal, refused in (
                    ("", plan),
                    (".count", plan.count()),
                    (".exists", plan.exists()),
                ):
                    try:
                        db.read(refused)
                        failures.append(f"{label}{terminal}: not refused")
                    except TypeBridgeError as error:
                        if error.code != "query_plan_step_collect_scope":
                            failures.append(f"{label}{terminal}: refused with {error.code}")
                continue
            try:
                rows = [_row_key(row) for row in db.read(plan)]
            except TypeBridgeError as error:
                failures.append(f"{label}: {error.code} {error}")
                continue
            if problem := _cut(rows, _expected(shape, ops), offset, limit):
                failures.append(f"{label}: {problem}")
            if (count := db.read(plan.count())) != len(rows):
                failures.append(f"{label}: count {count} != {len(rows)} rows")
            if (exists := db.read(plan.exists())) != bool(rows):
                failures.append(f"{label}: exists {exists} with {len(rows)} rows")
        # A window before `distinct` keeps rows TypeDB chooses: they are
        # distinct rows of the rule, at most two.
        combos += 1
        if not (shape.joined - shape.shown):
            plan = shape.plan(selection.limit(2).distinct(), m)
            rows = [_row_key(row) for row in db.read(plan)]
            if (
                len(set(rows)) != len(rows)
                or not set(rows) <= {row for _, row in shape.answers()}
                or len(rows) > 2
            ):
                failures.append(f"{shape.name} limit2.distinct: rows {rows}")
            if (count := db.read(plan.count())) != len(rows):
                failures.append(f"{shape.name} limit2.distinct: count {count} != {len(rows)} rows")
    return combos


def _intermediate_selects(
    db: StepConnection, m: ModuleType, facts: _Facts, failures: list[str]
) -> int:
    """Selections after an intermediate select, and intermediate selects
    before another step, which keep their meaning: a value they keep is
    required."""
    people = m.Person.all()
    out = m.NetworkLink.where(m.NetworkLink.origin == people)
    final_columns = ("id", "aliases", "collect:out")
    final = m.select(people.identifier, people.aliases, m.collect(out))
    expected = Counter(row for _, row in facts.rows(final_columns))
    n = sum(expected.values())
    by_nick = Counter((p["iid"],) for p in facts.people if p["nick"])
    by_alias = Counter((p["iid"],) for p in facts.people for _ in p["aliases"])
    by_nick_2 = Counter((p["iid"],) for p in facts.people if p["nick"] and p["score"] == 2)
    shapes: list[tuple[str, Any, Counter[tuple[object, ...]], int, bool]] = [
        # (name, plan, the rows it is drawn from, its exact size, all of them)
        (
            "select(people), final.limit1",
            m.plan(m.select(people), final.limit(1)),
            expected,
            min(1, n),
            False,
        ),
        (
            "people.distinct, final.limit1",
            m.plan(people.distinct(), final.limit(1)),
            expected,
            min(1, n),
            False,
        ),
        (
            "select(people).distinct, final.limit1",
            m.plan(m.select(people).distinct(), final.limit(1)),
            expected,
            min(1, n),
            False,
        ),
        (
            "select(people, score), final.limit1",
            m.plan(m.select(people, people.score), final.limit(1)),
            expected,
            min(1, n),
            False,
        ),
        (
            "select(people).distinct, final.offset1",
            m.plan(m.select(people).distinct(), final.offset(1)),
            expected,
            max(n - 1, 0),
            False,
        ),
        (
            "select(people).distinct, final",
            m.plan(m.select(people).distinct(), final),
            expected,
            n,
            True,
        ),
        (
            "select(people).distinct, aliases+collect.limit1",
            m.plan(m.select(people).distinct(), m.select(people.aliases, m.collect(out)).limit(1)),
            Counter(row for _, row in facts.rows(("aliases", "collect:out"))),
            min(1, n),
            False,
        ),
        (
            "select(people).distinct, model+aliases+collect.limit1",
            m.plan(
                m.select(people).distinct(),
                m.select(people, people.aliases, m.collect(out)).limit(1),
            ),
            Counter(row for _, row in facts.rows(("model", "aliases", "collect:out"))),
            min(1, n),
            False,
        ),
        (
            "select(people, nick), people",
            m.plan(m.select(people, people.nickname), people),
            by_nick,
            sum(by_nick.values()),
            True,
        ),
        (
            "select(people, nick).distinct, people",
            m.plan(m.select(people, people.nickname).distinct(), people),
            by_nick,
            sum(by_nick.values()),
            True,
        ),
        (
            "select(people, nick), select(people)",
            m.plan(m.select(people, people.nickname), m.select(people)),
            by_nick,
            sum(by_nick.values()),
            True,
        ),
        (
            "select(people, nick), people.where(score == 2)",
            m.plan(m.select(people, people.nickname), people.where(people.score == 2)),
            by_nick_2,
            sum(by_nick_2.values()),
            True,
        ),
        (
            "select(people, aliases), people",
            m.plan(m.select(people, people.aliases), people),
            by_alias,
            sum(by_alias.values()),
            True,
        ),
        (
            "select(people, aliases), select(people)",
            m.plan(m.select(people, people.aliases), m.select(people)),
            by_alias,
            sum(by_alias.values()),
            True,
        ),
    ]
    for label, plan, drawn, size, whole in shapes:
        rows = [(str(row.iid),) if hasattr(row, "iid") else _row_key(row) for row in db.read(plan)]
        got = Counter(rows)
        if (got != drawn) if whole else bool(got - drawn):
            failures.append(f"{label}: rows {rows} vs {dict(drawn)}")
        if len(rows) != size:
            failures.append(f"{label}: {len(rows)} rows, expected {size}")
        if (count := db.read(plan.count())) != len(rows):
            failures.append(f"{label}: count {count} != {len(rows)} rows")
    return len(shapes)


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_selection_rule_matrix_live(
    clean_db: Database, generated_models: ModuleType, tmp_path: Path, transport: str
) -> None:
    """Every selection shape under every window, sort and `distinct`, and
    the intermediate selects around them, answer the rows the selection
    rule (docs/reference/query-plan.md, Result shapes) gives for what
    TypeDB stores, read independently with plain TypeQL, in the order a
    sort gives; count and exists agree with those rows. Run on an empty
    database, then on A (score 1, aliases a1, a2), B (score 2, nickname
    Bea) and C (score 1), with links L1 and L2 from A to B and L3 from B
    to C with A as its participant."""
    m = generated_models
    failures: list[str] = []
    combos = 0
    with ExitStack() as stack:
        db: StepConnection = clean_db
        if transport == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)
        for seeded in (False, True):
            if seeded:
                for name, score in (("A", 1), ("B", 2), ("C", 1)):
                    nickname = "Bea" if name == "B" else None
                    clean_db.write(
                        m.Person.insert(_make_generated_person(m, name, score, nickname=nickname))
                    )
                for query in (
                    'match $p isa person, has identifier "A"; '
                    'insert $p has aliases "a1", has aliases "a2";',
                    *(
                        'match $a isa person, has identifier "A"; '
                        '$b isa person, has identifier "B"; '
                        f'insert $l isa network-link, has identifier "{link}", '
                        "links (origin: $a, destination: $b);"
                        for link in ("L1", "L2")
                    ),
                    'match $a isa person, has identifier "A"; '
                    '$b isa person, has identifier "B"; $c isa person, has identifier "C"; '
                    'insert $l isa network-link, has identifier "L3", '
                    "links (origin: $b, destination: $c, participant: $a);",
                ):
                    clean_db.execute_query(query, transaction_type="write")
            facts = _Facts(clean_db)
            combos += _selection_matrix(db, m, facts, failures)
            combos += _intermediate_selects(db, m, facts, failures)
    print(f"selection matrix {transport}: {combos} combinations, {len(failures)} failures")
    assert not failures, "\n".join(failures)


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_group_keys_and_counts_live(
    clean_db: Database, generated_models: ModuleType, tmp_path: Path, transport: str
) -> None:
    m = generated_models
    with ExitStack() as stack:
        db: StepConnection = clean_db
        if transport == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)

        people = m.Person.all()
        counts = m.count(), m.count(people.nickname)
        total = people.reduce(*counts)
        by_five = people.group_by(5).reduce(*counts)
        by_name = people.group_by(people.nickname).reduce(m.count())
        assert db.read(total) == (0, 0)
        assert db.read(by_five) == []
        ada = db.write(m.Person.insert(_make_generated_person(m, "A", 7)).one())
        assert db.read(total) == (1, 0)
        assert db.read(by_five) == [(5, (1, 0))]
        assert db.read(by_name) == []
        db.write(m.Person.insert(_make_generated_person(m, "B", 20, nickname="Bea")))
        assert db.read(total) == (2, 1)
        assert db.read(by_five) == [(5, (2, 1))]
        assert db.read(by_name) == [(m.Nickname("Bea"), (1,))]
        assert db.read(people.reduce(m.count(people.iid), m.count(people.score))) == (2, 2)
        query = people.group_by(5, people.identifier).reduce(*counts)
        assert dict(db.read(query)) == {
            (5, m.Identifier("A")): (1, 0),
            (5, m.Identifier("B")): (1, 1),
        }
        for key in (
            True,
            5,
            1.5,
            Decimal("3.75"),
            "all",
            date(2026, 1, 3),
            datetime(2026, 1, 3, 4, 5),
            datetime(2026, 1, 3, 4, 5, tzinfo=UTC),
            timedelta(seconds=5),
            ada.iid,
            m.Score(5),
        ):
            ((group, result),) = db.read(people.group_by(key).reduce(*counts))
            assert type(group) is type(key) and group == key
            assert result == (2, 1) and all(type(value) is int for value in result)


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_optional_values_live(
    clean_db: Database, generated_models: ModuleType, tmp_path: Path, transport: str
) -> None:
    m = generated_models
    with ExitStack() as stack:
        db: StepConnection = clean_db
        if transport == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)

        for name, score, nick in (("A", 7, None), ("B", 20, "Bea")):
            stored = db.write(
                m.Person.insert(_make_generated_person(m, name, score, nickname=nick)).one()
            )
            person = m.Person.get(name)
            qualifying = m.functions.qualifying_score(person, 10)
            (row,) = db.read(m.select(person, person.identifier, person.nickname, qualifying))
            model, identifier, nickname, value = row
            assert model.iid == stored.iid and identifier.value == name
            assert db.read(m.select(person.nickname)) == [(nickname,)]
            assert db.read(m.select(qualifying)) == [(value,)]
            if nick is None:
                assert nickname is None and value is None
                assert db.read(m.select(person.nickname.length())) == [(None,)]
                assert db.read(m.select(qualifying + 1)) == [(None,)]
            else:
                assert type(nickname) is m.Nickname and nickname.value == nick
                assert value.value == score
                assert db.read(m.select(person.nickname.length()))[0][0].value == len(nick)
                assert db.read(m.select(qualifying + 1))[0][0].value == score + 1


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_explicit_role_rows_live(
    clean_db: Database, generated_models: ModuleType, tmp_path: Path, transport: str
) -> None:
    m = generated_models
    for name in ("A", "B"):
        clean_db.write(m.Person.insert(_make_generated_person(m, name, 1)))
    start, end = m.Person.get("A"), m.Person.get("B")
    with ExitStack() as stack:
        db: StepConnection = clean_db
        if transport == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)

        (written,) = db.write(
            m.NetworkLink.insert(
                identifier="link", origin=start, destination=end, participant=[start, end]
            )
        )
        (fetched,) = db.read(m.NetworkLink.all())
        player = m.Person.all()
        link = m.NetworkLink.where(m.NetworkLink.participant == player)
        assert [row.iid for row in db.read(link)] == [written.iid, written.iid]
        with pytest.raises(TypeBridgeError) as refused:
            db.read(link.one())
        assert refused.value.code == "query_model_exactly_one"
        rows = db.read(m.select(link, player))
        assert sorted(person.identifier.value for _, person in rows) == ["A", "B"]
        for relation in (written, fetched, *(row[0] for row in rows)):
            assert relation.iid == written.iid
            assert sorted(person.identifier.value for person in relation.participant) == ["A", "B"]


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_firing_live(
    clean_db: Database,
    generated_models: ModuleType,
    tmp_path: Path,
    transport: str,
) -> None:
    m = generated_models
    for name in ("A", "B"):
        clean_db.write(m.Person.insert(_temporal_person(m, name, 7)))
    clean_db.execute_query(
        'match $p isa person, has identifier "A"; insert $e isa event, links (subject: $p); '
        "$r isa container, links (item: $e);",
        transaction_type="write",
    )
    with ExitStack() as stack:
        if transport == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)
        else:
            db = m.connect(_direct_policy(m, clean_db))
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
        ((person,),) = db.read(m.select(pin))
        assert type(person) is m.Person and person.iid is not None
        assert db.read(m.select(m.Person.get("missing"))) == []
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
        # Beside the identifiers alone, each row carries its own events.
        subjects = {
            identifier.value: [event.subject.identifier.value for event in related]
            for identifier, related in db.read(m.select(people.identifier, m.collect(events)))
        }
        assert subjects == {"A": ["A"], "B": []}

        # A literal insert answers a list; one() answers the counter.
        with db.write() as tx:
            created = tx.stage(m.Counter.insert(counter_value=3).one())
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
        # A literal put answers TypeDB's rows: both counters equal to it.
        assert {row.iid for row in db.write(m.Counter.put(counter_value=3))} == {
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
        assert unavailable.value.code == "transaction_rolled_back"
        failed = None
        with pytest.raises(TypeBridgeError) as commit_failed:
            with db.write() as tx:
                failed = tx.stage(m.Counter.all().set(counter_value=9).one())
        assert failed is not None
        with pytest.raises(TypeBridgeError) as unavailable:
            failed.result()
        assert unavailable.value.code == commit_failed.value.code
        assert db.read(m.Counter.all().count()) == 2
        removed = db.write(m.Counter.all().delete())
        assert len(removed) == 2 and all(
            row.deleted and row.counter_value.value == 3 for row in removed
        )
        assert db.read(m.Counter.all()) == []
        empty = m.Counter.all()
        assert db.read(empty.reduce(m.count(), m.min_(empty.counter_value))) == (0, None)

        # Every statement answers TypeDB's rows: a literal insert a list of
        # one counter. Behind a match of both people it runs once per row:
        # two counters, each answered.
        inserted = db.write(m.Counter.insert(counter_value=7))
        assert isinstance(inserted, list) and [c.counter_value.value for c in inserted] == [7]
        behind = db.write(m.plan(people, m.Counter.insert(counter_value=9)))
        assert isinstance(behind, list) and [c.counter_value.value for c in behind] == [9, 9]
        assert len({c.iid for c in behind}) == 2
        assert db.read(m.Counter.where(m.Counter.counter_value == 9).count()) == 2


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_generated_step_async_policy_live(
    clean_db: Database, generated_models: ModuleType, tmp_path: Path, transport: str
) -> None:
    m = generated_models
    counts = m.Counter.all()
    with ExitStack() as stack:
        if transport == "direct":
            policy = _direct_policy(m, clean_db)
            sync = m.connect(policy)
            stack.callback(sync.close)
            connect = functools.partial(m.connect_async, policy)
        else:
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            sync = m.connect_proxy(endpoint)
            connect = functools.partial(m.connect_proxy_async, endpoint)

        async def check() -> None:
            db = await connect()
            try:
                first = await db.write(m.Counter.insert(counter_value=1).one())
                async with db.write() as tx:
                    second = tx.stage(m.Counter.insert(counter_value=2).one())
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
                missing = m.Counter.where(m.Counter.counter_value == 99)
                assert await sibling.read(missing) == []
                with pytest.raises(TypeBridgeError) as refused:
                    await sibling.read(counts)
                assert refused.value.code == "statement_count_limit"

                two = db.with_limits(QueryExecutionResourceLimits(statements=2))
                async with two.read() as tx:
                    both = tx.stage(counts.count())
                    empty = tx.stage(missing)
                assert (both.result(), empty.result()) == (2, [])
                with pytest.raises(TypeBridgeError) as refused:
                    async with two.write() as tx:
                        tx.stage(m.Counter.insert(counter_value=3).count())
                        tx.stage(counts)
                assert refused.value.code == "statement_count_limit"
                assert await db.read(counts.count()) == 2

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
                    assert failed.value.code == "provider_cancelled"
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
    (equal,) = clean_db.read(person)
    assert equal.n >= equal.big
    assert equal.n == equal.big
    assert not (equal.n != equal.big)
    assert clean_db.read(m.Person.where(m.Person.n == m.Person.big)) == [equal]

    clean_db.write(person.set(big=4))
    (different,) = clean_db.read(m.Person.where(m.Person.n != m.Person.big))
    assert different.n != different.big
    assert not (different.n == different.big)
    assert different.iid == equal.iid and different != equal


@contextmanager
def _routed(
    clean_db: Database, m: ModuleType, define: str, tmp_path: Path, route: str
) -> Iterator[StepConnection]:
    clean_db.execute_query((ACCEPTANCE_DIRECTORY / define).read_text(), transaction_type="schema")
    with ExitStack() as stack:
        db: StepConnection = clean_db
        if route == "proxy":
            endpoint = stack.enter_context(
                _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "requests.jsonl")
            )
            db = m.connect_proxy(endpoint)
        yield db


@pytest.fixture(params=["direct", "proxy"])
def inheritance_connection(
    clean_db: Database,
    inheritance_models: ModuleType,
    tmp_path: Path,
    request: pytest.FixtureRequest,
) -> Iterator[StepConnection]:
    with _routed(
        clean_db, inheritance_models, "schema-python-step-inheritance.tql", tmp_path, request.param
    ) as db:
        yield db


@pytest.fixture(scope="module")
def embedding_shop(tmp_path_factory: pytest.TempPathFactory) -> Iterator[ModuleType]:
    with _step_package(
        tmp_path_factory.mktemp("step-embedding"), "schema-shop-embedding.yaml", "embedding_shop"
    ) as models:
        yield models


@pytest.mark.parametrize("route", ["direct", "proxy"])
def test_cokes_embedding_is_written_replaced_and_cleared_live(
    clean_db: Database, embedding_shop: ModuleType, tmp_path: Path, route: str
) -> None:
    """The shop's Coke carries an embedding (TypeDB 3.16): written by an
    insert, read back with the same float32 bits, found by equality, replaced
    by `set` and cleared by `set(embedding=None)`. A length-3 embedding is a
    value of another type, refused at its field before anything is sent."""

    def float32_bits(values: tuple[float, ...] | list[float]) -> bytes:
        return struct.pack(f"<{len(values)}f", *values)

    m = embedding_shop
    with _routed(clean_db, m, "schema-shop-embedding.tql", tmp_path, route) as db:
        coke = [0.9, 0.1, 0.0, 0.0]
        db.write(m.Item.insert(name="Coke", embedding=coke))
        db.write(m.Item.insert(name="Pen"))
        (read,) = db.read(m.Item.get("Coke"))
        assert float32_bits(read.embedding.value) == float32_bits(coke)

        # TypeDB takes no vector in a `let`: the value is written as it is.
        # Host integers are float32 elements, as in TypeDB's own
        # `vector([0, 1, 0, 0], "float32")`.
        drink = [0, 1, 0, 0]
        replace = m.Item.get("Coke").set(embedding=drink)
        assert "update $item has embedding == $embedding;" in str(replace.explain())
        db.write(replace)
        (read,) = db.read(m.Item.get("Coke"))
        assert read.embedding.value == (0.0, 1.0, 0.0, 0.0)
        # A vector compares by equality: only Coke has this one. Pen has none,
        # so it neither equals nor differs.
        assert db.read(m.Item.where(m.Item.embedding == drink)) == [read]
        bound = m.Item.get("Coke")
        assert db.read(bound.where(bound.embedding == drink)) == [read]
        assert db.read(bound.where(bound.embedding != drink)) == []
        assert db.read(m.Item.where(m.Item.embedding != drink)) == []

        item = {"kind": "entity", "label": "item"}
        field = [
            {"kind": "type", "value": item},
            {"kind": "field", "value": {"attribute": "embedding", "owner": item}},
        ]
        attribute = [{"kind": "type", "value": {"kind": "attribute", "label": "embedding"}}]
        for vector, code in (
            ([1.0, 0.0, 0.0], "wrong_scalar_domain"),
            ([], "invalid_canonical_scalar"),
            ([float("nan"), 0.0, 0.0, 0.0], "invalid_canonical_scalar"),
            ([0.0] * 65536, "invalid_canonical_scalar"),
        ):
            with pytest.raises(TypeBridgeError) as alone:
                m.Embedding(vector)
            assert (alone.value.code, alone.value.path) == (code, attribute)
            with pytest.raises(TypeBridgeError) as constructed:
                m.Item(name="Pepsi", embedding=vector)
            with pytest.raises(TypeBridgeError) as inserted:
                m.Item.insert(name="Pepsi", embedding=vector).explain()
            with pytest.raises(TypeBridgeError) as replaced:
                db.write(m.Item.get("Coke").set(embedding=vector))
            for refused in (constructed, inserted, replaced):
                assert (refused.value.code, refused.value.path) == (code, field)
            # A filter checks its literal as a value, not as the field's: a
            # length-3 vector is well formed and the plan refuses the
            # comparison; a malformed one names the compared field, on the
            # model and on a bound item alike.
            for query in (
                lambda: m.Item.where(m.Item.embedding == vector).explain(),
                lambda: m.Item.where(m.Item.embedding != vector).explain(),
                lambda: bound.where(bound.embedding == vector).explain(),
                lambda: bound.where(bound.embedding != vector).explain(),
            ):
                with pytest.raises(TypeBridgeError) as filtered:
                    query()
                if len(vector) == 3:
                    assert filtered.value.code == "query_plan_value_type_mismatch"
                else:
                    assert (filtered.value.code, filtered.value.path) == (code, field)
        assert db.read(m.Item.get("Coke")) == [read]

        db.write(m.Item.get("Coke").set(embedding=None))
        (read,) = db.read(m.Item.get("Coke"))
        assert read.embedding is None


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

    # The parent relation and the parent player find both subtypes through
    # the inherited role; the exact parent relation has no such deal.
    assert db.read(m.Deal.where(m.Deal.seller == m.Person.get("B"))) == [sale]
    assert db.read(m.Deal.exact().where(m.Deal.seller == m.Person.get("B"))) == []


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

    # Every row's put runs in order and answers its company: B twice, as
    # the four raw puts in that order answer.
    put = m.Company.put([b, a, b, c])
    for _ in range(2):
        assert sorted(db.write(put), key=lambda row: row.cid.value) == [
            rows[2],
            rows[1],
            rows[1],
            rows[0],
        ]
    assert db.write(m.Company.put([])) == []
    assert db.read(m.Company.all().count()) == 3

    with pytest.raises(TypeBridgeError):
        with db.write() as tx:
            tx.stage(m.Company.insert([m.Company(cid="before")]))
            tx.stage(m.Company.insert([m.Company(cid="pending"), a]))
    assert db.read(m.Company.get("before")) == []
    assert db.read(m.Company.get("pending")) == []
    assert db.read(m.Company.get("A")) == [rows[2]]

    # Counted, D (named) and E (unnamed) are two statements, each ending in
    # `reduce $n = count;`; their counts add up to the rows written.
    counted = m.Company.insert([m.Company(cid="D", name="delta"), m.Company(cid="E")]).count()
    assert len(counted.plan_bytes()) == 2
    assert db.write(counted) == 2
    assert db.write(m.Company.insert([]).count()) == 0
    assert db.read(m.Company.all().count()) == 5

    # Alpha deals for 15, nobody for 3 and Charlie for 7, each row naming
    # its seller by key: one statement, and TypeDB writes a deal for each
    # seller its match finds, two, as raw given rows behind a match do.
    def deals() -> Any:
        return m.Deal.insert(
            [
                m.Deal.insert(n=15, seller=m.Company.get("A")),
                m.Deal.insert(n=3, seller=m.Company.get("nobody")),
                m.Deal.insert(n=7, seller=m.Company.get("C")),
            ]
        )

    before = db.read(m.Deal.all().count())
    assert len(deals().count().plan_bytes()) == 1
    assert db.write(deals().count()) == 2
    assert sorted(deal.n.value for deal in db.write(deals())) == [7, 15]
    assert db.read(m.Deal.all().count()) == before + 4
    with pytest.raises(TypeError):
        m.Deal.insert([m.Deal.put(n=1, seller=m.Company.get("A"))])


def test_generated_step_iid_set_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    acme, globex = db.write(m.Company.insert([m.Company(cid="acme"), m.Company(cid="globex")]))
    db.write(m.Company.insert([m.Company(cid="initech")]))
    # Acme and Globex by IID, Acme named twice: raw `{ $c iid ACME; } or
    # { $c iid GLOBEX; } or { $c iid ACME; }` answers the two companies.
    chosen = m.Company.where(m.Company.iid.in_([acme.iid, globex.iid, acme.iid]))
    assert sorted(company.cid.value for company in db.read(chosen)) == ["acme", "globex"]
    assert db.read(chosen.count()) == 2
    # TypeQL has no empty `or`: an empty set matches nothing, is not sent,
    # and deletes nothing.
    nobody = m.Company.where(m.Company.iid.in_([]))
    assert nobody.explain().steps == []
    assert db.read(nobody) == []
    assert db.write(nobody.delete().count()) == 0
    assert db.read(m.Company.all().count()) == 3

    # Initech is deleted: raw `{ $c iid ACME; } or { $c iid INITECH; }`
    # matches Acme alone, so a write over both IIDs changes Acme alone.
    (gone,) = db.write(m.Company.get("initech").delete())
    both = m.Company.where(m.Company.iid.in_([acme.iid, gone.iid]))
    (renamed,) = db.write(both.set(name="Acme Inc"))
    assert (renamed.iid, renamed.cid.value, renamed.name.value) == (acme.iid, "acme", "Acme Inc")
    # A company named by its IID takes a new key as any other value; a key
    # another company holds is refused, and nothing changes.
    (rekeyed,) = db.write(both.set(cid="acme-2"))
    assert (rekeyed.iid, rekeyed.cid.value) == (acme.iid, "acme-2")
    with pytest.raises(TypeBridgeError) as refused:
        db.write(both.set(cid="globex", name="Globex"))
    assert refused.value.failure is not None and refused.value.failure.code == "CNT9"
    companies = m.Company.all()
    assert db.read(companies.sort(companies.cid)) == [rekeyed, globex]
    (deleted,) = db.write(both.delete())
    assert deleted.deleted and deleted.iid == acme.iid
    assert db.write(both.set(name="again")) == []
    assert db.write(both.delete().count()) == 0
    assert db.read(m.Company.all()) == [globex]


def test_generated_step_bulk_put_zones_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    east = m.Meeting(zoned="2026-01-01T09:00:00+09:00")
    utc = m.Meeting(zoned="2026-01-01T00:00:00Z")
    rows = db.write(m.Meeting.put([east, utc]))
    assert len(rows) == 2 and rows[0].iid != rows[1].iid
    assert {row.zoned.canonical for row in rows} == {east.zoned.canonical, utc.zoned.canonical}
    # Each row's put runs on its own, as TypeDB runs given rows: a new key
    # put twice inserts twice, and the key refuses the second.
    later = m.Meeting(zoned="2026-01-02T00:00:00Z")
    with pytest.raises(TypeBridgeError):
        db.write(m.Meeting.put([later, later]))
    assert db.read(m.Meeting.all().count()) == 2


def test_generated_step_zoned_key_lookup_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    for model in (m.Meeting, m.Webinar):
        assert not hasattr(model, "get")
        assert not hasattr(model, "get_exact")
    webinar = db.write(m.Webinar.insert(zoned="2026-01-01T00:00:00Z").one())
    assert db.read(m.Meeting.where(m.Meeting.zoned == webinar.zoned)) == [webinar]
    assert db.read(m.Webinar.where(m.Webinar.zoned == "2026-02-01T00:00:00Z")) == []


def test_generated_step_thing_function_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    employee = db.write(m.Employee.insert(code="E").one())
    seller = m.Employee.get("E")
    db.write(m.SpecialDeal.insert(seller=seller, n=7))
    db.write(m.SpecialDeal.insert(seller=seller, n=11))
    sales = (
        m.SpecialDeal.where(m.SpecialDeal.seller == seller).sort(m.SpecialDeal.n.desc()).limit(1)
    )
    total = m.functions.seller_total(sales, seller, 2)
    assert isinstance(total, model_values.Scalar)
    ((amount,),) = db.read(m.select(total))
    assert type(amount) is model_values.Integer and amount.value == 13
    with pytest.raises(TypeError, match="Person binding"):
        m.functions.seller_total(sales, employee, 2)


def test_generated_step_iid_lookup_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    employee = db.write(m.Employee.insert(code="E").one())
    seller = m.Employee.get("E")
    assert db.read(seller) == [employee]
    (deal,) = db.write(m.Deal.insert(seller=seller))
    people = m.Person.where(m.Person.iid == employee.iid)
    assert db.read(people) == [employee] and type(db.read(people.first())) is m.Employee
    assert db.read(m.Deal.where(m.Deal.iid == deal.iid).first()) == deal
    assert db.read(m.Person.where(m.Person.iid == deal.iid).first()) is None


def test_generated_step_clear_optional_fields_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    created = db.write(m.Employee.insert(code="E", name="before", n=3, nick="keep").one())
    other = db.write(m.Employee.insert(code="F", name="unaffected").one())
    employee = m.Employee.get("E")
    present = employee.where(employee.n.present())
    (updated,) = db.write(present.set(name=None, big=present.n, n=None))
    assert db.read(employee) == [updated] and updated.iid == created.iid
    assert updated.name is None and updated.n is None
    assert updated.big.value == 3 and updated.nick.value == "keep"
    assert db.write(employee.set(name=None)) == [updated]
    assert db.read(m.Employee.get("F")) == [other]


def test_step_mixed_set_and_clear_skips_a_person_without_the_operand_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    # The new n reads n, which E lacks: as TypeQL's `has`, E is not a row,
    # so neither its name nor its n is written.
    m, db = inheritance_models, inheritance_connection
    without_n = db.write(m.Employee.insert(code="E", name="keep").one())
    with_n = db.write(m.Person.insert(code="P", name="clear", n=3).one())
    (updated,) = db.write(m.Person.all().set(name=None, n=m.Person.n + 1))
    assert updated.iid == with_n.iid and updated.name is None and updated.n.value == 4
    assert db.read(m.Employee.get("E")) == [without_n]


def test_generated_step_inherited_writes_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    with db.write() as tx:
        inserted = tx.stage(m.Employee.insert(code="E", name="before", nick="own").one())
        put = tx.stage(m.Employee.put(code="E", name="before", nick="own"))
    created = inserted.result()
    assert put.result() == [created]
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
    (loaded,) = db.read(employee)
    assert loaded == updated
    assert (loaded.code.value, loaded.name.value, loaded.nick.value) == ("E", "after", "own")


def test_step_bulk_limit_rolls_back_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    # Three products with an n, then three without: a statement each.
    rows = [m.Product(code=str(i), n=i if i < 3 else None) for i in range(6)]
    insert = m.Product.insert(rows)
    assert [step["plan"]["given"]["row_count"] for step in insert.explain().steps] == [3, 3]
    with pytest.raises(TypeBridgeError) as caught:
        db.with_limits(QueryExecutionResourceLimits(items=3)).write(insert)
    outcome = caught.value.code, db.read(m.Product.all().count())
    assert outcome == ("processed_item_limit", 0), outcome


def _conditions(m: ModuleType, count: int) -> Any:
    """A read of `count` conditions: 130 pass the default Boolean-term ceiling."""
    return m.Person.where(*[m.Person.code != str(n) for n in range(count)])


def _query_limit_code(db: StepConnection, statement: Any) -> str | None:
    try:
        assert db.read(statement) == []
    except TypeBridgeError as error:
        return error.code
    return None


def test_step_connection_query_limits_live(
    clean_db: Database, inheritance_models: ModuleType, tmp_path: Path
) -> None:
    """A connection's `query_limits` bound its steps, raised and lowered. Without
    them a step has the default ceilings, and a server keeps its own."""
    m = inheritance_models
    clean_db.execute_query(
        (ACCEPTANCE_DIRECTORY / "schema-python-step-inheritance.tql").read_text(),
        transaction_type="schema",
    )
    few, many, refused = _conditions(m, 10), _conditions(m, 130), "query_plan_write_term_limit"
    # 256 selected slots are the policy's own default, not a step's: kept when given.
    wide = m.select(*[m.Person.all().code] * 17)
    raised, slots = QueryLimits(boolean_terms=512), QueryLimits(selected_slots=256)
    lowered = QueryLimits(boolean_terms=8)
    with (
        _generated_proxy_server(clean_db, m, tmp_path, tmp_path / "default.jsonl") as default,
        _generated_proxy_server(
            clean_db,
            m,
            tmp_path,
            tmp_path / "raised.jsonl",
            {"boolean_terms": 512, "selected_slots": 256},
        ) as server,
        ExitStack() as opened,
    ):

        def direct(limits: QueryLimits | None) -> StepConnection:
            db = m.connect(
                _direct_policy(m, clean_db, **({"query_limits": limits} if limits else {}))
            )
            opened.callback(db.close)
            return db

        def proxy(endpoint: str, limits: QueryLimits | None) -> StepConnection:
            return m.connect_proxy(endpoint, **({"query_limits": limits} if limits else {}))

        def codes(db: StepConnection) -> tuple[str | None, str | None]:
            return _query_limit_code(db, few), _query_limit_code(db, many)

        for connection in (direct, partial(proxy, server)):
            assert codes(connection(None)) == (None, refused)
            assert codes(connection(raised)) == (None, None)
            assert codes(connection(lowered)) == (refused, refused)
            assert _query_limit_code(connection(None), wide) == "query_plan_output_limit"
            assert _query_limit_code(connection(slots), wide) is None
        assert codes(proxy(default, raised)) == (None, refused)
    # A plan inspected alone has no connection.
    with pytest.raises(TypeBridgeError, match=refused):
        many.explain()


@pytest.mark.parametrize(
    "model,subtype,fields",
    [
        ("Person", "Employee", {"code": "E"}),
        ("Meeting", "Webinar", {"zoned": "2026-01-01T00:00:00Z"}),
    ],
    ids=["key", "zoned-key"],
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
    extra = {"nick": "Eve"} if subtype == "Employee" else {}
    stored = db.write(child.insert(**fields, **extra).one())
    (key,) = fields.values()
    if model == "Meeting":
        # Distinct zones can compare equal. These lookups cannot pin a single model.
        assert not hasattr(parent, "get_exact")
        assert db.read(parent.where(parent.zoned == key)) == [stored]
        assert db.read(parent.exact().where(parent.zoned == key)) == []
    else:
        assert db.read(parent.get(key)) == [stored]
        assert db.read(parent.get_exact(key)) == []
        assert db.read(child.get_exact(key)) == [stored]

    (row,) = db.write(parent.put(**fields))
    assert type(row) is child and row.iid == stored.iid
    assert row == stored
    assert db.write(parent.put(parent(**fields))) == [stored]
    with pytest.raises(TypeBridgeError) as refused:
        db.write(parent.put_exact(**fields))
    assert refused.value.code == "provider_operation_failed"
    assert db.read(parent.all()) == [stored]


def test_step_bulk_put_scope_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    webinar = db.write(m.Webinar.insert(zoned="2026-01-01T00:00:00Z").one())
    existing = m.Meeting(zoned=webinar.zoned)
    fresh = m.Meeting(zoned="2026-01-02T00:00:00Z")
    for rows in ([existing], [m.Meeting.put(zoned=webinar.zoned)]):
        assert db.write(m.Meeting.put(rows)) == [webinar]
    for exact in (
        m.Meeting.put_exact([fresh, existing]),
        m.Meeting.put_exact([m.Meeting.put_exact(zoned=webinar.zoned)]),
    ):
        with pytest.raises(TypeBridgeError) as refused:
            db.write(exact)
        assert refused.value.code == "provider_operation_failed"
        assert db.read(m.Meeting.all()) == [webinar]
    with pytest.raises(TypeError, match="put_exact"):
        m.Meeting.put_exact([m.Meeting.put(zoned=webinar.zoned)])
    (created,) = db.write(m.Meeting.put([fresh]))
    assert type(created) is m.Meeting and created.zoned == fresh.zoned
    assert db.write(m.Meeting.put_exact([created])) == [created]


def test_step_keyless_put_returns_subtype_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    db.write(m.Person.insert(code="S"))
    seller = m.Person.get("S")
    (stored,) = db.write(m.SpecialDeal.insert(seller=seller, n=4))
    (result,) = db.write(m.Deal.put(seller=seller, n=4))
    assert type(result) is m.SpecialDeal and result.iid == stored.iid
    assert result == stored
    assert db.read(m.Deal.all()) == [stored]

    (created,) = db.write(m.Deal.put_exact(seller=seller, n=4))
    assert type(created) is m.Deal and created.iid != stored.iid
    assert db.write(m.Deal.put_exact(seller=seller, n=4)) == [created]
    rows = db.write(m.Deal.put(seller=seller, n=4))
    assert len(rows) == 2 and {row.iid for row in rows} == {stored.iid, created.iid}
    assert db.read(m.Deal.all().count()) == 2


def test_step_optional_select_keeps_an_owner_without_the_related_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    stored = db.write(m.Employee.insert(code="E").one())
    owner = m.Employee.get("E")
    related = m.SpecialDeal.where(m.SpecialDeal.seller == owner)
    assert db.read(m.select(owner, m.optional(related))) == [(stored, None)]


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
) -> Callable[..., None]:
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

    def apply(
        callback: Callable[[MigrationTransaction], None], database: Database = direct
    ) -> None:
        catalog.register("derive-gender", callback, lambda tx: None)
        preview = catalog.preview_apply([initial], [data])
        approvals = preview.approval_builder()
        approvals.approve(0)
        preview.authorize(approvals.finish()).execute(core_database_for(database), "callback")

    return apply


def test_step_callback_reports_the_first_cause_live(
    callback_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
    apply_callback: Callable[..., None],
) -> None:
    """A callback that swallows a failed step leaves its transaction
    rollback-only: a later write in it and the migration itself report the
    first failure's typed cause, and nothing is stored."""
    person = callback_models.Person
    observed = []
    later = []

    def swallow(tx: MigrationTransaction) -> None:
        with pytest.raises(TypeBridgeError) as proof:
            tx.execute(person.all().set(gender="updated").one())
        observed.append(proof.value.code)
        with pytest.raises(TypeBridgeError) as refused:
            tx.execute(person.all().set(gender="later"))
        later.append(refused.value.code)

    with pytest.raises(TypeBridgeError) as caught:
        apply_callback(swallow)
    assert observed == ["query_model_exactly_one"]
    assert later == ["query_model_exactly_one"]
    assert caught.value.code == "query_model_exactly_one", f"callback diagnostic: {caught.value}"
    _, client = callback_connection
    assert [(p.ssn.value, p.gender) for p in client.read(person.all().sort(person.ssn))] == [
        ("A", None),
        ("B", None),
    ]


def test_step_callback_reports_failed_raw_transaction_live(
    callback_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
    apply_callback: Callable[..., None],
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


@pytest.mark.parametrize(
    "options,expected",
    [({}, "query_plan_write_term_limit"), ({"query_limits": QueryLimits(boolean_terms=512)}, 2)],
    ids=["default", "raised"],
)
def test_step_callback_query_limits_live(
    callback_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
    apply_callback: Callable[..., None],
    options: dict[str, object],
    expected: object,
) -> None:
    """A migration callback's steps have the migrating connection's `query_limits`."""
    m = callback_models
    many = m.Person.where(*[m.Person.ssn != str(n) for n in range(130)]).count()
    observed: list[object] = []

    def callback(tx: MigrationTransaction) -> None:
        try:
            observed.append(tx.execute(many))
        except TypeBridgeError as error:
            observed.append(error.code)

    migrating = m.connect(_direct_policy(m, callback_connection[0], **options))
    try:
        apply_callback(callback, migrating)
    finally:
        migrating.close()
    assert observed == [expected]


@pytest.mark.parametrize("operation", ["read", "write"])
def test_step_callback_reports_foreign_package_live(
    inheritance_models: ModuleType,
    callback_connection: tuple[Database, StepConnection],
    apply_callback: Callable[..., None],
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


def test_generated_step_abstract_parent_set_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    employee = db.write(m.Employee.insert(code="E", name="before").one())
    (updated,) = db.write(m.Party.where(m.Party.name == "before").set(name="after"))
    assert type(updated) is m.Employee and updated.iid == employee.iid
    assert updated.name.value == "after" and db.read(m.Employee.get("E")) == [updated]


def test_generated_step_sort_drops_a_person_without_its_key_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    # A sort binds its key as TypeQL's `has`: B, without an n, is not a row.
    m, db = inheritance_models, inheritance_connection
    for code, fields in (("A", {"n": 3}), ("B", {}), ("C", {"n": 1})):
        db.write(m.Person.insert(code=code, **fields))
    assert len(db.read(m.Person.all())) == 3
    ordered = db.read(m.Person.all().sort(m.Person.n))
    assert [p.code.value for p in ordered] == ["C", "A"]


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


@pytest.mark.parametrize("negated", [False, True], ids=["is", "not-is"])
def test_generated_step_type_filtered_models_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection, negated: bool
) -> None:
    m, db = inheritance_models, inheritance_connection
    person = db.write(m.Person.insert(code="P").one())
    employee = db.write(m.Employee.insert(code="E").one())
    family = m.Person.all()
    assert db.read(family.where(family.is_(m.Person)).count()) == 2
    assert db.read(family.where(family.is_exact(m.Person))) == [person]
    condition = family.is_(m.Employee)
    assert db.read(family.where(~condition if negated else condition)) == [
        person if negated else employee
    ]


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


def test_computed_comparisons_remain_in_their_match_branch_live(
    inheritance_models: ModuleType, inheritance_connection: StepConnection
) -> None:
    m, db = inheritance_models, inheritance_connection
    person = m.Person
    db.write(person.insert(code="absent", big=1))
    db.write(person.insert(code="small", n=1, tag=["a"]))
    db.write(person.insert(code="mixed", n=4, tag=["a", "bb"]))
    db.write(person.insert(code="both", n=5, big=1, tag=["ccc"]))
    db.write(person.insert(code="huge", n=8, tag=["ccc", "dddd"]))

    computed = person.n + 1
    high = computed > 2
    marked = person.big > 0
    length = person.tag.length() + 1
    # Native fetch and reduce count can differ for an OR with overlapping
    # arms. Check both answers against the corresponding TypeQL on 3.16.
    for condition, expected, count in [
        (marked | high, ["absent", "both", "both", "huge", "mixed"], 4),
        (~high, ["absent", "small"], 2),
        (~(marked | high), ["small"], 1),
        (marked | ((computed > 2) & (computed < 7)), ["absent", "both", "both", "mixed"], 3),
        (marked | (length > 2), ["absent", "both", "both", "huge", "huge", "mixed"], 4),
        (~(length > 2), ["absent", "small"], 2),
        (high | (length > 2), ["both", "huge", "huge", "mixed"], 3),
        ((length > 2) | high, ["both", "huge", "mixed"], 3),
        ((person.tag > "a") | (person.n > 1), ["both", "huge", "mixed"], 3),
        ((person.n > 1) | (person.tag > "a"), ["both", "huge", "huge", "mixed"], 3),
        # Each use of a Python expression reads the field afresh. Only
        # "mixed" has one tag of length > 1 and another of length < 2.
        ((person.code == "none") | ((length > 2) & (length < 3)), ["mixed"], 1),
    ]:
        query = person.where(condition)
        assert sorted(row.code.value for row in db.read(query)) == expected
        assert db.read(query.count()) == count
    assert db.write(person.where(~high).set(flag=True).count()) == 2
    assert sorted(row.code.value for row in db.read(person.where(person.flag.present()))) == [
        "absent",
        "small",
    ]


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
            db.read(item.one()).stock.value,
            db.read(buyer.one()).balance.value,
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


def test_generated_relation_models_match_the_current_holder_of_the_key_live(
    clean_db: Database,
    shop_connections: tuple[
        ModuleType, StepConnection, Callable[[], Awaitable[AsyncStepConnection]]
    ],
) -> None:
    m, db, _ = shop_connections
    buyer = db.write(m.Account.insert(account_id="A", balance=100).one())
    old = db.write(m.Item.insert(sku="I1", stock=7).one())
    row = m.OrderLine(buyer=buyer, item=old, order_id="N1", quantity=1)
    text = row.to_json()
    assert json.loads(text) == {
        "buyer": {"account-id": "A"},
        "item": {"sku": "I1"},
        "order-id": "N1",
        "quantity": 1,
    }
    clean_db.execute_query(
        'match $a isa item, has sku "I1"; update $a has sku "I2";', transaction_type="write"
    )
    assert db.write(m.OrderLine.insert(row)) == []
    assert db.write(m.OrderLine.put(m.OrderLine.from_json(text))) == []
    assert db.read(m.Item.all().count()) == 1
    assert db.read(m.OrderLine.all().count()) == 0

    new = db.write(m.Item.insert(sku="I1", stock=3).one())
    assert old.iid != new.iid
    chosen = m.Item.where(m.Item.iid == old.iid)
    by_iid = db.write(m.OrderLine.insert(item=chosen).one())
    assert by_iid.item.iid == old.iid and by_iid.item.sku.value == "I2"
    db.write(m.OrderLine.all().delete())
    with pytest.raises(RuntimeError, match="cancel checkout"), db.write() as tx:
        tx.stage(m.OrderLine.insert(row))
        raise RuntimeError("cancel checkout")
    assert db.read(m.OrderLine.all().count()) == 0
    line = db.write(m.OrderLine.insert(row).one())
    assert line.item.iid == new.iid
    assert line.item.stock.value == 3
    assert line.to_json() == text
    again = db.write(m.OrderLine.put(m.OrderLine.from_json(text)).one())
    assert again.iid == line.iid

    # Remove the first relation and the original player. The stored key
    # on the stale model still finds its current holder in a list write.
    db.write(m.OrderLine.all().delete())
    db.write(m.Item.get("I2").delete())
    absent = m.OrderLine(item=m.Item(sku="missing"), order_id="N2")
    (line,) = db.write(m.OrderLine.insert([row, absent]))
    assert line.item.iid == new.iid
    stored = db.read(m.OrderLine.all().one())
    assert stored.item.iid == new.iid
    assert stored.buyer.iid == buyer.iid
    assert db.read(m.Item.all().count()) == 1
    assert db.read(m.Account.all().count()) == 1


def test_generated_step_repeated_relation_rows_live(
    shop_connections: tuple[
        ModuleType, StepConnection, Callable[[], Awaitable[AsyncStepConnection]]
    ],
) -> None:
    m, db, _ = shop_connections
    db.write(m.Account.insert(account_id="A"))
    for sku in ("book", "pen"):
        db.write(m.Item.insert(sku=sku))
    buyer = m.Account.get("A")
    db.write(m.OrderLine.insert(order_id="N1", buyer=buyer, item=m.Item.get("pen")))
    db.write(m.OrderLine.insert(order_id="N2", item=m.Item.get("book")))
    db.write(m.OrderLine.insert(order_id="N3", buyer=buyer))

    # Dropping the item column leaves each line twice. Fetching its players
    # must preserve both occurrences, including a line with a missing role.
    lines, items = m.OrderLine.all(), m.Item.all()
    pairs = m.cross(lines, items).sort(lines.order_id, items.sku)
    selected = m.select(lines)
    before = [line for (line,) in db.read(m.plan(pairs, selected))]
    assert [line.order_id.value for line in before] == ["N1", "N1", "N2", "N2", "N3", "N3"]
    assert db.write(m.plan(pairs, selected, lines.set(quantity=1)).count()) == 6
    written = db.write(m.plan(pairs, selected, lines.set(quantity=2)))
    assert [line.iid for line in written] == [line.iid for line in before]
    assert all(line.quantity.value == 2 for line in written)
    assert [
        (
            line.buyer.account_id.value if line.buyer else None,
            line.item.sku.value if line.item else None,
        )
        for line in written
    ] == [("A", "pen")] * 2 + [(None, "book")] * 2 + [("A", None)] * 2
    with_buyer = m.OrderLine.where(m.OrderLine.buyer == buyer)
    assert db.read(with_buyer.count()) == 2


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

    # The caller can return lists with a write. A refusal of that
    # answer rolls the change back, including through a proxy.
    assert db.read(all_rows.first()) == rows[0]
    assert db.read(all_rows.offset(3).first()) is None
    assert db.read(all_rows.offset(2).one()) == rows[2]
    update = m.plan(parents.set(balance=5), all_rows)
    with pytest.raises(TypeBridgeError) as cardinality:
        db.write(update.one())
    assert cardinality.value.code == "query_model_exactly_one"
    assert all(account.balance is None for account in db.read(parents))
    with pytest.raises(TypeBridgeError) as too_many:
        with db.write() as tx:
            tx.stage(update)
            tx.stage(parents.one())
    assert too_many.value.code == "query_model_exactly_one"
    assert all(account.balance is None for account in db.read(parents))
    # Three rows of three cells plus seven members. A low limit stops
    # the provider's nested lists first. With room for those lists the
    # semantic meter still has to count every cell and member.
    for threshold, expected_code in [
        (5, "document_member_limit"),
        (15, "collected_concept_limit"),
    ]:
        with pytest.raises(TypeBridgeError) as limited:
            db.with_limits(QueryExecutionResourceLimits(collection_members=threshold)).write(update)
        assert limited.value.code == expected_code
        assert all(account.balance is None for account in db.read(parents))
    updated = db.write(update)
    verify(updated, ["A", "B", "C"])
    assert all(account.balance.value == 5 for account, _, _ in updated)
    after = db.write(m.plan(parents.set(balance=7), mixed))
    assert [line.iid if line else None for _, line, _ in after] == [
        line.iid if line else None for _, line, _ in mixed_rows
    ]
    for account, _, members in after:
        assert [str(line.iid) for line in members] == sorted(expected[account.account_id.value])
    assert all(account.balance.value == 7 for account in db.read(parents))

    # Both selected balances are 9. Each occurrence carries its own list
    # through the window, even without a selected account or account ID.
    selected = m.select(parents.balance, m.collect(lines)).sort(parents.account_id)
    last = db.write(m.plan(parents.set(balance=9), selected.offset(1).limit(2)))
    assert [amount.value for amount, _ in last] == [9, 9]
    assert [[str(line.iid) for line in group] for _, group in last] == [
        sorted(expected[name]) for name in ("B", "C")
    ]
    assert all(account.balance.value == 9 for account in db.read(parents))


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


def test_generated_temporal_fidelity_live(clean_db: Database, generated_models: ModuleType) -> None:
    m = generated_models
    authored: Any = _temporal_person(m, "temporal-fidelity", 2**63 - 1)
    person = clean_db.write(m.Person.insert(authored).one())
    query = (
        'match $p isa person, has identifier "temporal-fidelity", '
        "has val_datetime $d, has val_datetime_tz $z, has val_date $day, "
        'has val_duration $duration; fetch {"d": $d, "z": $z, "day": $day, "duration": $duration};'
    )
    before = clean_db.execute_query(query)
    temporal = ("val_datetime", "val_datetime_tz", "val_date", "val_duration")
    for field in temporal:
        assert getattr(person, field).canonical == getattr(authored, field).canonical
        # Beyond Python's range or precision, only the canonical text holds the value.
        with pytest.raises(ValueError, match="canonical"):
            _ = getattr(person, field).value
    assert person.val_decimal.value == Decimal("0.0000001")
    assert math.copysign(1.0, person.val_double.value) == -1.0
    assert m.Person.decode_snapshot(person.encode_snapshot()) == person
    dumped = person.model_dump()
    assert dumped["score"] == 2**63 - 1 and math.copysign(1.0, dumped["val_double"]) == -1.0
    assert all(dumped[field] == getattr(person, field).canonical for field in temporal)
    assert m.Person.model_validate_json(person.model_dump_json()).model_dump() == dumped

    # Each exact value finds its person, as authored and as read.
    for field in (*temporal, "val_decimal", "val_double", "score"):
        for value in (getattr(authored, field), getattr(person, field)):
            assert clean_db.read(m.Person.where(getattr(m.Person, field) == value)) == [person]

    # A set and a put leave the stored temporal values as they were.
    (updated,) = clean_db.write(
        m.Person.where(m.Person.val_datetime == person.val_datetime).set(score=2)
    )
    assert clean_db.write(m.Person.put(updated)) == [updated]
    assert clean_db.execute_query(query) == before

    offset = "2024-01-01T00:00:00.123456789+02:00"
    (moved,) = clean_db.write(
        m.Person.get("temporal-fidelity").set(val_datetime_tz=offset, score=-(2**63))
    )
    assert moved.val_datetime_tz.canonical == offset and moved.score.value == -(2**63)


@pytest.mark.parametrize("form", ["read", "canonical", "native"])
def test_temporal_values_work_in_every_form_live(
    clean_db: Database, generated_models: ModuleType, form: str
) -> None:
    m = generated_models
    person = clean_db.write(m.Person.insert(_make_generated_person(m, "temporal-forms", 1)).one())
    fields = ("val_date", "val_datetime", "val_datetime_tz", "val_duration")

    def operand(field: str) -> Any:
        read = getattr(person, field)
        if form == "read":
            return read
        return type(read)(read.canonical if form == "canonical" else read.value)

    for field in fields:
        assert clean_db.read(m.Person.where(getattr(m.Person, field) == operand(field))) == [person]
    # Writes take the same forms: a set and a put of every field, and a
    # delete filtered by one.
    values = {field: operand(field) for field in fields}
    (updated,) = clean_db.write(
        m.Person.where(m.Person.val_date == values["val_date"]).set(score=2, **values)
    )
    assert updated.score.value == 2
    assert clean_db.write(m.Person.put(updated.model_copy(update=values))) == [updated]
    clean_db.write(m.Person.where(m.Person.val_datetime == values["val_datetime"]).delete())
    assert clean_db.read(m.Person.all()) == []


def test_canonical_year_filters_live(clean_db: Database, generated_models: ModuleType) -> None:
    # A year past 9999 has no Python date; its canonical text filters.
    m = generated_models
    authored: Any = _make_generated_person(m, "canonical-year", 1)
    authored.val_date = m.ValDate("+10000-01-02")
    person = clean_db.write(m.Person.insert(authored).one())
    assert person.val_date.canonical == "+10000-01-02"
    assert clean_db.read(m.Person.where(m.Person.val_date == person.val_date)) == [person]


def test_named_zone_filters_match_raw_typeql_live(
    clean_db: Database, generated_models: ModuleType
) -> None:
    m = generated_models
    authored: Any = _make_generated_person(m, "named-filter", 1)
    authored.val_datetime_tz = m.ValDatetimeTz("2024-01-01T00:00:00+09:00[Asia/Seoul]")
    person = clean_db.write(m.Person.insert(authored).one())
    for value, literal in (
        (person.val_datetime_tz, "2024-01-01T00:00:00 Asia/Seoul"),
        (
            m.ValDatetimeTz(datetime.fromisoformat("2024-01-01T00:00:00+09:00")),
            "2024-01-01T00:00:00+09:00",
        ),
    ):
        raw = f'match $p isa person, has val_datetime_tz $a; $a == {literal}; fetch {{"iid": iid($p)}};'
        expected = clean_db.execute_query(raw)["answers"]
        assert isinstance(expected, list)
        found = clean_db.read(m.Person.where(m.Person.val_datetime_tz == value))
        if literal.endswith("Seoul"):
            assert len(found) == len(expected) == 1
        # The fixed offset is not asserted against the raw answer: TypeDB's
        # answer can depend on the query plan (orm-read finding 7).
        assert all(row == person for row in found)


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
    generated_models: ModuleType,
    credentials: dict[str, str],
) -> None:
    m = generated_models
    policy = m.DirectConnectionPolicy(
        clean_db.address,
        clean_db.database_name,
        http_port=clean_db.http_port,
        **credentials,
    )
    connection = None
    try:
        with pytest.raises(ValueError, match="username.*password"):
            connection = m.connect(policy)
    finally:
        if connection is not None:
            connection.close()


def test_generated_omitted_credentials_use_default_pair_live(
    clean_db: Database, generated_models: ModuleType
) -> None:
    m = generated_models
    connection = m.connect(
        m.DirectConnectionPolicy(
            clean_db.address, clean_db.database_name, http_port=clean_db.http_port
        )
    )
    try:
        assert connection.read(m.Counter.all().count()) == 0
    finally:
        connection.close()


def test_refused_statement_releases_its_transaction_before_close_live(
    clean_db: Database, generated_models: ModuleType, caplog: pytest.LogCaptureFixture
) -> None:
    m = generated_models
    for _ in range(20):
        db = m.connect(_direct_policy(m, clean_db))
        try:
            with pytest.raises(TypeBridgeError) as refused:
                db.read(m.Person.all().one())
            assert refused.value.code == "query_model_exactly_one"
        finally:
            db.close()
    # Close masks a native close failure as this warning.
    assert "Native database cleanup failed" not in caplog.text


def test_generated_delete_answers_stored_values_and_players_live(
    clean_db: Database, generated_models: ModuleType
) -> None:
    m = generated_models
    person = clean_db.write(m.Person.insert(_make_generated_person(m, "member", 17)).one())
    member = m.Person.get("member")
    clean_db.write(m.Membership.insert(member=member))

    # The membership comes back as stored, its member loaded and still there.
    (membership,) = clean_db.write(m.Membership.exact().delete())
    assert type(membership) is m.Membership and membership.deleted
    assert membership.member == person and not membership.member.deleted
    assert clean_db.read(m.Membership.exact()) == []
    assert clean_db.read(member) == [person]


@contextmanager
def _generated_proxy_server(
    clean_db: Database,
    generated: ModuleType,
    tmp_path: Path,
    trace: Path,
    query_limits: Mapping[str, int] | None = None,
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
                **({"SMOKE_QUERY_LIMITS": json.dumps(query_limits)} if query_limits else {}),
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
    _, provider_schema, _ = _acceptance_contract(clean_db)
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

    with TransactionContext(clean_db, TransactionType.WRITE) as transaction:
        transaction_person = _make_generated_person(generated, "person-4", 9)
        transaction_manager = generated.Person.manager(transaction)
        assert transaction_manager.insert(transaction_person).item is transaction_person

    rolled_back_person = _make_generated_person(generated, "person-rollback", 11)
    with pytest.raises(RuntimeError, match="generated rollback sentinel"):
        with TransactionContext(clean_db, TransactionType.WRITE) as transaction:
            rollback_manager = generated.Person.manager(transaction)
            assert rollback_manager.insert(rolled_back_person).item is rolled_back_person
            assert rollback_manager.get_by_iid(rolled_back_person.iid).iid == rolled_back_person.iid
            raise RuntimeError("generated rollback sentinel")
    assert (
        person_manager.filter(identifier=generated.Identifier("person-rollback")).exists() is False
    )

    with TransactionContext(clean_db, TransactionType.READ) as transaction:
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
            (27004051, core_database_for(clean_db).staged_transaction(commit_on_exit=False)),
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


def test_generated_direct_connection_answer_ceiling_live(
    clean_db: Database, generated_models: ModuleType
) -> None:
    m = generated_models
    clean_db.write(m.Counter.insert(counter_value=1))
    clean_db.write(m.Counter.insert(counter_value=2))
    counters = m.Counter.all()
    with ExitStack() as stack:

        def connect(answer_limits: QueryExecutionResourceLimits | None) -> StepConnection:
            db = m.connect(_direct_policy(m, clean_db, answer_limits=answer_limits))
            stack.callback(db.close)
            return db

        # A zero timeout ceiling means no deadline, not an expired one.
        no_deadline = connect(QueryExecutionResourceLimits(timeout_milliseconds=0))
        assert no_deadline.read(counters.count()) == 2
        # A one-item ceiling refuses as asking for one item does, and asking
        # for more does not widen it.
        unbounded = connect(None)
        assert len(unbounded.read(counters)) == 2
        with pytest.raises(TypeBridgeError) as asked:
            unbounded.with_limits(QueryExecutionResourceLimits(items=1)).read(counters)
        one_item = connect(QueryExecutionResourceLimits(items=1))
        with pytest.raises(TypeBridgeError) as ceiling:
            one_item.with_limits(QueryExecutionResourceLimits(items=100)).read(counters)
    assert (ceiling.value.category, ceiling.value.code) == (
        asked.value.category,
        asked.value.code,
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
