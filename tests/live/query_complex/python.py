"""The twelve-binding query through the generated Python SDK."""

# pyright: strict
from __future__ import annotations

import json
import logging
import os
import sys
from dataclasses import asdict
from typing import Any

from complex_models import (
    Association,
    DirectConnectionPolicy,
    Employment,
    Friendship,
    Party,
    Person,
    QueryExecutionResourceLimits,
    Relay,
    collect,
    connect,
    count,
    plan,
    select,
)
from step_queries import step_join

from type_bridge import ExecutionProgramExplanation, TypeBridgeError, debug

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
    """The bound selection, then each model column's hydration, sent only
    when rows came back. Statements carry placeholders for inlined inputs."""
    (program,) = programs
    assert program["format"] == "typebridge.execution-program-explanation/v1"
    selection, *hydrations = program["steps"]
    assert selection["kind"] == "bound"
    (selected_rows,) = selection["plan"]["statements"]
    explained_statements = [selected_rows]
    sources: list[tuple[int, int]] = []
    for step in hydrations:
        assert step["kind"] == "deferred_program", step
        template = step["template"]
        assert template["kind"] == "iid_hydration"
        sources.append((template["source_plan"], template["source_column"]))
        assert template["inlined_inputs"] == ["hydration_iids"]
        statement = template["typeql"]
        assert statement.startswith("{hydration_iids}\n")
        chunks = provider_statements.count(statement)
        assert (chunks > 0) == has_rows
        bounds = step["read_statements"]
        assert bounds["min"] <= chunks
        assert bounds["max"] is None or chunks <= bounds["max"]
        explained_statements.extend([statement] * chunks)
    # Each of the two selected model columns is hydrated once.
    assert sorted(sources) == [(0, 0), (0, 1)]
    assert explained_statements == provider_statements


def program_json(explanation: ExecutionProgramExplanation) -> dict[str, Any]:
    """The explanation as its canonical JSON object; absent optionals are omitted."""
    return {key: value for key, value in asdict(explanation).items() if value is not None}


def encode(pair: tuple[Person, Employment]) -> list[str]:
    assert pair[1].note is not None
    return [pair[0].identifier.value, pair[1].note.value]


