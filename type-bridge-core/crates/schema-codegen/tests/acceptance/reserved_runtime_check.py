"""Generated bindings keep their own methods when schema members reuse those names."""

import asyncio
import hashlib
import json
from dataclasses import dataclass

from generated_package._legacy._adapters import Database
from generated_reserved import Links
from generated_reserved import Shared as SharedModel
from generated_reserved._legacy import (
    BoundField,
    BoundRole,
    BoundVar,
    ExchangeConnection,
    QuerySession,
    Sample,
    Shared,
)
from type_bridge_core import TypeBridgeError

# Class annotations and write metadata must resolve the nominal attribute.
assert SharedModel.__tb_field_names__["Links"] == "Links_"
assert SharedModel.Links_.__class__ is Links
assert SharedModel.__tb_write_fields__["Links_"][0] is Links
assert SharedModel.model_fields["Links_"].annotation == Links | None
assert SharedModel.where(SharedModel.Links_ == "example").explain().steps

_CAPABILITIES = sorted(
    [
        "query.execution.batch-identity-rebind",
        "query.execution.same-snapshot-hydration",
        "query.operation.distinct-count",
        "query.operation.distinct-exists",
        "query.operation.exactly-one",
        "query.operation.page",
        "query.order.stable-collection",
        "query.order.stable-root",
        "query.order.stable-selected",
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
        "query.input.columns",
        "query.input.given-rows",
        "query.pattern.links",
        "query.pattern.value",
        "query.stage.reduce",
    ]
)
# Public key of the Ed25519 seed 0x42 repeated; replies are never verified here.
_REPLY_KEY = bytes.fromhex("2152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12")
_ADVERTISEMENT = json.dumps(
    {
        "capabilities": _CAPABILITIES,
        "executor": {"epoch": "reserved-epoch-0001", "identity": "reserved-executor"},
        "format": "typebridge.query-remote-capabilities/v1",
        "reply_key": _REPLY_KEY.hex(),
        "reply_key_id": hashlib.sha256(
            b"typebridge.query.remote-reply-key-id/v1\0" + _REPLY_KEY
        ).hexdigest(),
    },
    separators=(",", ":"),
    sort_keys=True,
).encode()
requests = []


async def _exchange(request: bytes) -> bytes:
    requests.append(json.loads(request))
    return b"{}"


@dataclass(frozen=True, slots=True)
class SharedRow:
    sample: Sample
    shared: Shared


session = Sample.query(Database(address="localhost:1729", database="reserved-members"))
sample = session.exact(Sample)
shared = session.exact(Shared)

# Members named after binding methods are escaped, so the methods still work.
assert isinstance(sample.is_collection_, BoundField)
assert isinstance(sample.selected_model_, BoundField)
assert isinstance(sample, BoundVar)
assert sample.is_collection() is False
assert sample.selected_model() is Sample
assert session.select(sample).where(sample.is_collection_ == True) is not None  # noqa: E712
assert session.select(sample).where(sample.selected_model_.eq("m")) is not None

# query_as consults is_collection() and selected_model() on every selection.
named = session.query_as(SharedRow, sample=sample, shared=shared)
assert named.where(shared.x_2.links(sample)) is not None

# Field and role escapes read the member their schema label names.
assert isinstance(shared.select_, BoundField)
assert isinstance(shared.select__2, BoundRole)
assert isinstance(shared.x, BoundField)
assert isinstance(shared.x_2, BoundRole)
for field, wrong in ((shared.select_, 1), (shared.x, "1")):
    try:
        field.eq(wrong)
    except (TypeError, ValueError):
        pass
    else:
        raise AssertionError(f"escaped field accepted {wrong!r}")

remote = QuerySession(ExchangeConnection(_ADVERTISEMENT, _exchange))
remote_sample = remote.exact(Sample)
remote_shared = remote.exact(Shared)


def sent_patterns(query):
    """Dispatch one read and return the match patterns of the plan it sent."""
    before = len(requests)
    try:
        asyncio.run(query.rows(limit=1))
    except TypeBridgeError:
        pass
    else:
        raise AssertionError("an empty exchange reply was accepted")
    assert len(requests) == before + 1
    plan = requests[-1]["plans"][0]
    decoded = json.loads(bytes.fromhex(plan["plan_bytes"]))
    return next(stage for stage in decoded["pipeline"] if stage["kind"] == "match")["patterns"]


# The field keeps the plain name; the role with the same label is numbered.
field_patterns = sent_patterns(
    remote.select(remote_shared).where(remote_shared.select_ == "s", remote_shared.x >= 1)
)
assert [p["attribute_id"] for p in field_patterns if p["kind"] == "has"] == ["select", "x"]
role_patterns = sent_patterns(
    remote.select(remote_shared, remote_sample).where(
        remote_shared.select__2.links(remote_sample), remote_shared.x_2.links(remote_sample)
    )
)
assert [
    player["role"]["label"]
    for p in role_patterns
    if p["kind"] == "links"
    for player in p["players"]
] == ["select", "x"]
remote.close()

print("reserved member runtime check passed")
