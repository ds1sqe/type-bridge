"""The twelve-binding query through the generated Python SDK."""

from __future__ import annotations

import asyncio
import json
import logging
import os
import sys
from dataclasses import asdict
from typing import Any

import complex_models._legacy as legacy
from complex_models import (
    Association,
    DirectConnectionPolicy,
    Friendship,
    Party,
    Relay,
    connect,
    count,
    plan,
)
from complex_models._legacy._adapters import Database, ExecutionProgramExplanation
from queries import queries
from step_queries import step_join
from type_bridge_core import QueryExecutionResourceLimits, TypeBridgeError

from type_bridge import debug

programs: list[dict[str, Any]] = []
provider_statements: list[str] = []


class Statements(logging.Handler):
    def emit(self, record: logging.LogRecord) -> None:
        event = json.loads(record.getMessage())
        if event.get("name") == "type_bridge.plan.program" and "program" in event["fields"]:
            programs.append(json.loads(event["fields"]["program"]))
        if event.get("name") == "type_bridge.io.provider.statement":
            provider_statements.append(event["fields"]["statement"])
            with open(os.environ["TYPE_BRIDGE_COMPLEX_TRACE"], "a") as trace:
                trace.write(json.dumps(event["fields"]) + "\n")


logger = logging.getLogger("type_bridge.io")
logger.setLevel(5)
logger.addHandler(Statements(level=5))
plan_logger = logging.getLogger("type_bridge.plan")
plan_logger.setLevel(5)
plan_logger.addHandler(Statements(level=5))


def assert_tuple_read_trace(has_rows: bool) -> None:
    (program,) = programs
    assert program["format"] == "typebridge.execution-program-explanation/v1"
    selection, person_fetch, employment_fetch = program["steps"]
    assert selection["kind"] == "bound"
    (selected_rows,) = selection["plan"]["statements"]
    explained_statements = [selected_rows]
    for column, step in enumerate((person_fetch, employment_fetch)):
        assert step["kind"] == "deferred_program", step
        template = step["template"]
        assert template["kind"] == "iid_hydration"
        assert (template["source_plan"], template["source_column"]) == (0, column)
        assert template["inlined_inputs"] == ["hydration_iids"]
        statement = template["typeql"]
        assert statement.startswith("{hydration_iids}\n")
        chunks = provider_statements.count(statement)
        # Both model columns of each returned tuple require hydration.
        assert (chunks > 0) == has_rows
        bounds = step["read_statements"]
        assert bounds["min"] <= chunks
        assert bounds["max"] is None or chunks <= bounds["max"]
        explained_statements.extend([statement] * chunks)
    assert explained_statements == provider_statements


def program_json(explanation: ExecutionProgramExplanation) -> dict[str, Any]:
    """The explanation as its canonical JSON object; absent optionals are omitted."""
    return {key: value for key, value in asdict(explanation).items() if value is not None}


async def legacy_reads(session: Any, root: Any, edge: Any, link: Any, expected: list[str]) -> None:
    """No step spelling groups by a model, or collects the players of a row's
    relation, yet: the legacy session reads them."""
    groups = (
        await session.select(edge).match(root).where(link).group_by(root).reduce(legacy.count(edge))
    )
    assert len(groups) == len(expected)
    collected = session.select(edge, root.collect()).where(link)
    page = await collected.page_by(edge, limit=len(expected) + 1, include_total=True)
    assert page.total == len(expected)
    assert sorted(item.identifier.value for _, items in page.items for item in items) == expected


