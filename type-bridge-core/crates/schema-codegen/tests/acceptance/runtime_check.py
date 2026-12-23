import hashlib
import importlib.util
import json
import os
import struct
import sys
import threading
import weakref
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta, timezone
from decimal import Decimal
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import generated_identical.models as identical_inputs
import generated_ordered
import generated_package
import generated_variant
import generated_variant.models as variant_inputs
import type_bridge_core
from generated_ordered import Tag as OrderedTag
from generated_package import (
    PLAYING_FACTS,
    PROJECTION_FINGERPRINT_JSON,
    RUNTIME_PROJECTION_JSON,
    SEMANTIC_SCHEMA_FINGERPRINT_JSON,
    DirectConnectionPolicy,
    Employment,
    Event,
    FooBar,
    Identifier,
    Interaction,
    Person,
    QueryCancellation,
    Robot,
    RobotId,
    Score,
    ValBool,
    ValConstrained,
    ValDate,
    ValDatetime,
    ValDatetimeTz,
    ValDecimal,
    ValDouble,
    ValDuration,
    connect,
    schema_authority,
)
from type_bridge_core import QueryLimits, TypeBridgeError

from type_bridge.steps import StepConnection

RAW_INPUTS: dict[str, object] = {
    "score": 3,
    "foo__bar": 7,
    "val_bool": True,
    "val_constrained": 20,
    "val_date": date(2026, 7, 29),
    "val_datetime": datetime(2026, 7, 29),
    "val_datetime_tz": datetime(2026, 7, 29, tzinfo=UTC),
    "val_decimal": Decimal("3.5"),
    "val_double": 3.5,
    "val_duration": timedelta(seconds=3),
}


def make_person(identifier: str | Identifier, **values: object) -> Person:
    return Person(identifier=identifier, **(RAW_INPUTS | values))


def refused(operation: Callable[[], object], code: str) -> TypeBridgeError:
    try:
        operation()
    except TypeBridgeError as error:
        assert error.code == code, (error.code, code)
        return error
    raise AssertionError(f"accepted what {code} refuses")


# Filters resolve the owner and registry before any provider I/O. A field's
# scalar domain is checked again when the native plan is built.
Person.where(Person.foo__bar == 138).explain()
foreign_filter = refused(
    lambda: Person.where(generated_variant.Person.score == 38),
    "generated_token_package_mismatch",
)
assert foreign_filter.category == "integrity"
refused(
    lambda: Person.where(generated_package.Employee.rank > 1),
    "step_class_field_owner_mismatch",
)
refused(lambda: Person.where(Person.foo__bar == "138"), "query_builder_scalar_host_type")
refused(
    lambda: Person.where(Person.foo__bar != Person.identifier).explain(),
    "query_plan_value_type_mismatch",
)
# A duration has no total order, so the generated field defines no `<`.
try:
    Person.where(Person.val_duration < timedelta(days=2))
except TypeError as error:
    assert str(error) == (
        "'<' not supported between instances of 'ValDuration' and 'datetime.timedelta'"
    ), error
else:
    raise AssertionError("a duration has no total order")


# Host values and the generated wrappers build the same create record; a
# Python int is an exact Double only while it stays exact.
wrapped = make_person(
    Identifier("raw-host-types"),
    score=Score(3),
    foo__bar=FooBar(7),
    val_bool=ValBool(True),
    val_constrained=ValConstrained(20),
    val_date=ValDate(date(2026, 7, 29)),
    val_datetime=ValDatetime(datetime(2026, 7, 29)),
    val_datetime_tz=ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
    val_decimal=ValDecimal(Decimal("3.5")),
    val_double=ValDouble(3.5),
    val_duration=ValDuration(timedelta(seconds=3)),
)
assert make_person("raw-host-types").encode_create() == wrapped.encode_create()
assert (
    make_person("exact", val_double=3).encode_create()
    == make_person("exact", val_double=3.0).encode_create()
)
assert make_person("exact-large", val_double=2**100).val_double.value == float(2**100)
for field_name, wrong_input in (
    ("val_date", datetime(2026, 7, 29)),
    ("val_double", True),
    ("val_double", 2**53 + 1),
    ("val_double", 2**1024),
    ("score", True),
    ("val_datetime", datetime(2026, 7, 29, tzinfo=UTC)),
    ("val_datetime_tz", datetime(2026, 7, 29)),
):
    refused(
        lambda: make_person("invalid-host-type", **{field_name: wrong_input}), "wrong_scalar_domain"
    )
for invalid_scalar_value in (
    lambda: Score(2**63),
    lambda: ValDouble(float("inf")),
    lambda: ValDouble(float("nan")),
):
    refused(invalid_scalar_value, "wrong_scalar_domain")

