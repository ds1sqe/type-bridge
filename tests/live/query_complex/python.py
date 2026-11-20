"""The twelve-binding query through the generated Python SDK."""

from __future__ import annotations

import asyncio
import json
import logging
import os
import sys
import threading
from datetime import datetime
from typing import Any

from complex_models import (
    Association,
    Company,
    Employment,
    Friendship,
    Identifier,
    Party,
    Person,
    ProjectedManagerComparison,
    Relay,
    Tag,
    aggregate,
    schema_authority,
)
from queries import queries
from type_bridge_core import MatchRequestError, QueryExecutionResourceLimits

from type_bridge import Database
from type_bridge.plan import Count, Plan, PlanError

programs: list[dict[str, Any]] = []
provider_statements: list[str] = []
# A window no other read in this program uses; it marks the barrier statement.
TRACE_BARRIER_LIMIT = 912_873
trace_barrier_seen = threading.Event()


class Statements(logging.Handler):
    def emit(self, record: logging.LogRecord) -> None:
        event = json.loads(record.getMessage())
        if event.get("name") == "type_bridge.plan.program" and "program" in event["fields"]:
            programs.append(json.loads(event["fields"]["program"]))
        if event.get("name") == "type_bridge.io.provider.statement":
            if f"limit {TRACE_BARRIER_LIMIT};" in event["fields"]["statement"]:
                trace_barrier_seen.set()
                return
            provider_statements.append(event["fields"]["statement"])
            with open(os.environ["TYPE_BRIDGE_COMPLEX_TRACE"], "a") as trace:
                trace.write(json.dumps(event["fields"]) + "\n")


logger = logging.getLogger("type_bridge.io")
logger.setLevel(5)
logger.addHandler(Statements(level=5))
plan_logger = logging.getLogger("type_bridge.plan")
plan_logger.setLevel(5)
plan_logger.addHandler(Statements(level=5))


async def settle_trace(db: Database) -> None:
    """Wait until every debug record emitted so far has reached the handler.

    Python receives debug records asynchronously, in emission order, so they
    can arrive after the operation that emitted them has returned. An empty
    read sends one statement, which is recorded after all of them.
    """
    session = Party.query(db)
    try:
        party = session.subtypes(Party)
        absent = session.query(party).where(
            party.field(Party.identifier).eq(Identifier("absent-trace-barrier"))
        )
        trace_barrier_seen.clear()
        assert await absent.rows(limit=TRACE_BARRIER_LIMIT) == []
    finally:
        session.close()
    if not trace_barrier_seen.wait(timeout=20):
        raise AssertionError("debug records did not reach the logging handler")
    # The barrier read's own explanation precedes its statement.
    programs.pop()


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