async def main() -> None:
    db = Database(
        address=os.environ["TYPEDB_ADDRESS"],
        database=os.environ["TYPE_BRIDGE_COMPLEX_DATABASE"],
        http_port=int(os.environ["TYPEDB_HTTP_PORT"]),
    )
    steps = connect(
        DirectConnectionPolicy(
            os.environ["TYPEDB_ADDRESS"],
            os.environ["TYPE_BRIDGE_COMPLEX_DATABASE"],
            "admin",
            "password",
            int(os.environ["TYPEDB_HTTP_PORT"]),
        )
    )
    size = int(os.environ["TYPE_BRIDGE_COMPLEX_SIZE"])
    model_ids = os.environ["TYPE_BRIDGE_COMPLEX_MODEL_IDS"].split(",")
    model_count = int(os.environ["TYPE_BRIDGE_COMPLEX_MODEL_COUNT"])
    limit = model_count + 1
    db.connect()
    try:
        if raw := os.environ.get("TYPE_BRIDGE_COMPLEX_RAW_QUERY"):
            print(json.dumps(db.execute_query(raw)))
            return
        # An abstract entity and an abstract relation read their subtypes, as
        # roots, as role players and as group keys.
        if not os.environ.get("TYPE_BRIDGE_COMPLEX_WIDTH"):
            session = legacy.query(db)
            expected_ids = model_ids
            ordered = Party.all().sort(Party.identifier)
            found = [item.identifier.value for item in steps.read(ordered.limit(limit))]
            assert found == expected_ids
            first = steps.read(ordered.first())
            assert first is not None and first.identifier.value == expected_ids[0]
            one = steps.read(Party.where(Party.identifier == expected_ids[0]).one())
            assert one.identifier.value == expected_ids[0] and one.iid is not None
            assert steps.read(Party.where(Party.iid == one.iid).one()).iid == one.iid
            assert steps.read(Party.all().count()) == model_count
            assert steps.read(Party.all().exists())
            with steps.read() as tx:
                page = tx.stage(ordered.limit(limit))
                total = tx.stage(Party.all().count())
            assert [item.identifier.value for item in page.result()] == expected_ids
            assert total.result() == model_count
            groups = steps.read(Party.all().group_by(Party.identifier).reduce(count()))
            assert sorted((key.value, n) for key, (n,) in groups) == [(k, 1) for k in expected_ids]
            party = Party.all()
            # The generated stubs type a role's players as its concrete
            # players only, so an abstract binding needs the ignore.
            friendship = Friendship.where(
                Friendship.participant == party  # pyright: ignore[reportArgumentType]
            )
            assert steps.read(plan(friendship, party).count()) == model_count
            nested = steps.read(friendship.limit(limit))
            assert len(nested) == model_count
            assert all(item.participant.identifier.value in expected_ids for item in nested)
            root, edge = session.subtypes(legacy.Party), session.exact(legacy.Friendship)
            await legacy_reads(session, root, edge, edge.participant.links(root), expected_ids)

            expected_ids = sorted(f"F{i:04d}" for i in range(1, model_count + 1))
            ordered_associations = Association.all().sort(Association.identifier)
            found = [
                item.identifier.value for item in steps.read(ordered_associations.limit(limit))
            ]
            assert found == expected_ids
            first_association = steps.read(ordered_associations.first())
            assert (
                first_association is not None
                and first_association.identifier.value == expected_ids[0]
            )
            association = steps.read(
                Association.where(Association.identifier == expected_ids[0]).one()
            )
            assert association.identifier.value == expected_ids[0]
            assert association.iid is not None
            by_iid = Association.where(Association.iid == association.iid).one()
            assert steps.read(by_iid).iid == association.iid
            assert steps.read(Association.all().count()) == model_count
            assert steps.read(Association.all().exists())
            with steps.read() as tx:
                association_page = tx.stage(ordered_associations.limit(limit))
                association_total = tx.stage(Association.all().count())
            assert [item.identifier.value for item in association_page.result()] == expected_ids
            assert association_total.result() == model_count
            association_groups = steps.read(
                Association.all().group_by(Association.identifier).reduce(count())
            )
            assert sorted((key.value, n) for key, (n,) in association_groups) == [
                (k, 1) for k in expected_ids
            ]
            linked = Association.all()
            relay = Relay.where(Relay.edge == linked)  # pyright: ignore[reportArgumentType]
            assert steps.read(plan(relay, linked).count()) == model_count
            relays = steps.read(relay.limit(limit))
            assert len(relays) == model_count
            for item in relays:
                assert item.edge.identifier is not None
                assert item.edge.identifier.value in expected_ids
            root, edge = session.subtypes(legacy.Association), session.exact(legacy.Relay)
            await legacy_reads(session, root, edge, edge.edge.links(root), expected_ids)
        width = int(os.environ.get("TYPE_BRIDGE_COMPLEX_WIDTH", "12"))
        if width == 2 and size == 16:
            # A step read is one statement, so a statement limit of one cannot
            # refuse it; the legacy session's tuple read needs more.
            limited = legacy.query(db, resources=QueryExecutionResourceLimits(statements=1))
            try:
                person = limited.subtypes(legacy.Person)
                employment = limited.exact(legacy.Employment)
                pair = limited.select(person, employment).where(employment.worker.links(person))
                try:
                    await pair.sort(person.identifier.asc()).rows(limit=2)
                except TypeBridgeError as error:
                    assert error.code == "statement_count_limit", error
                else:
                    raise AssertionError("one statement cannot hydrate a nonempty tuple")
            finally:
                limited.close()
        # No step spelling sorts a tuple read yet, so the tuple rows, their
        # page and their trace come from the legacy session.
        session, p, e, query, _ = queries(db, width)
        sort = (p.identifier.asc(), e.note.asc())
        debug.flush()
        programs.clear()
        provider_statements.clear()
        explained = query.sort(*sort).explain.rows(limit=limit)
        rows = await query.sort(*sort).rows(limit=limit)
        if width in (2, 10):
            debug.flush()
            assert_tuple_read_trace(bool(rows))
            assert program_json(explained) == programs[0]
            with open(
                os.environ["TYPE_BRIDGE_COMPLEX_TRACE"] + f".explain-{width}.json", "w"
            ) as proof:
                json.dump({"programs": programs, "statements": provider_statements}, proof)
            programs.clear()
            provider_statements.clear()
            empty = query.where(p.identifier.eq(legacy.Identifier("absent-from-fixture")))
            explained = empty.sort(*sort).explain.rows(limit=limit)
            assert await empty.sort(*sort).rows(limit=limit) == []
            debug.flush()
            assert_tuple_read_trace(False)
            assert program_json(explained) == programs[0]
        first = await query.sort(*sort).first()

        def encode(pair: tuple[legacy.Person, legacy.Employment]) -> list[str]:
            assert pair[1].note is not None
            return [pair[0].identifier.value, pair[1].note.value]

        offset_rows = await query.sort(*sort).rows(limit=1, offset=1)
        assert [encode(row) for row in offset_rows] == [encode(row) for row in rows[1:2]]

        person, employment, joined = step_join(width)
        with steps.read() as tx:
            page = tx.stage(
                plan(employment, *joined, person.sort(person.identifier).offset(1).limit(1))
            )
            total = tx.stage(plan(employment, *joined, person).count())
        page_ids = [item.identifier.value for item in page.result()]
        assert page_ids == [row[0].identifier.value for row in rows[1:2]]
        assert total.result() == len(rows)
        grouped = steps.read(
            plan(employment, *joined, person).group_by(person.identifier).reduce(count())
        )
        groups = sorted([key.value, n] for key, (n,) in grouped)
        assert groups == sorted([row[0].identifier.value, 1] for row in rows)

        abstract = steps.read(Party.all())
        assert len(abstract) == steps.read(Party.all().count())
        tagged = Party.where(Party.tag == "a", Party.tag == "z")
        tagged_count = steps.read(tagged.count())
        assert len(steps.read(tagged)) == tagged_count
        assert steps.read(tagged.exists()) == (tagged_count > 0)
        first_tagged = steps.read(tagged.where(Party.identifier == "P0002").first())
        assert (first_tagged is not None) == (size >= 2)
        print(
            json.dumps(
                {
                    "rows": [encode(row) for row in rows],
                    "page_id": page_ids[0] if page_ids else None,
                    "groups": groups,
                    "first": encode(first) if first else None,
                    # No step spelling counts the distinct models of one
                    # column of a tuple read yet.
                    "count": await query.count_by(p),
                    "exists": await query.exists_by(p),
                    "abstract_count": len(abstract),
                    "tagged_count": tagged_count,
                },
                sort_keys=True,
            )
        )
    finally:
        db.close()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except Exception as error:
        print(
            {name: getattr(error, name, None) for name in ("code", "path", "details")},
            file=sys.stderr,
        )
        raise