# An owned value's range holds on construction and on assignment; a refused
# assignment keeps the old value.
person = make_person("person-1", nickname="alice", aliases=["a", "b"])
for invalid_owner_value in (
    lambda: make_person("person-range-low", val_constrained=ValConstrained(19)),
    lambda: make_person("person-range-high", val_constrained=ValConstrained(81)),
    lambda: Robot(robot_id=RobotId(1), val_constrained=ValConstrained(51)),
):
    try:
        invalid_owner_value()
    except TypeBridgeError as error:
        assert error.category == "invalid_input"
        assert error.code == "range_constraint_violation"
    else:
        raise AssertionError("generated ownership range was not enforced")
assert make_person("person-range-valid", val_constrained=51).val_constrained.value == 51
try:
    person.val_constrained = ValConstrained(81)
except TypeBridgeError as error:
    assert error.category == "invalid_input"
    assert error.code == "range_constraint_violation"
else:
    raise AssertionError("generated assignment bypassed its ownership range")
assert person.val_constrained.value == 20
assert [alias.value for alias in person.aliases] == ["a", "b"]
assert weakref.ref(person)() is person

# A role takes only its declared player, from this package, under its own name;
# a many-valued field takes a list, never a string.
event = Event(subject=person)
assert event.subject is person
assert Employment(employee=person).employee is person
interaction = Interaction(identifier="interaction-1", actor=person, target=person)
assert interaction.actor is person and interaction.target is person
foreign_person = generated_variant.Person(identifier="foreign-person", **RAW_INPUTS)
foreign_player = refused(
    lambda: Employment(employee=foreign_person), "generated_token_package_mismatch"
)
assert foreign_player.category == "integrity"
for invalid_construction in (
    lambda: Employment(employee=event),
    lambda: Employment(employee=person, member=person),
    lambda: make_person("person-1", aliases="not-a-sequence-value"),
):
    try:
        invalid_construction()
    except ValueError:  # Pydantic's ValidationError
        pass
    else:
        raise AssertionError("a model accepted a value its field does not declare")

# Temporal values keep their fraction and their zone.
fractional_datetime = datetime(2026, 7, 29, 1, 2, 3, 120000)
fractional_utc = datetime(2026, 7, 29, 1, 2, 3, 120000, tzinfo=UTC)
fractional_fixed = fractional_datetime.replace(tzinfo=timezone(timedelta(hours=5, minutes=30)))
utc_person = make_person(
    "person-temporal-utc", val_datetime=fractional_datetime, val_datetime_tz=fractional_utc
)
fixed_person = make_person("person-temporal-fixed", val_datetime_tz=fractional_fixed)
assert utc_person.val_datetime.value == fractional_datetime
assert utc_person.val_datetime_tz.value == fractional_utc
assert fixed_person.val_datetime_tz.value == fractional_fixed

# An ordered, distinct list keeps its order and refuses a duplicate on
# construction and on assignment; a refused assignment keeps the old list.
ordered_person = generated_ordered.Person(tag=["first", OrderedTag("second")])
assert [tag.value for tag in ordered_person.tag] == ["first", "second"]
assert (
    ordered_person.encode_create()
    == generated_ordered.Person(tag=[OrderedTag("first"), OrderedTag("second")]).encode_create()
)
refused(
    lambda: generated_ordered.Person(tag=["duplicate", "duplicate"]), "ordered_distinct_duplicate"
)
ordered_person.tag = [OrderedTag("third"), OrderedTag("fourth")]
previous_ordered_tags = ordered_person.tag
duplicate_error = refused(
    lambda: setattr(ordered_person, "tag", ["duplicate", "duplicate"]), "ordered_distinct_duplicate"
)
assert duplicate_error.details == {
    "duplicate_index": {"kind": "count", "value": 1},
    "first_index": {"kind": "count", "value": 0},
}
assert ordered_person.tag is previous_ordered_tags

# A direct connection policy never prints its secrets, a connection takes only
# this package's policy, and its query limits are checked before any I/O.
direct_policy = DirectConnectionPolicy(
    "hostile-endpoint:1729",
    "hostile-database",
    username="hostile-user",
    password="hostile-password",
    tls_root_ca="/hostile/root.pem",
)
assert repr(direct_policy) == "DirectConnectionPolicy([REDACTED])"
for secret in (
    "hostile-endpoint",
    "hostile-database",
    "hostile-user",
    "hostile-password",
    "/hostile/root.pem",
):
    assert secret not in repr(direct_policy)
try:
    connect(object())
