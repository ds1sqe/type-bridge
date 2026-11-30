"""Time the shared live multi-type fixture; the controller owns the point budget."""

import argparse
import asyncio
import hashlib
import importlib
import json
import runpy
import sys
import time
from pathlib import Path
from typing import Any

loaders = runpy.run_path(str(Path(__file__).with_name("__init__.py")))
load_module, load_models = loaders["load_module"], loaders["load_models"]
_scaling = load_module(Path(__file__).with_name("scaling.py"))
NodeClient = _scaling.NodeClient
bind = _scaling.bind
delete_owned = _scaling.delete_owned
drain = _scaling.drain
exchange = _scaling.exchange
start_proxy = _scaling.start_proxy


def grouped_count(query, root, field, models, *, legacy):
    if legacy:
        return query.group_by(root, field).aggregate(models.aggregate.count())
    return query.group_by(field).reduce(models.count(root))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", type=Path, required=True)
    args = parser.parse_args()
    config = json.loads(args.config.read_text())
    here = Path(config["fixture"])
    models = load_models(
        Path(config["models"]) / "complex_models", "complex_models", config["version"]
    )
    employment_type, person_type = models.Employment, models.Person
    fixture = load_module(here / "fixture.py")
    records, seed_queries, width_expected, width_query = (
        fixture.records,
        fixture.seed_queries,
        fixture.width_expected,
        fixture.width_query,
    )
    from typedb.driver import (
        Credentials,
        DriverOptions,
        DriverTlsConfig,
        TransactionType,
        TypeDB,
    )

    from type_bridge import Database

    query_file = here / "queries.py"
    if models.__name__ == "complex_models":
        # Published generators before the step API expose managers at their root.
        source = query_file.read_text().replace(
            "from complex_models._legacy import", "from complex_models import"
        )
        if config["version"] == "2.3.3":
            # Empty prefix is equivalent to presence for a string, and avoids
            # this release's unbound variable across nested presence/negation.
            source = (
                source.replace(".select(", ".query(")
                .replace(".links(", ".connects(")
                .replace(".ge(", ".gte(")
                .replace(".ge_field(", ".gte_field(")
                .replace(
                    "e.field(Employment.note).is_present()",
                    'e.field(Employment.note).starts_with(Note(""))',
                )
            )
        namespace = {}
        exec(compile(source, str(query_file), "exec"), namespace)
        queries = namespace["queries"]
    else:
        queries = load_module(query_file).queries

    name, size, width = config["database"], config["stored"], config["size"]
    db = Database(database=name, address=config["address"], http_port=config["http_port"])
    db.connect()
    driver = TypeDB.driver(
        config["address"],
        Credentials("admin", "password"),
        DriverOptions(DriverTlsConfig.disabled()),
    )
    loop = asyncio.new_event_loop()
    node = None
    server = server_log = None
    try:
        existing = driver.databases.contains(name)
        if existing and not config.get("reuse_database"):
            raise RuntimeError(f"refusing existing database {name}")
        if not existing:
            driver.databases.create(name)
            with driver.transaction(name, TransactionType.SCHEMA) as tx:
                drain(tx, dict(typeql=config["schema"], variables=[], rows=[]))
                tx.commit()
            with driver.transaction(name, TransactionType.WRITE) as tx:
                for query in seed_queries(size):
                    drain(tx, dict(typeql=query, variables=[], rows=[]))
                tx.commit()
        exchange({"phase": "seeded", "stored": size})
        if config.get("mode") == "proxy":
            server, server_log, endpoint = start_proxy(
                config,
                args.config.parent,
                importlib.import_module("complex_models._authority").SCHEMA_AUTHORITY_BYTES,
            )
            connection = models.connect_proxy(endpoint)
        else:
            connection = db
        try:
            session, p, e, query, root = queries(
                connection, width, separate_tags=config["version"] == "2.3.3"
            )
        except AttributeError as error:
            exchange({"no_equivalent": str(error)})
            return
        limit = config["result_limit"]
        sort = (p.field(person_type.identifier).asc(), e.field(employment_type.note).asc())
        expected_all = width_expected(size, width)
        expected = expected_all[:limit]
        root_selected = config.get("selection", "pair") == "root"
        if root_selected:
            query = root
            sort = (sort[0],)
        raw_oracle = width_query(width)
        exchange({"phase": "oracle"})
        with driver.transaction(name, TransactionType.READ) as tx:
            raw = list(tx.query(raw_oracle).resolve().as_concept_documents())
        assert sorted([row["identifier"], row["note"]] for row in raw) == expected_all
        physical = {}
        if config.get("identity_check"):
            with driver.transaction(name, TransactionType.READ) as tx:
                identities = list(
                    tx.query(
                        'match $p isa person, has identifier $key; $p isa! $kind; fetch {"key": $key, "iid": iid($p), "kind": label($kind)};'
                    )
                    .resolve()
                    .as_concept_documents()
                )
            physical = {row["key"]: (row["iid"], row["kind"]) for row in identities}
        pair_physical = {}
        if config.get("identity_check") and not root_selected and config.get("terminal") == "rows":
            with driver.transaction(name, TransactionType.READ) as tx:
                identities = list(
                    tx.query(
                        'match $e isa employment, has note $note, links (worker: $p, employer: $c); $p has identifier $key; $c has identifier $company; fetch {"key": $key, "note": $note, "iid": iid($e), "company_iid": iid($c), "company": $company};'
                    )
                    .resolve()
                    .as_concept_documents()
                )
            pair_physical = {(row["key"], row["note"]): row for row in identities}

        def person_snapshot(person):
            return dict(
                key=person.identifier.value,
                iid=str(person.iid),
                kind="employee"
                if isinstance(person, models.Employee)
                else "person"
                if isinstance(person, models.Person)
                else "unknown",
                score=person.score.value if person.score is not None else None,
                tags=sorted(tag.value for tag in person.tag),
                nickname=person.nickname.value if person.nickname is not None else None,
                seen=person.seen.value if person.seen is not None else None,
            )

        if config.get("sdk") == "node":
            node = NodeClient(Path(__file__).parents[1] / "node/complex_scaling.mjs", args.config)
        exchange({"phase": "sampling"})
        samples, raw_samples, counts = [], [], []
        template = None
        iterations, warmup = config["samples"], config["warmup"]
        index = 0
        response: dict[str, Any] = {}
        while index < iterations + warmup + 1:
            command = exchange({"ready": index})
            if command:
                iterations, warmup = command["samples"], command["warmup"]
            raw_elapsed = None
            if template is not None:
                prepared = [(statement, bind(statement)) for statement in template]
                with driver.transaction(name, TransactionType.READ) as tx:
                    started = time.perf_counter_ns()
                    for statement, given in prepared:
                        drain(tx, statement, given)
                    raw_elapsed = time.perf_counter_ns() - started
            exchange({"sdk_started": True})
            started = time.perf_counter_ns()
            terminal = config.get("terminal", "rows")
            if terminal == "group":
                pending = grouped_count(
                    root,
                    p,
                    p.field(person_type.identifier),
                    models,
                    legacy=config["version"] == "2.3.3",
                )
            elif terminal == "count":
                pending = root.count_by(p)
            else:
                pending = (
                    query.rows(limit=limit, order_by=sort)
                    if config["version"] == "2.3.3"
                    else query.sort(*sort).rows(limit=limit)
                )
            try:
                if node is None:
                    rows = loop.run_until_complete(pending)
                else:
                    pending.close()
                    response = node.request("call")
                    if "error" in response:
                        exchange({"behaviour_differs": response})
                        return
                    rows = response["normalized"]
            except Exception as error:
                if (
                    config["version"] == "2.3.3"
                    and getattr(error, "code", None) == "missing_stable_unique_key"
                ):
                    exchange(
                        {
                            "no_equivalent": "released typed rows require unique keys for every selected binding; Employment is keyless"
                        }
                    )
                    return
                if (
                    config["version"] == "2.3.3"
                    and getattr(error, "details", {}).get("code", {}).get("value") == "REP44"
                ):
                    exchange(
                        {
                            "behaviour_differs": {
                                "message": str(error),
                                "details": getattr(error, "details", {}),
                            }
                        }
                    )
                    return
                raise
            elapsed = (
                response["elapsed_ns"] if node is not None else time.perf_counter_ns() - started
            )
            actual = exchange(
                {
                    "capture": response["capture"]
                    if node is not None
                    else [started, time.perf_counter_ns()]
                }
            )
            assert actual and (template is None or actual == template)
            if config.get("primary_statements") is not None:
                assert actual == config["primary_statements"], (
                    "identity audit changed the timed wire program"
                )
            template = actual
            exchange({"observed_sdk_ns": elapsed})
            if index == 0:
                if terminal == "count":
                    found = rows
                    assert found == len({row[0] for row in expected_all})
                elif terminal == "group":
                    found = (
                        sorted(rows)
                        if node is not None
                        else sorted([[key.value, values[0]] for key, values in rows])
                    )
                    assert found == sorted(
                        [[identifier, 1] for identifier in {row[0] for row in expected_all}]
                    )
                elif root_selected:
                    found = (
                        rows
                        if node is not None
                        else [
                            [
                                person.identifier.value,
                                person.score.value,
                                sorted(tag.value for tag in person.tag),
                                person.nickname.value if person.nickname is not None else None,
                            ]
                            for person in rows
                        ]
                    )
                    selected_ids = {row[0] for row in expected}
                    wanted = sorted(
                        [
                            [row["uid"], row["score"], sorted(row["tags"]), row["nickname"]]
                            for row in records(size)
                            if row["uid"] in selected_ids
                        ]
                    )
                    assert found == wanted
                    if config.get("identity_check"):
                        identities = (
                            response["identities"]
                            if node is not None
                            else [
                                dict(
                                    key=person.identifier.value,
                                    iid=str(person.iid),
                                    kind="employee"
                                    if isinstance(person, models.Employee)
                                    else "person"
                                    if isinstance(person, models.Person)
                                    else "unknown",
                                )
                                for person in rows
                            ]
                        )
                        assert len(identities) == len(found)
                        assert all(
                            (row["iid"], row["kind"]) == physical[row["key"]] for row in identities
                        ), "SDK model identity or concrete type differs from stored entity"
                else:
                    found = (
                        rows
                        if node is not None
                        else [
                            [person.identifier.value, employment.note.value]
                            for person, employment in rows
                        ]
                    )
                    assert found == expected
                    if config.get("identity_check"):
                        identities = (
                            response["identities"]
                            if node is not None
                            else [
                                [
                                    person_snapshot(person),
                                    dict(
                                        iid=str(employment.iid),
                                        kind="employment"
                                        if type(employment) is models.Employment
                                        else "unknown",
                                        note=employment.note.value
                                        if employment.note is not None
                                        else None,
                                        worker=person_snapshot(employment.worker),
                                        employer=dict(
                                            iid=str(employment.employer.iid),
                                            key=employment.employer.identifier.value,
                                            kind="company"
                                            if type(employment.employer) is models.Company
                                            else "unknown",
                                        ),
                                    ),
                                ]
                                for person, employment in rows
                            ]
                        )
                        data = {row["uid"]: row for row in records(size)}
                        wanted_pairs = []
                        for key, note in expected:
                            record, relation = data[key], pair_physical[(key, note)]
                            person = dict(
                                key=key,
                                iid=physical[key][0],
                                kind=physical[key][1],
                                score=record["score"],
                                tags=sorted(record["tags"]),
                                nickname=record["nickname"],
                                seen=None,
                            )
                            wanted_pairs.append(
                                [
                                    person,
                                    dict(
                                        iid=relation["iid"],
                                        kind="employment",
                                        note=note,
                                        worker=person,
                                        employer=dict(
                                            iid=relation["company_iid"],
                                            key=relation["company"],
                                            kind="company",
                                        ),
                                    ),
                                ]
                            )
                        assert identities == wanted_pairs, (
                            "typed pair snapshots or role player identities differ from independent stored state"
                        )
                exchange(
                    {
                        "equivalence": {
                            "status": "equal",
                            "rows": len(found) if isinstance(found, list) else 1,
                            "unlimited_rows": len(expected_all),
                            "result_limit": limit,
                            "sha256": hashlib.sha256(json.dumps(found).encode()).hexdigest(),
                            "identity_checked": bool(config.get("identity_check")),
                        }
                    }
                )
            if elapsed > config.get("sample_ceiling_ns", float("inf")):
                exchange({"sample_ceiling": {"elapsed_ns": elapsed, "statements": len(actual)}})
                return
            if elapsed > 30_000_000_000 and not config.get("sampling_policy"):
                iterations = min(iterations, 5)
            if index > warmup:
                samples.append(elapsed)
                raw_samples.append(raw_elapsed)
                counts.append(len(actual))
                exchange(
                    {
                        "sample": len(samples),
                        "elapsed_ns": elapsed,
                        "raw_query_ns": raw_elapsed,
                        "statements": len(actual),
                    }
                )
            index += 1
        print(
            json.dumps(
                {
                    "result": {
                        "samples": samples,
                        "raw_query_samples": raw_samples,
                        "statement_counts": counts,
                        "statements": template,
                        "stored": size,
                        "unlimited_rows": len(expected_all),
                        "returned_rows": len(expected),
                        "result_limit": limit,
                    }
                }
            ),
            flush=True,
        )
    except Exception as error:
        print(
            json.dumps(
                {
                    "error_type": type(error).__name__,
                    "code": getattr(error, "code", None),
                    "path": getattr(error, "path", None),
                    "details": getattr(error, "details", None),
                }
            ),
            file=sys.stderr,
        )
        raise
    finally:
        if node is not None:
            node.close()
        if server is not None:
            server.terminate()
            server.wait(timeout=5)
            assert server_log is not None
            server_log.close()
        loop.close()
        db.close()
        if not config.get("keep_database"):
            delete_owned(driver, name)
        driver.close()


if __name__ == "__main__":
    main()