async def main() -> None:
    db = Database(
        address=os.environ["TYPEDB_ADDRESS"],
        database=os.environ["TYPE_BRIDGE_COMPLEX_DATABASE"],
        http_port=int(os.environ["TYPEDB_HTTP_PORT"]),
    )
    size = int(os.environ["TYPE_BRIDGE_COMPLEX_SIZE"])
    model_ids = os.environ["TYPE_BRIDGE_COMPLEX_MODEL_IDS"].split(",")
    model_count = int(os.environ["TYPE_BRIDGE_COMPLEX_MODEL_COUNT"])
    limit = model_count + 1
    for comparison in ("eq", "ne", "lt", "le", "gt", "ge"):
        unsafe = Plan.builder()
        owner = unsafe.subtypes(Party)
        value = unsafe.field(owner, Party.score)
        unsafe.where(getattr(value, comparison)(value)).count()
        try:
            unsafe.build(schema_authority())
        except PlanError as error:
            assert error.code == "query_plan_attribute_self_comparison", error
        else:
            raise AssertionError("attribute self-comparison reached execution")
    duration = Plan.builder()
    duration.subtypes(Party)
    left = duration.input("left", "duration")
    right = duration.input("right", "duration")
    duration.where(left.lt(right)).count()
    try:
        duration.build(schema_authority())
    except PlanError as error:
        assert error.code == "query_plan_duration_range", error
    else:
        raise AssertionError("duration range reached execution")
    db.connect()
    try:
        if raw := os.environ.get("TYPE_BRIDGE_COMPLEX_RAW_QUERY"):
            print(json.dumps(db.execute_query(raw)))
            return
        for token, value in [
            (Party.seen, datetime(2020, 1, 1)),
            (Party.score, True),
            (Party.identifier, 3),
        ]:
            plan = Plan.builder()
            item = plan.subtypes(Party)
            plan.where(plan.field(item, token).gt(value)).count()
            try:
                plan.build(schema_authority())
            except PlanError as error:
                assert error.code == "query_plan_value_type_mismatch", error
            else:
                raise AssertionError("ill-typed comparison built successfully")
        plan = Plan.builder()
        left, right = plan.subtypes(Party), plan.exact(Company)
        plan.where(plan.field(left, Party.score).ge(plan.field(right, Company.identifier))).count()
        try:
            plan.build(schema_authority())
        except PlanError as error:
            assert error.code == "query_plan_value_type_mismatch", error
        else:
            raise AssertionError("incompatible field domains built successfully")
        abstract_plan = Plan.builder()
        abstract_plan.exact(Party)
        abstract_plan.count()
        try:
            abstract_plan.build(schema_authority())
        except PlanError as error:
            assert error.code == "query_plan_abstract_exact_read", error
            assert "party" in str(error) and "subtypes" in str(error)
        else:
            raise AssertionError("exact abstract read built successfully")
        abstract_plan = Plan.builder()
        abstract_plan.subtypes(Party)
        abstract_plan.count()
        with db.staged_transaction("read") as transaction:
            abstract_count = transaction.stage(abstract_plan.build(schema_authority()))
        abstract_result = abstract_count.result()
        assert isinstance(abstract_result, Count)
        assert abstract_result.count == Party.manager(db).count()
        # Each abstract type is exercised in every supported read position.
        if not os.environ.get("TYPE_BRIDGE_COMPLEX_WIDTH"):
            matrix_session = Party.query(db)

            async def entity_case() -> None:
                expected_ids = model_ids
                manager = Party.manager(db)
                stored = manager.all()
                assert len(stored) == manager.count() == model_count
                assert manager.exists()
                assert stored[0].iid is not None
                fetched = manager.get_by_iid(stored[0].iid)
                assert fetched is not None and fetched.iid == stored[0].iid
                filtered = manager.filter(identifier=expected_ids[0]).first()
                assert filtered is not None and filtered.identifier.value == expected_ids[0]
                canonical = manager.where(
                    Party.identifier, ProjectedManagerComparison.EQ, Identifier(expected_ids[0])
                )
                assert canonical.count() == 1 and canonical.exists()
                assert len(canonical.all()) == 1
                canonical_first = canonical.first()
                assert (
                    canonical_first is not None
                    and canonical_first.identifier.value == expected_ids[0]
                )
                for mode in (matrix_session.exact, matrix_session.subtypes):
                    root = mode(Party)
                    field = root.field(Party.identifier)
                    root_query = matrix_session.query(root)
                    assert [
                        item.identifier.value
                        for item in await root_query.rows(limit=limit, sort=(field.asc(),))
                    ] == expected_ids
                    first = await root_query.first(sort=(field.asc(),))
                    assert first is not None and first.identifier.value == expected_ids[0]
                    assert (
                        await root_query.where(field.eq(Identifier(expected_ids[0]))).one()
                    ).identifier.value == expected_ids[0]
                    assert await root_query.count_by(root) == model_count
                    assert await root_query.exists_by(root)
                    page = await root_query.page_by(
                        root, limit=limit, include_total=True, sort=(field.asc(),)
                    )
                    assert [
                        item.identifier.value for item in page.items
                    ] == expected_ids and page.total == model_count
                    groups = await root_query.group_by(root, field).reduce(aggregate.count())
                    assert sorted((key.value, values[0]) for key, values in groups) == [
                        (key, 1) for key in expected_ids
                    ]
                    edge = matrix_session.exact(Friendship)
                    linked = (
                        matrix_session.query(root)
                        .match(edge)
                        .where(edge.role(Friendship.participant).links(root))
                    )
                    assert await linked.count_by(root) == model_count
                    model_groups = (
                        await matrix_session.query(edge)
                        .match(root)
                        .where(edge.role(Friendship.participant).links(root))
                        .group_by(edge, root)
                        .reduce(aggregate.count())
                    )
                    assert len(model_groups) == model_count
                    # Nested relation-role hydration checks the same abstract domain.
                    nested = (
                        await matrix_session.query(edge)
                        .match(root)
                        .where(edge.role(Friendship.participant).links(root))
                        .rows(limit=limit)
                    )
                    assert len(nested) == model_count
                    for item in nested:
                        assert item.participant.identifier is not None
                        assert item.participant.identifier.value in expected_ids
                    collected = matrix_session.query(edge, root.collect()).where(
                        edge.role(Friendship.participant).links(root)
                    )
                    collection_page = await collected.page_by(edge, limit=limit, include_total=True)
                    assert collection_page.total == model_count
                    assert (
                        sorted(
                            item.identifier.value
                            for _, items in collection_page.items
                            for item in items
                        )
                        == expected_ids
                    )

            async def relation_case() -> None:
                expected_ids = sorted(f"F{i:04d}" for i in range(1, model_count + 1))
                manager = Association.manager(db)
                stored = manager.all()
                assert len(stored) == manager.count() == model_count
                assert manager.exists()
                assert stored[0].iid is not None
                fetched = manager.get_by_iid(stored[0].iid)
                assert fetched is not None and fetched.iid == stored[0].iid
                filtered = manager.filter(identifier=expected_ids[0]).first()
                assert filtered is not None and filtered.identifier.value == expected_ids[0]
                canonical = manager.where(
                    Association.identifier,
                    ProjectedManagerComparison.EQ,
                    Identifier(expected_ids[0]),
                )
                assert canonical.count() == 1 and canonical.exists()
                assert len(canonical.all()) == 1
                canonical_first = canonical.first()
                assert (
                    canonical_first is not None
                    and canonical_first.identifier.value == expected_ids[0]
                )
                for mode in (matrix_session.exact, matrix_session.subtypes):
                    root = mode(Association)
                    field = root.field(Association.identifier)
                    root_query = matrix_session.query(root)
                    assert [
                        item.identifier.value
                        for item in await root_query.rows(limit=limit, sort=(field.asc(),))
                    ] == expected_ids
                    first = await root_query.first(sort=(field.asc(),))
                    assert first is not None and first.identifier.value == expected_ids[0]
                    assert (
                        await root_query.where(field.eq(Identifier(expected_ids[0]))).one()
                    ).identifier.value == expected_ids[0]
                    assert await root_query.count_by(root) == model_count
                    assert await root_query.exists_by(root)
                    page = await root_query.page_by(
                        root, limit=limit, include_total=True, sort=(field.asc(),)
                    )
                    assert [
                        item.identifier.value for item in page.items
                    ] == expected_ids and page.total == model_count
                    groups = await root_query.group_by(root, field).reduce(aggregate.count())
                    assert sorted((key.value, values[0]) for key, values in groups) == [
                        (key, 1) for key in expected_ids
                    ]
                    edge = matrix_session.exact(Relay)
                    linked = (
                        matrix_session.query(root)
                        .match(edge)
                        .where(edge.role(Relay.edge).links(root))
                    )
                    assert await linked.count_by(root) == model_count
                    model_groups = (
                        await matrix_session.query(edge)
                        .match(root)
                        .where(edge.role(Relay.edge).links(root))
                        .group_by(edge, root)
                        .reduce(aggregate.count())
                    )
                    assert len(model_groups) == model_count
                    # Nested relation-role hydration checks the same abstract domain.
                    nested = (
                        await matrix_session.query(edge)
                        .match(root)
                        .where(edge.role(Relay.edge).links(root))
                        .rows(limit=limit)
                    )
                    assert len(nested) == model_count
                    for item in nested:
                        assert item.edge.identifier is not None
                        assert item.edge.identifier.value in expected_ids
                    collected = matrix_session.query(edge, root.collect()).where(
                        edge.role(Relay.edge).links(root)
                    )
                    collection_page = await collected.page_by(edge, limit=limit, include_total=True)
                    assert collection_page.total == model_count
                    assert (
                        sorted(
                            item.identifier.value
                            for _, items in collection_page.items
                            for item in items
                        )
                        == expected_ids
                    )

            for case in (entity_case, relation_case):
                await case()
        width = int(os.environ.get("TYPE_BRIDGE_COMPLEX_WIDTH", "12"))
        if width == 2 and size == 16:
            limited = Party.query(db, resources=QueryExecutionResourceLimits(statements=1))
            try:
                person = limited.subtypes(Person)
                employment = limited.exact(Employment)
                pair = limited.query(person, employment).where(
                    employment.role(Employment.worker).links(person)
                )
                try:
                    await pair.rows(limit=2, sort=(person.field(Person.identifier).asc(),))
                except MatchRequestError as error:
                    assert error.code == "statement_count_limit", error
                else:
                    raise AssertionError("one statement cannot hydrate a nonempty tuple")
            finally:
                limited.close()
        session, p, e, query, root_query = queries(db, width)
        sort = (p.field(Person.identifier).asc(), e.field(Employment.note).asc())
        await settle_trace(db)
        programs.clear()
        provider_statements.clear()
        rows = await query.rows(limit=limit, sort=sort)
        if width in (2, 10):
            await settle_trace(db)
            assert_tuple_read_trace(bool(rows))
            with open(
                os.environ["TYPE_BRIDGE_COMPLEX_TRACE"] + f".explain-{width}.json", "w"
            ) as proof:
                json.dump({"programs": programs, "statements": provider_statements}, proof)
            programs.clear()
            provider_statements.clear()
            empty = query.where(p.field(Person.identifier).eq(Identifier("absent-from-fixture")))
            assert await empty.rows(limit=limit, sort=sort) == []
            await settle_trace(db)
            assert_tuple_read_trace(False)
        first = await query.first(sort=sort)

        def encode(pair: tuple[Person, Employment]) -> list[str]:
            assert pair[1].note is not None
            return [pair[0].identifier.value, pair[1].note.value]

        page = await root_query.page_by(p, limit=1, offset=1, sort=(sort[0],), include_total=True)
        assert [item.identifier.value for item in page.items] == [
            row[0].identifier.value for row in rows[1:2]
        ]
        assert page.total == len(rows)
        offset_rows = await query.rows(limit=1, offset=1, sort=sort)
        assert [encode(row) for row in offset_rows] == [encode(row) for row in rows[1:2]]
        grouped = await root_query.group_by(p, p.field(Person.identifier)).reduce(aggregate.count())
        assert sorted((key.value, values[0]) for key, values in grouped) == sorted(
            (row[0].identifier.value, 1) for row in rows
        )

        abstract = session.exact(Party)
        assert len(await session.query(abstract).rows(limit=limit)) == Party.manager(db).count()
        manager = Party.manager(db)
        tagged = manager.where(Party.tag, ProjectedManagerComparison.EQ, Tag("a")).where(
            Party.tag, ProjectedManagerComparison.EQ, Tag("z")
        )
        assert len(tagged.all()) == tagged.count()
        assert tagged.exists() == (tagged.count() > 0)
        first_tagged = tagged.where(
            Party.identifier, ProjectedManagerComparison.EQ, Identifier("P0002")
        ).first()
        assert (first_tagged is not None) == (size >= 2)
        print(
            json.dumps(
                {
                    "rows": [encode(row) for row in rows],
                    "page_id": page.items[0].identifier.value if page.items else None,
                    "groups": sorted([key.value, values[0]] for key, values in grouped),
                    "first": encode(first) if first else None,
                    "count": await query.count_by(p),
                    "exists": await query.exists_by(p),
                    "abstract_count": len(manager.all()),
                    "tagged_count": tagged.count(),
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