def main() -> None:
    db = connect(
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
    try:
        if raw := os.environ.get("TYPE_BRIDGE_COMPLEX_RAW_QUERY"):
            print(json.dumps(db.execute_query(raw)))
            return
        # An abstract entity and an abstract relation read their subtypes, as
        # roots, as role players and as group keys.
        if not os.environ.get("TYPE_BRIDGE_COMPLEX_WIDTH"):
            expected_ids = model_ids
            ordered = Party.all().sort(Party.identifier)
            found = [item.identifier.value for item in db.read(ordered.limit(limit))]
            assert found == expected_ids
            first = db.read(ordered.first())
            assert first is not None and first.identifier.value == expected_ids[0]
            one = db.read(Party.where(Party.identifier == expected_ids[0]).one())
            assert one.identifier.value == expected_ids[0] and one.iid is not None
            assert db.read(Party.where(Party.iid == one.iid).one()).iid == one.iid
            assert db.read(Party.all().count()) == model_count
            assert db.read(Party.all().exists())
            with db.read() as tx:
                page = tx.stage(ordered.limit(limit))
                total = tx.stage(Party.all().count())
            assert [item.identifier.value for item in page.result()] == expected_ids
            assert total.result() == model_count
            groups = db.read(Party.all().group_by(Party.identifier).reduce(count()))
            assert sorted((key.value, n) for key, (n,) in groups) == [(k, 1) for k in expected_ids]
            party = Party.all()
            friendship = Friendship.where(Friendship.participant == party)
            assert db.read(plan(friendship, party).count()) == model_count
            nested = db.read(friendship.limit(limit))
            assert len(nested) == model_count
            assert all(item.participant.identifier.value in expected_ids for item in nested)
            # Group the relations by their abstract player model.
            by_party = db.read(friendship.group_by(party).reduce(count()))
            assert sorted((key.identifier.value, n) for key, (n,) in by_party) == [
                (k, 1) for k in expected_ids
            ]
            # Each relation with its players collected: TypeDB orders no
            # collected list, so the players compare as a set.
            friendships, player = Friendship.all(), Party.all()
            collected = select(
                friendships, collect(player.where(friendships.participant == player))
            )
            with db.read() as tx:
                items = tx.stage(collected.limit(limit))
                relations = tx.stage(collected.count())
            assert relations.result() == model_count
            players = [p.identifier.value for _, members in items.result() for p in members]
            assert sorted(players) == expected_ids

            expected_ids = sorted(f"F{i:04d}" for i in range(1, model_count + 1))
            ordered_associations = Association.all().sort(Association.identifier)
            found = [item.identifier.value for item in db.read(ordered_associations.limit(limit))]
            assert found == expected_ids
            first_association = db.read(ordered_associations.first())
            assert (
                first_association is not None
                and first_association.identifier.value == expected_ids[0]
            )
            association = db.read(
                Association.where(Association.identifier == expected_ids[0]).one()
            )
            assert association.identifier.value == expected_ids[0]
            assert association.iid is not None
            by_iid = Association.where(Association.iid == association.iid).one()
            assert db.read(by_iid).iid == association.iid
            assert db.read(Association.all().count()) == model_count
            assert db.read(Association.all().exists())
            with db.read() as tx:
                association_page = tx.stage(ordered_associations.limit(limit))
                association_total = tx.stage(Association.all().count())
            assert [item.identifier.value for item in association_page.result()] == expected_ids
            assert association_total.result() == model_count
            association_groups = db.read(
                Association.all().group_by(Association.identifier).reduce(count())
            )
            assert sorted((key.value, n) for key, (n,) in association_groups) == [
                (k, 1) for k in expected_ids
            ]
            linked = Association.all()
            relay = Relay.where(Relay.edge == linked)
            assert db.read(plan(relay, linked).count()) == model_count
            relays = db.read(relay.limit(limit))
            assert len(relays) == model_count
            for item in relays:
                assert item.edge.identifier is not None
                assert item.edge.identifier.value in expected_ids
            by_association = db.read(relay.group_by(linked).reduce(count()))
            assert sorted((key.identifier.value, n) for key, (n,) in by_association) == [
                (k, 1) for k in expected_ids
            ]
            all_relays, edge = Relay.all(), Association.all()
            collected_edges = select(all_relays, collect(edge.where(all_relays.edge == edge)))
            with db.read() as tx:
                edge_items = tx.stage(collected_edges.limit(limit))
                edge_relations = tx.stage(collected_edges.count())
            assert edge_relations.result() == model_count
            edges = [e.identifier.value for _, members in edge_items.result() for e in members]
            assert sorted(edges) == expected_ids
        width = int(os.environ.get("TYPE_BRIDGE_COMPLEX_WIDTH", "12"))
        person, employment, joined = step_join(width)
        tuples = plan(
            employment,
            *joined,
            select(person, employment).sort(person.identifier, employment.note),
        )
        rows = db.read(tuples.limit(limit))
        if width == 2 and size == 16:
            # A tuple read of two models sends more than one statement, so a
            # statement limit of one refuses it.
            limited = db.with_limits(QueryExecutionResourceLimits(statements=1))
            try:
                limited.read(tuples.limit(2))
            except TypeBridgeError as error:
                assert error.code == "statement_count_limit", error
            else:
                raise AssertionError("one statement cannot hydrate a nonempty tuple")
        if width in (2, 10):
            # The executed program equals its explanation.
            debug.flush()
            programs.clear()
            provider_statements.clear()
            explained = tuples.limit(limit).explain()
            traced = db.read(tuples.limit(limit))
            debug.flush()
            assert [encode(row) for row in traced] == [encode(row) for row in rows]
            assert_tuple_read_trace(bool(traced))
            assert program_json(explained) == programs[0]
            with open(
                os.environ["TYPE_BRIDGE_COMPLEX_TRACE"] + f".explain-{width}.json", "w"
            ) as proof:
                json.dump({"programs": programs, "statements": provider_statements}, proof)
            programs.clear()
            provider_statements.clear()
            absent, absent_employment, absent_joined = step_join(width, "absent-from-fixture")
            empty = plan(
                absent_employment,
                *absent_joined,
                select(absent, absent_employment).sort(absent.identifier, absent_employment.note),
            ).limit(limit)
            explained = empty.explain()
            assert db.read(empty) == []
            debug.flush()
            assert_tuple_read_trace(False)
            assert program_json(explained) == programs[0]
        first = db.read(tuples.first())
        offset_rows = db.read(tuples.offset(1).limit(1))
        assert [encode(row) for row in offset_rows] == [encode(row) for row in rows[1:2]]

        with db.read() as tx:
            page = tx.stage(
                plan(employment, *joined, person.sort(person.identifier).offset(1).limit(1))
            )
            total = tx.stage(plan(employment, *joined, person).count())
        page_ids = [item.identifier.value for item in page.result()]
        assert page_ids == [row[0].identifier.value for row in rows[1:2]]
        assert total.result() == len(rows)
        grouped = db.read(
            plan(employment, *joined, person).group_by(person.identifier).reduce(count())
        )
        groups = sorted([key.value, n] for key, (n,) in grouped)
        assert groups == sorted([row[0].identifier.value, 1] for row in rows)
        # The distinct persons of the tuple read's first column.
        persons = plan(employment, *joined, select(person).distinct())

        abstract = db.read(Party.all())
        assert len(abstract) == db.read(Party.all().count())
        tagged = Party.where(Party.tag == "a", Party.tag == "z")
        tagged_count = db.read(tagged.count())
        assert len(db.read(tagged)) == tagged_count
        assert db.read(tagged.exists()) == (tagged_count > 0)
        first_tagged = db.read(tagged.where(Party.identifier == "P0002").first())
        assert (first_tagged is not None) == (size >= 2)
        print(
            json.dumps(
                {
                    "rows": [encode(row) for row in rows],
                    "page_id": page_ids[0] if page_ids else None,
                    "groups": groups,
                    "first": encode(first) if first else None,
                    "count": db.read(persons.count()),
                    "exists": db.read(persons.exists()),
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
        main()
    except Exception as error:
        print(
            {name: getattr(error, name, None) for name in ("code", "path", "details")},
            file=sys.stderr,
        )
        raise
