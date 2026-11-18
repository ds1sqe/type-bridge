"""Replay one read-only complex-query ablation under the scaling controller."""

import argparse
import hashlib
import json
import runpy
import time
from pathlib import Path

load_module = runpy.run_path(str(Path(__file__).with_name("__init__.py")))["load_module"]
_scaling = load_module(Path(__file__).with_name("scaling.py"))
bind = _scaling.bind
drain = _scaling.drain
exchange = _scaling.exchange


def normalize_roots(documents, selected_ids):
    roots = {}
    for document in documents:
        if "_iid" in document:
            iid, label = document["_iid"], document["_type"]
        elif document.get("binding") == 0:
            iid, label = document["concept_id"], document["concrete_type"]
        else:
            continue
        if iid not in selected_ids:
            continue
        attributes = {
            key: sorted(value, key=lambda cell: json.dumps(cell, sort_keys=True))
            if isinstance(value, list)
            else value
            for key, value in document["attributes"].items()
        }
        roots[iid] = dict(iid=iid, type=label, attributes=attributes)
    if set(roots) != set(selected_ids):
        raise RuntimeError("raw hydration does not contain every selected root")
    return sorted(roots.values(), key=lambda root: root["iid"])


def query_answer(tx, statement):
    # Source-tree TypeDB stubs omit the options/given-rows parameters in 3.14.
    from typedb.driver import QueryOptions

    return tx.query(
        statement["typeql"],
        options=QueryOptions(**statement.get("options", {})),
        given_rows=bind(statement),
    ).resolve()


def collect(tx, statements):
    identifiers, documents = [], []
    for index, statement in enumerate(statements):
        answer = query_answer(tx, statement)
        if answer.is_concept_documents():
            documents.extend(answer.as_concept_documents())
        elif answer.is_concept_rows():
            rows = list(answer.as_concept_rows())
            if index == 0:
                for row in rows:
                    root = row.get("b0")
                    if root is None or root.try_get_iid() is None:
                        raise RuntimeError("raw root witness is missing")
                    identifiers.append(root.try_get_iid())
    if not identifiers:
        identifiers = [document["_iid"] for document in documents if "_iid" in document]
    return list(dict.fromkeys(identifiers)), documents


def main():
    from typedb.driver import (
        Credentials,
        DriverOptions,
        DriverTlsConfig,
        TransactionType,
        TypeDB,
    )

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", type=Path, required=True)
    config = json.loads(parser.parse_args().config.read_text())
    driver = TypeDB.driver(
        config["address"],
        Credentials("admin", "password"),
        DriverOptions(DriverTlsConfig.disabled()),
    )
    name, statements = config["database"], config["statements"]
    if not driver.databases.contains(name):
        raise RuntimeError("ablation requires the existing read-only fixture")
    try:
        exchange({"phase": "oracle"})
        with driver.transaction(name, TransactionType.READ) as tx:
            root_ids, documents = collect(tx, statements)
        if config["version"] == "2.3.3":
            root_ids = root_ids[: config["result_limit"]]
        expected = config["expected_roots"]
        if set(root_ids) != {root["iid"] for root in expected}:
            raise RuntimeError("raw ablation changed the limited root set")
        if config.get("proof_kind") == "selection_only":
            normalized = sorted(root_ids)
        else:
            normalized = normalize_roots(documents, root_ids)
            if normalized != expected:
                raise RuntimeError("raw ablation changed complete hydrated root values")
        exchange(
            {
                "equivalence": {
                    "status": "equal",
                    "scope": config.get("proof_kind", "complete_roots"),
                    "rows": len(root_ids),
                    "sha256": hashlib.sha256(
                        json.dumps(normalized, sort_keys=True).encode()
                    ).hexdigest(),
                }
            }
        )
        samples = []
        statement_samples = [[] for _ in statements]
        iterations, warmup = config["samples"], config["warmup"]
        index = 0
        exchange({"phase": "sampling"})
        while index < iterations + warmup + 1:
            command = exchange({"ready": index})
            if command:
                iterations, warmup = command["samples"], command["warmup"]
            # GivenRows transfers into a query; create fresh bindings for each replay.
            prepared = [(statement, bind(statement)) for statement in statements]
            with driver.transaction(name, TransactionType.READ) as tx:
                exchange({"sdk_started": True})
                started = time.perf_counter_ns()
                durations = []
                for statement, given in prepared:
                    query_started = time.perf_counter_ns()
                    drain(tx, statement, given)
                    durations.append(time.perf_counter_ns() - query_started)
                elapsed = time.perf_counter_ns() - started
                exchange({"observed_sdk_ns": elapsed})
            if index > warmup:
                samples.append(elapsed)
                for column, duration in zip(statement_samples, durations, strict=True):
                    column.append(duration)
                exchange(
                    {"sample": len(samples), "elapsed_ns": elapsed, "statements": len(statements)}
                )
            index += 1
        print(
            json.dumps(
                {
                    "result": {
                        "samples": samples,
                        "raw_query_samples": samples,
                        "statement_counts": [len(statements)] * len(samples),
                        "statements": statements,
                        "statement_samples": statement_samples,
                        "timer": "driver query execution and draining only; no SDK invocation",
                    }
                }
            ),
            flush=True,
        )
    finally:
        driver.close()


if __name__ == "__main__":
    main()