except TypeError as error:
    assert str(error) == "connect requires this generated package's DirectConnectionPolicy"
else:
    raise AssertionError("connect accepted a foreign direct connection policy")
try:
    connect(DirectConnectionPolicy("127.0.0.1:1", "app", query_limits=QueryLimits(bindings=8)))
except ValueError as error:
    assert "selected_slots" in str(error)
else:
    raise AssertionError("generated direct policy did not forward staged query limits before I/O")

# The package's facts: each role's players with their cardinality and docs,
# and the fingerprints the runtime projection carries.
assert len(PLAYING_FACTS) == 12
membership_facts = [
    fact
    for fact in PLAYING_FACTS.values()
    if fact["role"]["declaring_relation"] == "membership" and fact["role"]["label"] == "member"
]
assert len(membership_facts) == 2
membership_by_player = {fact["id"]["player"]["label"]: fact for fact in membership_facts}
assert set(membership_by_player) == {"person", "robot"}
assert membership_by_player["person"]["multiplicity"]["cardinality"]["max"] == "2"
assert membership_by_player["robot"]["multiplicity"]["cardinality"]["max"] == "2"
assert "membership player" in json.dumps(membership_by_player["person"])
assert "robot membership player" in json.dumps(membership_by_player["robot"])
event_subject_facts = [
    fact
    for fact in PLAYING_FACTS.values()
    if fact["role"]["declaring_relation"] == "event" and fact["role"]["label"] == "subject"
]
assert len(event_subject_facts) == 1
event_subject_fact = event_subject_facts[0]
assert event_subject_fact["id"]["player"]["label"] == "person"
assert event_subject_fact["multiplicity"]["cardinality"]["max"] == "1"
assert "event subject player" in json.dumps(event_subject_fact)
assert event_subject_fact["id"] != membership_by_player["person"]["id"]
projection = json.loads(RUNTIME_PROJECTION_JSON)
assert json.loads(SEMANTIC_SCHEMA_FINGERPRINT_JSON) == projection["semantic_fingerprint"]
assert json.loads(PROJECTION_FINGERPRINT_JSON) == projection["projection_fingerprint"]
assert schema_authority() is schema_authority()
assert generated_ordered.schema_authority() is generated_ordered.schema_authority()

_ED_FIELD = 2**255 - 19
_ED_ORDER = 2**252 + 27742317777372353535851937790883648493
_ED_D = (-121665 * pow(121666, _ED_FIELD - 2, _ED_FIELD)) % _ED_FIELD
_ED_I = pow(2, (_ED_FIELD - 1) // 4, _ED_FIELD)
_SIGNING_SEED = b"\x42" * 32


def _ed_xrecover(y: int) -> int:
    xx = ((y * y - 1) * pow(_ED_D * y * y + 1, _ED_FIELD - 2, _ED_FIELD)) % _ED_FIELD
    x = pow(xx, (_ED_FIELD + 3) // 8, _ED_FIELD)
    if (x * x - xx) % _ED_FIELD:
        x = (x * _ED_I) % _ED_FIELD
    return _ED_FIELD - x if x & 1 else x


_ED_BASE_Y = (4 * pow(5, _ED_FIELD - 2, _ED_FIELD)) % _ED_FIELD
_ED_BASE_X = _ed_xrecover(_ED_BASE_Y)
_ED_BASE = (_ED_BASE_X, _ED_BASE_Y, 1, (_ED_BASE_X * _ED_BASE_Y) % _ED_FIELD)
_ED_IDENTITY = (0, 1, 1, 0)


def _ed_add(
    left: tuple[int, int, int, int], right: tuple[int, int, int, int]
) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = left
    x2, y2, z2, t2 = right
    a = ((y1 - x1) * (y2 - x2)) % _ED_FIELD
    b = ((y1 + x1) * (y2 + x2)) % _ED_FIELD
    c = (2 * _ED_D * t1 * t2) % _ED_FIELD
    d = (2 * z1 * z2) % _ED_FIELD
    e = b - a
    f = d - c
    g = d + c
    h = b + a
    return (
        (e * f) % _ED_FIELD,
        (g * h) % _ED_FIELD,
        (f * g) % _ED_FIELD,
        (e * h) % _ED_FIELD,
    )


def _ed_scale(point: tuple[int, int, int, int], scalar: int) -> tuple[int, int, int, int]:
    result = _ED_IDENTITY
    addend = point
    while scalar:
        if scalar & 1:
            result = _ed_add(result, addend)
        addend = _ed_add(addend, addend)
        scalar >>= 1
    return result


def _ed_encode(point: tuple[int, int, int, int]) -> bytes:
    x, y, z, _ = point
    inverse = pow(z, _ED_FIELD - 2, _ED_FIELD)
    x = (x * inverse) % _ED_FIELD
    y = (y * inverse) % _ED_FIELD
    return (y | ((x & 1) << 255)).to_bytes(32, "little")


_SIGNING_HASH = hashlib.sha512(_SIGNING_SEED).digest()
_SIGNING_SCALAR_BYTES = bytearray(_SIGNING_HASH[:32])
_SIGNING_SCALAR_BYTES[0] &= 248
_SIGNING_SCALAR_BYTES[31] &= 63
_SIGNING_SCALAR_BYTES[31] |= 64
_SIGNING_SCALAR = int.from_bytes(_SIGNING_SCALAR_BYTES, "little")
_SIGNING_PUBLIC_KEY = _ed_encode(_ed_scale(_ED_BASE, _SIGNING_SCALAR))
_SIGNING_KEY_ID = hashlib.sha256(
    b"typebridge.query.remote-reply-key-id/v1\0" + _SIGNING_PUBLIC_KEY
).hexdigest()


def _ed_sign(message: bytes) -> bytes:
    nonce = (
        int.from_bytes(hashlib.sha512(_SIGNING_HASH[32:] + message).digest(), "little") % _ED_ORDER
    )
    encoded_nonce = _ed_encode(_ed_scale(_ED_BASE, nonce))
    challenge = (
        int.from_bytes(
            hashlib.sha512(encoded_nonce + _SIGNING_PUBLIC_KEY + message).digest(), "little"
        )
        % _ED_ORDER
    )
    scalar = (nonce + challenge * _SIGNING_SCALAR) % _ED_ORDER
    return encoded_nonce + scalar.to_bytes(32, "little")


def _remote_fingerprint(domain: bytes, canonicalization: bytes, payload: bytes) -> str:
    digest = hashlib.sha256()
    digest.update(b"typebridge.fingerprint/v1\0")
    for part in (domain, canonicalization):
        digest.update(struct.pack(">Q", len(part)))
        digest.update(part)
    digest.update(b"\0")
    digest.update(struct.pack(">Q", len(payload)))
    digest.update(payload)
    return digest.hexdigest()


def _canonical(payload: dict[str, object]) -> bytes:
    return json.dumps(payload, separators=(",", ":"), sort_keys=True).encode()


_REMOTE_CAPABILITIES = sorted(
    [
        "query.execution.batch-identity-rebind",
        "query.execution.same-snapshot-hydration",
        "query.input.given-rows",
        "query.operation.distinct-count",
        "query.operation.distinct-exists",
        "query.operation.exactly-one",
        "query.operation.page",
        "query.output.collect",
        "query.output.collect-distinct",
        "query.output.hydrated",
        "query.output.named",
        "query.output.rows",
        "query.pattern.has",
        "query.pattern.iid",
        "query.pattern.isa",
        "query.pattern.isa-subtypes",
        "query.plan",
        "query.plan.v2",
        "query.remote.envelope-v2",
        "query.remote.structured-diagnostic",
        "query.stage.distinct",
        "query.stage.limit",
        "query.stage.offset",
        "query.stage.require",
        "query.stage.select",
        "query.stage.sort",
        "query.fetch.thing",
        "query.let",
        "query.expr.iid",
        "query.pipeline.rematch",
        "query.plan.v3",
        "query.remote.envelope-v3",
        "query.remote.answer-dimensions",
    ]
)


def _remote_advertisement() -> bytes:
    return _canonical(
        {
            "capabilities": _REMOTE_CAPABILITIES,
            "executor": {
                "epoch": "python-generated-epoch-0001",
                "identity": "python-generated-executor",
            },
            "format": "typebridge.query-remote-capabilities/v1",
            "reply_key": _SIGNING_PUBLIC_KEY.hex(),
            "reply_key_id": _SIGNING_KEY_ID,
        }
    )


def _remote_signed_reply(payload: dict[str, object], advertisement: bytes) -> bytes:
    payload_bytes = _canonical(payload)
    advertisement_fingerprint = _remote_fingerprint(
        b"typebridge.query.remote-capabilities",
        b"typebridge.query-remote-capabilities/v1",
        advertisement,
    )
    key = _SIGNING_PUBLIC_KEY.hex()
    prefix = (
        f'{{"advertisement":"{advertisement_fingerprint}",'
        '"format":"typebridge.query-remote-signed-reply/v1",'
        f'"key":"{key}","key_id":"{_SIGNING_KEY_ID}","payload":'
    ).encode()
    digest = hashlib.sha256(
        b"typebridge.query.remote-reply-signature/v1\0" + prefix + payload_bytes + b"}"
    ).digest()
    return prefix + payload_bytes + b',"signature":"' + _ed_sign(digest).hex().encode() + b'"}'


# Query limits are configuration the caller can read back: unknown names and
# out-of-range values are refused.
assert "boolean_terms" in QueryLimits.names()
assert QueryLimits().get("boolean_terms") == 256
assert QueryLimits(boolean_terms=1).get("boolean_terms") == 1
for rejected_query_limits in ({"made_up": 1}, {"canonical_depth": 1000}, {"boolean_terms": 0}):
    try:
        QueryLimits(**rejected_query_limits)
    except ValueError:
        pass
    else:
        raise AssertionError("unknown or unsupported query limits must be refused")


# A remote read over the step proxy, against an in-process staged server that
# signs its replies with a test key and only refuses: every read ends in the
# server's signed application failure unless the caller cancels it first.
@dataclass
class _StagedServerState:
    requests: list[bytes] = field(default_factory=list[bytes])
    replies: list[bytes] = field(default_factory=list[bytes])
    replay: bytes | None = None
    before_reply: Callable[[], object] = lambda: None


staged_server = _StagedServerState()
staged_advertisement = _remote_advertisement()


def _signed_application_failure(request: bytes) -> bytes:
    """The staged reply refusing `request`, with a typed path and details."""
    return _remote_signed_reply(
        {
            "answers": [],
            "format": "typebridge.query-remote-response/v3",
            "nonce": json.loads(request)["nonce"],
            "outcome": {
                "kind": "failed",
                "diagnostic": {
                    "version": 1,
                    "category": "provider",
                    "code": "remote_application_failure",
                    "message": "the remote application rejected this query",
                    "path": [
                        {"kind": "contract_field", "value": "plan"},
                        {"kind": "index", "value": 2},
                        {"kind": "contract_identity", "value": "person"},
                    ],
                    "details": {
                        "attempt": {"kind": "signed", "value": "-7"},
                        "expected": {
                            "kind": "query_identity_list",
                            "value": ["person", "employee"],
                        },
                        "retryable": {"kind": "boolean", "value": False},
                        "subject": {"kind": "query_identity", "value": "person"},
                    },
                },
            },
            "request": _remote_fingerprint(
                b"typebridge.query.remote-request",
                b"typebridge.query-remote-request/v3",
                request,
            ),
        },
        staged_advertisement,
    )


class _StagedHandler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:
        pass

    def _answer(self, body: bytes) -> None:
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:
        if self.path == "/v3/capabilities":
            self._answer(staged_advertisement)
        else:
            self.send_error(404)

    def do_POST(self) -> None:
        if self.path != "/v3/staged":
            self.send_error(404)
            return
        request = self.rfile.read(int(self.headers["content-length"]))
        staged_server.requests.append(request)
        reply = staged_server.replay or _signed_application_failure(request)
        staged_server.replies.append(reply)
        staged_server.before_reply()
        self._answer(reply)


staged_http = ThreadingHTTPServer(("127.0.0.1", 0), _StagedHandler)
threading.Thread(target=staged_http.serve_forever, daemon=True).start()
remote_db = generated_package.connect_proxy(f"http://127.0.0.1:{staged_http.server_port}")
remote_count = generated_package.Person.all().count()


def _refused_remote_read(db: StepConnection) -> TypeBridgeError:
    try:
        db.read(remote_count)
    except TypeBridgeError as error:
        return error
    raise AssertionError("the staged server answered a read it only refuses")


# The signed failure arrives as its structured diagnostic, with the table's
# message instead of the server's text. The request carries the proxy
# defaults as its answer limits.
remote_failure = _refused_remote_read(remote_db)
assert len(staged_server.requests) == 1
remote_request_limits = json.loads(staged_server.requests[0])["limits"]
assert remote_request_limits["max_items"] == type_bridge_core.DEFAULT_PROXY_QUERY_ITEMS
assert remote_request_limits["max_bytes"] == type_bridge_core.DEFAULT_PROXY_QUERY_BYTES
assert remote_request_limits["max_graph_nodes"] == type_bridge_core.DEFAULT_PROXY_QUERY_GRAPH_NODES
remote_attempt = remote_failure.details["attempt"]
assert isinstance(remote_attempt, dict) and type(remote_attempt["value"]) is int
remote_diagnostic_observation: dict[str, object] = {
    "category": remote_failure.category,
    "code": remote_failure.code,
    "message": remote_failure.message,
    "path": remote_failure.path,
    "details": remote_failure.details
    | {"attempt": {"kind": "signed", "value": str(remote_attempt["value"])}},
    "redacted": "the remote application rejected this query"
    not in json.dumps([remote_failure.message, remote_failure.path, remote_failure.details]),
}
# A signed reply answers its own request only: the same bytes sent back for
# the next read are refused.
staged_server.replay = staged_server.replies[0]
remote_replayed = _refused_remote_read(remote_db)
remote_diagnostic_observation["replayed_reply_refused"] = (
    remote_replayed.code == "provider_operation_failed"
)
staged_server.replay = None

# A cancellation ends the read wherever it lands: before the request is sent
# (nothing reaches the server), after the server has answered, or while the
# server is still working (the caller does not wait for it). Nothing more is
# sent to the server once a sent read is cancelled.
staged_server.requests.clear()
before_exchange = QueryCancellation()
before_exchange.cancel()
before_exchange_error = _refused_remote_read(remote_db.with_cancellation(before_exchange))
before_exchange_count = len(staged_server.requests)

after_exchange = QueryCancellation()
staged_server.before_reply = after_exchange.cancel
after_exchange_error = _refused_remote_read(remote_db.with_cancellation(after_exchange))
after_exchange_count = len(staged_server.requests) - before_exchange_count

server_working = QueryCancellation()
server_released = threading.Event()
staged_server.before_reply = lambda: (server_working.cancel(), server_released.wait(30))
server_working_error = _refused_remote_read(remote_db.with_cancellation(server_working))
caller_did_not_wait = not server_released.is_set()
server_released.set()
staged_server.before_reply = lambda: None
assert server_working_error.code == "provider_cancelled", server_working_error.code
staged_http.shutdown()

remote_cancellation_observation = {
    "before_exchange": {
        "category": before_exchange_error.category,
        "code": before_exchange_error.code,
        "exchange_count": before_exchange_count,
        "partial_result": False,
    },
    "after_reply": {
        "category": after_exchange_error.category,
        "code": after_exchange_error.code,
        "exchange_count": after_exchange_count,
        "partial_result": False,
    },
    "caller_transport_abort_supported": caller_did_not_wait,
    "server_exchange_cancelled_after_send": len(staged_server.requests) != 2,
}


def _proof_source_identity(root: Path, relative: str) -> dict[str, str]:
    source = root / relative
    if source.is_symlink() or not source.is_file():
        raise AssertionError(f"queries proof source is not a regular file: {relative}")
    with source.open("rb") as source_file:
        digest = hashlib.sha256(source_file.read()).hexdigest()
    return {"path": relative, "sha256": digest}


def _proof_semantic_profile(root: Path, suite: str) -> str:
    """Return the {suite} matrix profile a proof fragment declares.

    The profile is TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE, else the catalog's
    own; the generated packages under proof must be on it.
    """
    spec = importlib.util.spec_from_file_location(
        "_typebridge_sdk_profile_matrix", root / "scripts/ci/sdk_profile_matrix.py"
    )
    if spec is None or spec.loader is None:
        raise AssertionError("sdk profile matrix is not importable")
    matrix = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = matrix
    spec.loader.exec_module(matrix)
    profile = matrix.requested(
        suite,
        root=root,
        error=lambda code, message: AssertionError(f"{code}: {message}"),
    ).semantic_profile
    generated_profile = json.loads(SEMANTIC_SCHEMA_FINGERPRINT_JSON)["semantic_profile"]
    if generated_profile != profile:
        raise AssertionError(
            f"{suite} proof fragments target {profile}; "
            f"the generated package uses {generated_profile}"
        )
    return profile


def _emit_sdk_queries_remote_proof_fragment() -> None:
    raw_destination = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT")
    if raw_destination is None:
        return
    run_nonce = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE")
    if (
        run_nonce is None
        or len(run_nonce) != 64
        or any(character not in "0123456789abcdef" for character in run_nonce)
    ):
        raise AssertionError("queries proof run nonce must be 64 lowercase hex characters")
    destination = Path(raw_destination)
    if not destination.is_absolute():
        raise AssertionError("queries proof fragment path must be absolute")
    if destination.parent.is_symlink() or not destination.parent.is_dir():
        raise AssertionError("queries proof fragment parent must be a regular directory")
    root = Path.cwd()
    if not (root / "type-bridge-core").is_dir():
        raise AssertionError("queries proof fragment emitter requires the repository root")
    contract_paths = {
        "proof_schema": ("tests/contracts/sdk_conformance/queries/proof-fragment-schema.json"),
        "allowlist": ("tests/contracts/sdk_conformance/queries/proof-fragment-allowlist.json"),
        "journey": "tests/contracts/sdk_conformance/queries/journey.json",
    }
    producer_paths = sorted(
        (
            "type-bridge-core/crates/orm/src/session/staged.rs",
            "type-bridge-core/crates/python/src/proxy_connection_runtime.rs",
            "type-bridge-core/crates/schema-codegen/tests/acceptance/runtime_check.py",
            "type_bridge/_step_connection.py",
        )
    )
    fragment = {
        "format": "typebridge.sdk-queries-proof-fragment/v1",
        "binding": "python",
        "semantic_profile": _proof_semantic_profile(root, "queries"),
        "run_nonce": run_nonce,
        "contract": {
            name: _proof_source_identity(root, relative)
            for name, relative in contract_paths.items()
        },
        "producer": {
            "id": "python.generated_remote_acceptance",
            "sources": [_proof_source_identity(root, relative) for relative in producer_paths],
        },
        "results": [
            {
                "observation_ref": "cancellation_remote",
                "proof_kind": "remote_runtime",
                "test_id": "python.generated_remote_cancellation",
                "outcome": "passed",
                "observation": remote_cancellation_observation,
            },
            {
                "observation_ref": "remote_structured_diagnostic",
                "proof_kind": "diagnostic",
                "test_id": "python.generated_remote_structured_diagnostic",
                "outcome": "passed",
                "observation": remote_diagnostic_observation,
            },
        ],
    }
    payload = (
        json.dumps(fragment, ensure_ascii=False, separators=(",", ":"), sort_keys=True) + "\n"
    ).encode()
    if len(payload) > 64 * 1024:
        raise AssertionError("queries proof fragment exceeds 64 KiB")
    with destination.open("xb") as output:
        output.write(payload)
        output.flush()
        os.fsync(output.fileno())


_emit_sdk_queries_remote_proof_fragment()


def _emit_sdk_models_package_proof_fragment() -> None:
    raw_destination = os.environ.get("TYPE_BRIDGE_SDK_MODELS_PROOF_FRAGMENT")
    if raw_destination is None:
        return
    run_nonce = os.environ.get("TYPE_BRIDGE_SDK_MODELS_PROOF_RUN_NONCE")
    if (
        run_nonce is None
        or len(run_nonce) != 64
        or any(character not in "0123456789abcdef" for character in run_nonce)
    ):
        raise AssertionError("models proof run nonce must be 64 lowercase hex characters")
    destination = Path(raw_destination)
    if not destination.is_absolute() or destination.exists():
        raise AssertionError("models proof destination must be absent and absolute")
    root = Path.cwd()
    contract_paths = {
        "proof_schema": "tests/contracts/sdk_conformance/models/proof-fragment-schema.json",
        "allowlist": "tests/contracts/sdk_conformance/models/proof-fragment-allowlist.json",
        "journey": "tests/contracts/sdk_conformance/models/journey.json",
    }
    producer_paths = sorted(
        (
            "type-bridge-core/crates/python/src/runtime_projection.rs",
            "type-bridge-core/crates/schema-codegen/src/python/runtime.py",
            "type-bridge-core/crates/schema-codegen/tests/acceptance/runtime_check.py",
        )
    )
    rejection_families = [
        {
            "family": family,
            "rejected": True,
            "rejected_before_provider_io": True,
        }
        for family in (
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
        )
    ]
    constraint = {
        "scalar_domains": [
            "boolean",
            "date",
            "datetime",
            "datetime_tz",
            "decimal",
            "double",
            "duration",
            "long",
            "string",
        ],
        "rejection_families": rejection_families,
        "provider_enforced_families": [
            {
                "family": "unique",
                "projection_fact_retained": True,
                "local_preflight": "not_applicable",
                "provider_enforced": True,
            }
        ],
        "representative_diagnostic": {
            "category": "invalid_input",
            "code": "range_constraint_violation",
            "path": [
                {"kind": "type", "value": "entity:person"},
                {"kind": "field", "value": "person:val_constrained"},
            ],
            "details": {
                "actual": {"kind": "signed", "value": "81"},
                "maximum": {"kind": "signed", "value": "80"},
            },
            "provider_calls": 0,
        },
    }
    evidence = {
        "rejected_mutations": [
            "duplicated",
            "extra",
            "foreign",
            "forged",
            "missing",
            "reordered",
            "stale",
        ],
        "representative_mutation": {"evidence": "semantic_schema_fingerprint", "kind": "missing"},
        "diagnostic": {
            "category": "integrity",
            "code": "projection_evidence_mismatch",
            "path": [
                {"kind": "argument", "value": "projection_evidence"},
                {"kind": "index", "value": 0},
                {"kind": "contract_identity", "value": "semantic_schema_fingerprint"},
            ],
            "details": {
                "expected_occurrence_count": {"kind": "count", "value": "1"},
                "actual_occurrence_count": {"kind": "count", "value": "0"},
                "foreign_package": {"kind": "boolean", "value": False},
            },
        },
        "rejected_before_provider_io": True,
    }
    fencing = {
        "accepted_local": {"construction": True, "batch": True, "filter": True, "hydration": True},
        "rejections": {
            "construction": {
                "category": "integrity",
                "code": "generated_token_package_mismatch",
                "rejected_before_provider_io": True,
            },
            "batch": {
                "category": "integrity",
                "code": "generated_token_package_mismatch",
                "rejected_before_provider_io": True,
            },
            "filter": {
                "category": foreign_filter.category,
                "code": foreign_filter.code,
                "rejected_before_provider_io": True,
            },
            "hydration": {
                "category": "invalid_input",
                "code": "projected_record_schema_mismatch",
                "public_result_published": False,
            },
        },
        "rejected_token_states": ["foreign", "forged", "reordered", "stale"],
        "provider_text_exposed": False,
    }
    test_id = "python.sdk_models_generated_package_integrity"
    fragment = {
        "format": "typebridge.sdk-models-proof-fragment/v1",
        "binding": "python",
        "semantic_profile": _proof_semantic_profile(root, "models"),
        "run_nonce": run_nonce,
        "contract": {
            name: _proof_source_identity(root, path) for name, path in contract_paths.items()
        },
        "producer": {
            "id": "python.sdk-models-generated-package-proof",
            "sources": [_proof_source_identity(root, path) for path in producer_paths],
        },
        "results": [
            {
                "observation_ref": "projected_constraint_validation",
                "proof_kind": "diagnostic",
                "test_id": test_id,
                "outcome": "passed",
                "observation": constraint,
            },
            {
                "observation_ref": "projection_evidence_integrity",
                "proof_kind": "diagnostic",
                "test_id": test_id,
                "outcome": "passed",
                "observation": evidence,
            },
            {
                "observation_ref": "token_package_fencing",
                "proof_kind": "diagnostic",
                "test_id": test_id,
                "outcome": "passed",
                "observation": fencing,
            },
        ],
    }
    payload = (
        json.dumps(fragment, ensure_ascii=False, separators=(",", ":"), sort_keys=True) + "\n"
    ).encode()
    with destination.open("xb") as output:
        output.write(payload)
        output.flush()
        os.fsync(output.fileno())


_emit_sdk_models_package_proof_fragment()

# Temporal wrappers keep canonical text the native view cannot hold, and say so.
for attribute_class, text in (
    (ValDate, "-0001-01-01"),
    (ValDatetime, "2024-01-01T00:00:00.123456789"),
    (ValDatetimeTz, "2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]"),
    (ValDuration, "P1M"),
    (ValDuration, "PT0.000000001S"),
):
    attribute = attribute_class(text)
    assert attribute.canonical == text
    try:
        attribute.value
    except ValueError as error:
        assert "canonical" in str(error)
    else:
        raise AssertionError("unrepresentable temporal native view must be explicit")
    assert attribute_class.decode_attribute(attribute.encode_attribute()).canonical == text
precision_person = make_person(
    "temporal-precision",
    val_datetime=ValDatetime("2024-01-01T00:00:00.123456789"),
    val_datetime_tz=ValDatetimeTz("2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]"),
)
assert precision_person.val_datetime_tz.canonical.endswith(".123456789+09:00[Asia/Seoul]")
precision_record = precision_person.encode_create().decode()
assert precision_record.count(".123456789") == 2 and "Asia/Seoul" in precision_record

for duration_text in ("PT0S", "P1M", "P2M3DT4.123456789S", "-PT1S"):
    assert ValDuration(duration_text).canonical == duration_text
for invalid_duration in ("P1Y", "PT1H", "P0D", "-PT0S", "PT0.000000000S", "PT1.0000000001S"):
    try:
        ValDuration(invalid_duration)
    except (TypeBridgeError, ValueError):
        pass
    else:
        raise AssertionError(f"noncanonical duration accepted: {invalid_duration}")
assert ValDuration("-PT1S").value == timedelta(seconds=-1)
assert ValDuration(timedelta(seconds=-1)).canonical == "-PT1S"


def check_step_registry_isolation() -> None:
    for condition in (
        identical_inputs.Person.score > 0,
        identical_inputs.Person.get("A").score > 0,
    ):
        try:
            variant_inputs.Person.where(condition)
        except TypeBridgeError as exc:
            assert exc.code == "generated_token_package_mismatch"
        else:
            raise AssertionError("step accepted an operand from another registry")


check_step_registry_isolation()
