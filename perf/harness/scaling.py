"""Bounded, resumable released-manager scaling curves.

Run with an interpreter holding typedb-driver (for safe cleanup), for example::

    python -m perf.harness.scaling --cache-dir ~/.cache/perf-scaling \
      --core-wheel HEAD.whl --server 3.12.3,127.0.0.1:1729,8000 --out results

Every point runs in a fresh process and database. Raw queries are replayed in
an uncommitted transaction before the SDK call, with identical text and given
rows checked against the subsequent wire capture. Raw timings include query
execution and draining only; the residual includes binding/core work, commit,
and transaction lifecycle, and must not be called pure client CPU time.
"""

from __future__ import annotations

import argparse
import json
import os
import selectors
import shutil
import signal
import statistics
import subprocess
import time
import uuid
from pathlib import Path

from perf.harness import released, released_node
from perf.harness.pipeline import percentile
from perf.harness.wire import Tap
from perf.released.python.scaling import delete_owned

AXES = {
    "single": ([1], ["insert_one", "update_one"]),
    "batch": (
        [1, 100, 1000, 10000, 100000],
        ["insert_many", "put_many", "put_existing", "update_many", "delete_many"],
    ),
    "table": (
        [1000, 10000, 100000, 1000000],
        ["fetch_by_key", "get_by_iid", "filter", "count", "exists", "delete"],
    ),
    "result": ([10, 1000, 10000, 100000], ["all", "filter"]),
    "width": ([5, 20, 50, 150], ["insert_one", "filter"]),
    "predicates": ([1, 2, 3, 6], ["filter"]),
    "concurrency": ([1, 4, 8, 32], ["mixed", "writers"]),
    "values": ([1, 5, 50, 150], ["insert_one", "filter"]),
    "roles": ([5, 20, 50, 150], ["insert_one", "filter"]),
    "polymorphism": ([1, 5, 10, 20], ["polymorphic"]),
    "nesting": ([1, 2, 3], ["nested"]),
}


def intent(op: str, size: int, stored: int, sdk: str, version: str) -> dict:
    calls = {
        "fetch_by_key": "manager.filter(key).first()",
        "get_by_iid": "manager.get_by_iid(iid)",
        "filter": "manager.filter(predicates).all()",
        "all": "manager.all()",
        "count": "manager.filter(predicates).count()",
        "exists": "manager.filter(predicates).exists()",
        "insert_one": "manager.insert(row)",
        "update_one": "manager.update(attached_row)",
        "insert_many": "manager.insert_many(rows)",
        "put_many": "manager.put_many(rows)",
        "put_existing": "manager.put_many(existing_key_rows)",
        "update_many": "manager.update_many(rows)",
        "delete_many": "manager.delete_many(rows)",
        "delete": "manager.delete(row)",
        "mixed": "N persistent clients; each performs two inserts and six by-key reads",
        "writers": "N persistent clients; each performs eight independent inserts",
        "polymorphic": "generated Item.query().subtypes(Item); rows of every concrete subtype",
        "nested": "generated query.rows() selecting the root and each keyed relation player",
    }
    call = calls[op]
    if sdk == "python" and version == "2.3.3" and op in ("update_many", "delete_many"):
        call = f"one explicit write transaction; transaction-bound manager.{op}(rows), {size} row calls; commit"
    if sdk == "node":
        call = call.replace("_many", "Many").replace("get_by_iid", "getByIid")
        if version == "2.3.3" and op in ("update_many", "delete_many"):
            call = (
                "one explicit write transaction; "
                + str(size)
                + " manager."
                + ("update(iid, replacement)" if op == "update_many" else "delete(row)")
                + " calls; commit"
            )
        elif op == "update_many":
            call = "manager.updateMany([[iid, replacement], ...])"
        elif op == "update_one":
            call = "manager.update(iid, replacement)"
        elif op == "delete_many":
            call = "manager.deleteMany([iid, ...])"
    outcome = {
        "insert_one": "insert one missing key and return its complete fields and IID",
        "update_one": "replace one IID-selected row's price with 7; return its complete stored fields",
        "insert_many": f"atomically insert {size} missing keys and return their complete fields and IIDs",
        "put_many": f"atomically upsert {size} missing keys and return their complete fields and IIDs",
        "put_existing": f"atomically upsert {size} present keys with price 7 and return complete stored rows",
        "update_many": f"atomically replace price on {size} IID-selected rows; return complete stored rows",
        "delete_many": f"atomically delete {size} IID-selected rows, retaining all seeded rows",
        "delete": "delete one IID-selected row, retaining all seeded rows",
        "mixed": f"{size} clients each insert two distinct items and read seed-0 six times; eight independent transactions per client",
        "writers": f"{size} clients each insert eight distinct items; eight independent transactions per client",
        "nested": f"fetch ten roots and complete role-player chains {size} levels deep in one query",
        "polymorphic": f"read {stored} complete rows over {size} concrete subtypes of Item",
    }.get(
        op,
        "read the selected seeded rows with complete scalar attributes"
        if op not in ("count", "exists")
        else "return the count/presence of the selected seeded rows",
    )
    return {
        "baseline_rows": stored,
        "initial_rows": stored + (size if op == "delete_many" else 1 if op == "delete" else 0),
        "work_and_outcome": outcome,
        "call": call,
        "transactions": 8 * size if op in ("mixed", "writers") else 1,
    }


def summary(samples: list[int]) -> dict[str, float | int]:
    if not samples or any(value < 0 for value in samples):
        raise ValueError("samples must be nonempty nonnegative timings")
    return {
        "n": len(samples),
        "median_ns": statistics.median(samples),
        "p95_ns": percentile([float(value) for value in samples], 0.95),
    }


def slope(points: list[tuple[int, float]]) -> float | None:
    """Least-squares ns/unit; two points are insufficient evidence of growth."""
    if len(points) < 3:
        return None
    xs, ys = zip(*points, strict=True)
    center_x, center_y = statistics.mean(xs), statistics.mean(ys)
    denominator = sum((x - center_x) ** 2 for x in xs)
    return (
        sum((x - center_x) * (y - center_y) for x, y in points) / denominator
        if denominator
        else None
    )


def shape(width: int, axis: str = "base") -> tuple[str, dict]:
    variants = width
    if axis in ("polymorphism", "nesting"):
        width = 3
    attributes = {
        "item-id": {"value": "string"},
        "stock": {"value": "integer"},
        "price": {"value": "integer"},
    }
    owns = {"item-id": {"key": True}, "stock": {}, "price": {}}
    text = "define attribute item-id, value string; attribute stock, value integer; attribute price, value integer;"
    for number in range(width - 3):
        label = f"extra-{number}"
        attributes[label] = {"value": "integer"}
        owns[label] = {}
        text += f" attribute {label}, value integer;"
    text += " entity item, owns item-id @key, owns stock, owns price"
    text += "".join(f", owns extra-{number}" for number in range(width - 3)) + ";"
    schema = {
        "format": "typebridge.schema/v2",
        "attributes": attributes,
        "entities": {"item": {"owns": owns}},
    }
    if axis == "values":
        attributes["tag"] = {"value": "integer"}
        owns["tag"] = {"card": {"min": 0, "max": 150}}
        text += " attribute tag, value integer; item owns tag @card(0..150);"
    if axis == "roles":
        schema["relations"] = {
            "bundle": {
                "owns": {"item-id": {"key": True}, "stock": {}, "price": {}},
                "relates": {"member": {"card": {"min": 0, "max": 150}}},
            }
        }
        schema["plays"] = {"item": {"bundle": ["member"]}}
        text += " relation bundle, owns item-id @key, owns stock, owns price, relates member @card(0..150); item plays bundle:member;"
    if axis == "polymorphism":
        schema["entities"]["item"]["abstract"] = True
        text += " entity item @abstract;"
        for n in range(variants):
            schema["entities"][f"variant-{n}"] = {"sub": "item"}
            text += f" entity variant-{n} sub item;"
    if axis == "nesting":
        schema["relations"], schema["plays"] = {}, {}
        for level in range(1, variants + 1):
            label, parent = f"edge-{level}", "item" if level == 1 else f"edge-{level - 1}"
            schema["relations"][label] = {
                "owns": {"item-id": {"key": True}, "stock": {}, "price": {}},
                "relates": {"member": {"card": 1}},
            }
            schema["plays"][parent] = {label: ["member"]}
            text += f" relation {label}, owns item-id @key, owns stock, owns price, relates member @card(1); {parent} plays {label}:member;"
    return text, schema


def prepare(
    cache: Path,
    version: str,
    wheel: Path | None,
    width: int,
    axis: str = "base",
    profile: str = released.PROFILE,
) -> tuple[Path, Path, str]:
    venv = cache / ("head" if version == "head" else "233")
    python = venv / "bin/python"
    if not python.exists():
        subprocess.run(["uv", "venv", "-p", "3.13", str(venv)], check=True)
        subprocess.run(released.install_command(version, python, wheel), check=True)
        subprocess.run(
            ["uv", "pip", "install", "-p", str(python), "typedb-driver==3.14.0"], check=True
        )
    suffix = (
        str(width)
        if axis not in ("values", "roles", "polymorphism", "nesting")
        else f"{axis}-{width}"
    )
    if profile != released.PROFILE:
        suffix += "-" + profile.replace("/", "_")
    root = cache / f"models-{version}-{suffix}"
    sql, schema = shape(width, axis)
    if not (root / "generated/release_models/__init__.py").exists():
        (root / "schema/fragments").mkdir(parents=True, exist_ok=True)
        shutil.copy2(released.SCHEMA / "schema.yaml", root / "schema/schema.yaml")
        (root / "schema/fragments/item.yaml").write_text(json.dumps(schema))
        (root / "typebridge.yaml").write_text(
            released.manifest("unused", "127.0.0.1:1729", 8000).replace(released.PROFILE, profile)
        )
        subprocess.run(
            [
                *released.cli_command(python, root / "typebridge.yaml"),
                "schema",
                "generate",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
        )
    return python, root / "generated", sql


def cleanup(address: str, name: str) -> None:
    from typedb.driver import (
        Credentials,
        DriverOptions,
        DriverTlsConfig,
        TypeDB,
    )

    with TypeDB.driver(
        address, Credentials("admin", "password"), DriverOptions(DriverTlsConfig.disabled())
    ) as driver:
        delete_owned(driver, name)


def prepare_node(
    cache: Path,
    version: str,
    package: Path | None,
    width: int,
    axis: str = "base",
    profile: str = released.PROFILE,
) -> Path:
    prefix = cache / f"node-{version}"
    if not (prefix / "node_modules/@type-bridge/node/package.json").exists():
        subprocess.run(released_node.npm_install_command(version, prefix, package), check=True)
    suffix = (
        str(width)
        if axis not in ("values", "roles", "polymorphism", "nesting")
        else f"{axis}-{width}"
    )
    if profile != released.PROFILE:
        suffix += "-" + profile.replace("/", "_")
    models = prefix / f"models-{suffix}"
    if not (models / "dist/index.js").exists():
        root = cache / f"models-{version}-{suffix}"
        manifest = root / "typebridge.yaml"
        manifest.write_text(
            released.manifest("unused", "127.0.0.1:1729", 8000)
            .replace(released.PROFILE, profile)
            .replace("bindings:\n", "bindings:\n  typescript:\n    output: generated/typescript\n")
        )
        venv = cache / ("head" if version == "head" else "233")
        subprocess.run(
            [*released.cli_command(venv / "bin/python", manifest), "schema", "generate"],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        shutil.copytree(root / "generated/typescript", models, dirs_exist_ok=True)
        subprocess.run([str(prefix / "node_modules/.bin/tsc"), "-p", str(models)], check=True)
    return models


def native_limit_failure(stderr):
    for line in stderr.splitlines():
        try:
            diagnostic = json.loads(line)
        except ValueError:
            continue
        if not isinstance(diagnostic, dict):
            continue
        code = diagnostic.get("code")
        if not isinstance(code, str):
            continue
        status = {
            "projected_batch_preparation_allocation_limit": "native_allocation_limit_exceeded",
            "query_remote_plan_limit": "native_plan_limit_exceeded",
            "processed_item_limit": "native_item_limit_exceeded",
        }.get(code)
        if status is not None:
            return {"status": status, "diagnostic": diagnostic}
    return None


def released_nested_failure(config: dict, stderr: str) -> str | None:
    """Recognize the reproduced old Node nested-model hydration failure only."""
    if (
        config.get("version") != "2.3.3"
        or config.get("sdk") != "node"
        or config.get("axis") != "nesting"
        or config.get("op") != "nested"
        or config.get("size", 0) < 2
        or "native projected wire is missing member itemId" not in stderr
    ):
        return None
    for line in stderr.splitlines():
        try:
            diagnostic = json.loads(line)
        except ValueError:
            continue
        if isinstance(diagnostic, dict) and diagnostic.get("error_type") == "TypeError":
            return "2.3.3 Node nested typed rows fail hydration: missing member itemId"
    return None


class Worker:
    def __init__(self, python: Path, config: dict, directory: Path, tap: Tap, budget: float):
        directory.mkdir(parents=True, exist_ok=True)
        path = directory / "config.json"
        path.write_text(json.dumps(config, indent=2))
        self.directory, self.tap, self.budget = directory, tap, budget
        self.seconds = 0.0
        self.next_command = None
        self.report = {"config": config, "status": "working", "host": "shared", "load_blocks": []}
        self.stderr = (directory / "stderr.log").open("w")
        worker = Path(config.get("worker", released.REPO_ROOT / "perf/released/python/scaling.py"))
        self.process = subprocess.Popen(
            [
                "taskset",
                "-c",
                config["cpu_set"],
                str(python),
                "-I",
                str(worker),
                "--config",
                str(path),
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.stderr,
            text=True,
            start_new_session=True,
        )
        assert self.process.stdin is not None and self.process.stdout is not None
        self.stdin, self.stdout = self.process.stdin, self.process.stdout
        self.selector = selectors.DefaultSelector()
        self.selector.register(self.stdout, selectors.EVENT_READ)
        self.advance(resume=False)

    def reply(self, value):
        self.stdin.write(json.dumps(value) + "\n")
        self.stdin.flush()

    def advance(self, resume=True):
        started = time.monotonic()
        phase_started = started

        def record_phase(now):
            nonlocal phase_started
            phases = self.report.setdefault("phase_seconds", {})
            phase = self.report.get("phase", "setup")
            phases[phase] = phases.get(phase, 0.0) + now - phase_started
            phase_started = now

        if resume:
            self.reply(self.next_command)
            self.next_command = None
        sample = None
        sample_deadline = None
        try:
            while True:
                left = self.budget - self.seconds - (time.monotonic() - started)
                if sample_deadline is not None:
                    left = min(left, sample_deadline - time.monotonic())
                if left <= 0 or not self.selector.select(timeout=max(0, left)):
                    if sample_deadline is not None and time.monotonic() >= sample_deadline:
                        self.report["status"] = "sample_ceiling_exceeded"
                        self.report["sample_ceiling"] = {
                            "limit_ns": self.report["config"]["sample_ceiling_ns"]
                        }
                    else:
                        self.report["status"] = "budget_exceeded"
                    self.stop()
                    return sample
                line = self.stdout.readline()
                if not line:
                    if self.report["status"] == "working":
                        self.report["status"] = "error"
                    return sample
                event = json.loads(line)
                if "ready" in event:
                    return sample
                if "capture" in event:
                    sample_deadline = None
                    a, b = event["capture"]
                    response = [
                        query for timestamp, query in self.tap.events if a <= timestamp <= b
                    ]
                    if self.tap.errors:
                        raise RuntimeError(self.tap.errors)
                    self.reply(response)
                elif "result" in event:
                    self.report.update(event["result"])
                    now = time.monotonic()
                    record_phase(now)
                    self.report["phase"] = "worker_shutdown"
                    remaining = self.budget - self.seconds - (now - started)
                    if remaining <= 0:
                        self.report["status"] = "budget_exceeded"
                        self.stop()
                        return sample
                    try:
                        self.process.wait(timeout=remaining)
                    except subprocess.TimeoutExpired:
                        self.report["status"] = "budget_exceeded"
                        self.stop()
                    else:
                        self.report["status"] = (
                            "ok" if self.process.returncode == 0 else "cleanup_error"
                        )
                    return sample
                else:
                    if "sample" in event:
                        sample = event
                        sample_load = os.getloadavg()
                        sample["load_sample"] = sample_load[0]
                        with (self.directory / "progress.jsonl").open("a") as progress:
                            progress.write(json.dumps({"load": sample_load, **event}) + "\n")
                    if "equivalence" in event:
                        self.report["equivalence"] = event["equivalence"]
                    if "hand_equivalence" in event:
                        self.report["hand_equivalence"] = event["hand_equivalence"]
                    if "phase" in event:
                        record_phase(time.monotonic())
                        self.report["phase"] = event["phase"]
                    if "observed_sdk_ns" in event:
                        sample_deadline = None
                        self.report["observed_sdk_ns"] = event["observed_sdk_ns"]
                    if event.get("sdk_started") and self.report["config"].get("sample_ceiling_ns"):
                        sample_deadline = (
                            time.monotonic() + self.report["config"]["sample_ceiling_ns"] / 1e9
                        )
                    if "sample_ceiling" in event:
                        self.report["sample_ceiling"] = event["sample_ceiling"]
                        self.report["status"] = "sample_ceiling_exceeded"
                    if "proxy_port" in event:
                        self.report["config"]["proxy_port"] = event["proxy_port"]
                    if "no_equivalent" in event:
                        self.report["status"] = "no_equivalent"
                        self.report["reason"] = event["no_equivalent"]
                    if "behaviour_differs" in event:
                        self.report["status"] = "behaviour_differs"
                        self.report["reason"] = event["behaviour_differs"]
                    self.reply(None)
        finally:
            record_phase(time.monotonic())
            self.seconds += time.monotonic() - started
            if self.report["status"] not in ("working", "ok"):
                self.report["failed_statement_capture"] = [query for _, query in self.tap.events]
            self.tap.events.clear()

    def stop(self):
        if self.process.poll() is None:
            os.killpg(self.process.pid, signal.SIGTERM)
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(self.process.pid, signal.SIGKILL)
                self.process.wait()
        # Also close descendants if the worker exited before its Node client.
        try:
            os.killpg(self.process.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass

    def finish(self):
        self.stop()
        self.selector.close()
        self.stdin.close()
        self.stdout.close()
        self.stderr.close()
        self.report["seconds"] = self.seconds
        if self.report["status"] == "ok":
            self.report["sdk"] = summary(self.report["samples"])
            self.report["raw_query"] = summary(self.report["raw_query_samples"])
            if self.report.get("hand_query_samples"):
                self.report["hand_query"] = summary(self.report["hand_query_samples"])
            if self.report.get("raw_guard_off_query_samples"):
                self.report["raw_guard_off_query"] = summary(
                    self.report["raw_guard_off_query_samples"]
                )
            if self.report.get("operation_latency_samples"):
                self.report["operation_latency"] = summary(self.report["operation_latency_samples"])
                self.report["throughput_ops_per_second"] = (
                    self.report["operations_per_sample"] * 1e9 / self.report["sdk"]["median_ns"]
                )
        else:
            stderr = (self.directory / "stderr.log").read_text()
            self.report["error"] = stderr[-6000:]
            limit = native_limit_failure(stderr) if self.report["status"] == "error" else None
            if limit is not None:
                self.report["unclassified_status"] = "error"
                self.report["status"] = limit["status"]
                self.report["native_limit"] = limit["diagnostic"]
            elif self.report["status"] == "error":
                reason = released_nested_failure(self.report["config"], stderr)
                if reason is not None:
                    self.report["unclassified_status"] = "error"
                    self.report["status"] = "behaviour_differs"
                    self.report["reason"] = reason
            progress = self.directory / "progress.jsonl"
            if progress.exists():
                self.report["partial_samples"] = [
                    json.loads(line) for line in progress.read_text().splitlines()
                ]
        return self.report


def sampling_policy(elapsed_ns: int, policy: dict) -> dict:
    slow = elapsed_ns > policy["threshold_ns"]
    return {
        "samples": policy["slow_samples" if slow else "samples"],
        "warmup": policy["slow_warmup" if slow else "warmup"],
        "label": policy["label"],
        "calibration_max_sdk_ns": elapsed_ns,
    }


def load_quality(blocks, max_load=None):
    """Reject unstable rounds; low absolute load makes relative drift meaningless."""
    for block in blocks:
        before, after = block["load_before"], block["load_after"]
        observations = [before, after, block.get("load_sample", after)]
        cores = block["cpu_count"]
        if max(observations) > cores:
            return "host_overloaded_discarded"
        if max_load is not None and before > max_load:
            return "load_gate_discarded"
        if max(observations) >= cores / 4 and any(
            abs(value - before) / max(0.01, before) > 0.5 for value in observations
        ):
            return "load_drift_discarded"
    return "ok"


def paired_point(
    specs: list[tuple[Path, dict, Path]], tap: Tap, budget: float, *, max_load=None
) -> list[dict]:
    workers = []
    selected_policy = None
    try:
        for python, config, directory in specs:
            workers.append(Worker(python, config, directory, tap, budget))
        while any(worker.report["status"] == "working" for worker in workers):
            if max_load is not None:
                wait_for_load(max_load)
            before = os.getloadavg()[0]
            pair = []
            for worker in workers:
                if worker.report["status"] == "working":
                    sample = worker.advance()
                    if sample:
                        pair.append((worker, sample))
            after = os.getloadavg()[0]
            policy = specs[0][1].get("sampling_policy")
            if (
                policy
                and selected_policy is None
                and any("observed_sdk_ns" in worker.report for worker in workers)
                and all(
                    "observed_sdk_ns" in worker.report or worker.report["status"] != "working"
                    for worker in workers
                )
            ):
                selected_policy = sampling_policy(
                    max(
                        worker.report["observed_sdk_ns"]
                        for worker in workers
                        if "observed_sdk_ns" in worker.report
                    ),
                    policy,
                )
                for worker in workers:
                    worker.next_command = selected_policy
                    worker.report["sampling_policy"] = selected_policy
            for worker, sample in pair:
                block = {
                    "load_before": before,
                    "load_after": after,
                    "cpu_count": os.cpu_count() or 1,
                    **sample,
                }
                worker.report["load_blocks"].append(block)
        reports = [worker.finish() for worker in workers]
        for report in reports:
            blocks = report["load_blocks"]
            if blocks:
                first = blocks[0]["load_before"]
                report["load_change"] = max(
                    abs(block[key] - first)
                    for block in blocks
                    for key in ("load_before", "load_after")
                ) / max(0.01, first)
                observations = [
                    block.get(key, block["load_after"])
                    for block in blocks
                    for key in ("load_before", "load_after", "load_sample")
                ]
                report["load_range"] = [min(observations), max(observations)]
                report["load_rule"] = {
                    "scope": "interleaved_round",
                    "max_start_load": max_load,
                    "relative_drift": 0.5,
                    "relative_floor_cpu_fraction": 0.25,
                }
        failures = {load_quality(report["load_blocks"], max_load) for report in reports}
        failure = next(
            (
                reason
                for reason in (
                    "host_overloaded_discarded",
                    "load_gate_discarded",
                    "load_drift_discarded",
                )
                if reason in failures
            ),
            None,
        )
        if failure:
            for report in reports:
                if report["status"] == "ok":
                    report["status"] = failure
        if len(reports) == 2 and all(report["status"] == "ok" for report in reports):
            old, new = reports
            proofs = [report.get("equivalence", {}) for report in reports]
            if all(proof.get("status") == "equal" for proof in proofs) and proofs[0].get(
                "sha256"
            ) == proofs[1].get("sha256"):
                ratios = [b / a for a, b in zip(old["samples"], new["samples"], strict=False)]
                new["paired_ratios"] = {
                    "n": len(ratios),
                    "median": statistics.median(ratios),
                    "p05": percentile(ratios, 0.05),
                    "p95": percentile(ratios, 0.95),
                    "samples": ratios,
                }
            else:
                for report in reports:
                    report["status"] = "behaviour_differs_or_unverified"
        for worker, report in zip(workers, reports, strict=True):
            (worker.directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")
        return reports
    finally:
        for worker in workers:
            if not worker.stderr.closed:
                worker.finish()


def wait_for_load(max_load):
    while (current := os.getloadavg()[0]) > max_load:
        print(f"Waiting for load1 <= {max_load}: {current:.2f}", flush=True)
        time.sleep(5)


def measure_block(specs, tap, budget, address, *, max_load=None):
    def attempt(selected):
        if max_load is not None:
            wait_for_load(max_load)
        try:
            return paired_point(selected, tap, budget, max_load=max_load)
        finally:
            errors = []
            for _, config, _ in selected:
                if config.get("keep_database"):
                    continue
                try:
                    cleanup(address, config["database"])
                except Exception as error:
                    errors.append(f"{config['database']}: {error}")
            if errors:
                raise RuntimeError("Owned database cleanup failed: " + "; ".join(errors))

    reports = attempt(specs)
    if any(
        report["status"]
        in ("load_drift_discarded", "host_overloaded_discarded", "load_gate_discarded")
        for report in reports
    ):
        for (_, _, directory), report in zip(specs, reports, strict=True):
            (directory / "discarded-load-report.json").write_text(json.dumps(report, indent=2))
        reports = attempt(
            [(python, config, directory / "retry") for python, config, directory in specs]
        )
        for (_, _, directory), report in zip(specs, reports, strict=True):
            report["retry_directory"] = str(directory / "retry")
            (directory / "report.json").write_text(json.dumps(report, indent=2))
    return reports


def load_text(report: dict) -> str:
    observations = [
        block.get(key, block["load_after"])
        for block in report.get("load_blocks", [])
        for key in ("load_before", "load_after", "load_sample")
    ]
    return f"{min(observations):.2f}–{max(observations):.2f}" if observations else "—"


def render(reports: list[dict]) -> str:
    lines = [
        "# Scaling measurements",
        "",
        "Shared host. Versions alternate for every sample; clients share one fixed CPU set.",
        "Raw = query execution/draining in a pre-opened transaction, rolled back outside the timer.",
        "Residual = SDK minus raw; includes commit and transaction lifecycle, not pure client CPU.",
        "",
        "| TypeDB | SDK | mode | axis | operation | size | version | call | equivalence | median ms | p95 ms | raw ms | hand ms | emission ms | residual ms | statements | n | load1 range | status |",
        "|---|---|---|---|---|---:|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---|",
    ]
    groups = {}
    for report in reports:
        c = report["config"]
        key = (
            c["typedb"],
            c.get("sdk", "python"),
            c.get("mode", "direct"),
            c["axis"],
            c["op"],
            c["version"],
        )
        cells = [
            c["typedb"],
            c.get("sdk", "python"),
            c.get("mode", "direct"),
            c["axis"],
            c["op"],
            str(c["size"]),
            c["version"],
        ]
        cells += [
            c.get("intent", {}).get("call", ""),
            report.get("equivalence", {}).get("status", "unverified"),
        ]
        if report["status"] == "ok":
            sdk, raw = report["sdk"]["median_ns"], report["raw_query"]["median_ns"]
            hand = report.get("hand_query", {}).get("median_ns")
            cells += [
                f"{sdk / 1e6:.3f}",
                f"{report['sdk']['p95_ns'] / 1e6:.3f}",
                f"{raw / 1e6:.3f}",
                f"{hand / 1e6:.3f}" if hand is not None else "—",
                f"{(raw - hand) / 1e6:.3f}" if hand is not None else "—",
                f"{(sdk - raw) / 1e6:.3f}",
                str(sorted(set(report["statement_counts"]))),
            ]
            groups.setdefault(key, []).append((c["size"], sdk))
        else:
            cells += ["—"] * 7
        lines.append(
            "| "
            + " | ".join(
                cells
                + [str(report.get("sdk", {}).get("n", "—")), load_text(report), report["status"]]
            )
            + " |"
        )
    lines += ["", "## Fitted growth and ratios", ""]
    for (server, sdk, mode, axis, op, version), points in groups.items():
        fitted = slope(points)
        lines.append(
            f"- {server} {sdk} {mode} {axis}/{op} {version}: "
            + (
                f"{fitted:.2f} ns/unit least-squares slope ({len(points)} points)."
                if fitted is not None
                else "insufficient points for fitted growth."
            )
        )
        if version == "head":
            old = dict(groups.get((server, sdk, mode, axis, op, "2.3.3"), []))
            lines.append(
                f"  Ratios {sdk} {mode} head/2.3.3: "
                + ", ".join(f"{x}: {y / old[x]:.3f}x" for x, y in points if x in old)
            )
    lines += ["", "## Adjacent-pair ratios (median, p05–p95)", ""]
    for report in reports:
        if "throughput_ops_per_second" in report:
            c = report["config"]
            lines.append(
                f"- {c['typedb']} concurrency {c['size']} {c['version']}: "
                f"{report['throughput_ops_per_second']:.1f} ops/s; per-operation p95 "
                f"{report['operation_latency']['p95_ns'] / 1e6:.3f} ms. Raw timer: {report['raw_timer']}."
            )
        if "paired_ratios" in report:
            c, ratio = report["config"], report["paired_ratios"]
            lines.append(
                f"- {c['typedb']} {c.get('sdk', 'python')} {c.get('mode', 'direct')} {c['axis']}/{c['op']} {c['size']} {c['version']}: {ratio['median']:.3f}x "
                f"({ratio['p05']:.3f}–{ratio['p95']:.3f}x, {ratio['n']} pairs)."
            )
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache-dir", type=Path, required=True)
    parser.add_argument("--core-wheel", type=Path)
    parser.add_argument("--node-package", type=Path)
    parser.add_argument("--sdk", choices=["python", "node"], default="python")
    parser.add_argument("--mode", choices=["direct", "proxy"], default="direct")
    parser.add_argument("--server-binary", type=Path)
    parser.add_argument("--proxy-port", type=int, default=41730)
    parser.add_argument(
        "--server", action="append", required=True, help="VERSION,ADDRESS,HTTP_PORT"
    )
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--axis", action="append", choices=list(AXES))
    parser.add_argument("--version", action="append", choices=["2.3.3", "head"])
    parser.add_argument(
        "--hand-control", action="store_true", help="prove/time independent raw controls"
    )
    parser.add_argument("--op", action="append")
    parser.add_argument("--sizes", help="override the chosen axis points, comma separated")
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--warmup", type=int, default=5)
    parser.add_argument("--budget", type=float, default=300)
    parser.add_argument("--max-load", type=float, default=0, help="wait before blocks; 0 disables")
    parser.add_argument("--tap-port", type=int, default=41720)
    parser.add_argument("--database-prefix", default="tb_perf_")
    parser.add_argument(
        "--cpu-set", default=",".join(map(str, sorted(os.sched_getaffinity(0))[-4:]))
    )
    args = parser.parse_args()
    if args.mode == "proxy" and (args.server_binary is None or not args.server_binary.is_file()):
        parser.error("proxy mode requires a release --server-binary")
    if args.samples < 1 or args.warmup < 1 or args.budget <= 0:
        parser.error("samples, warmup and budget must be positive")
    if args.max_load < 0:
        parser.error("max-load must be nonnegative")
    if not (args.database_prefix.isascii() and args.database_prefix.replace("_", "").isalnum()):
        parser.error("database prefix must be alphanumeric/underscore")
    args.out = args.out.resolve()
    args.cache_dir = args.cache_dir.expanduser().resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    reports = []
    for server in args.server:
        typedb, address, http_port = server.split(",")
        tap = Tap(args.tap_port, int(address.rsplit(":", 1)[1]))
        try:
            for axis in args.axis or list(AXES):
                datasets = {}
                seed_ceiling = {}
                try:
                    sizes, ops = AXES[axis]
                    sizes = [int(size) for size in args.sizes.split(",")] if args.sizes else sizes
                    for op in [name for name in ops if not args.op or name in args.op]:
                        stopped = set()
                        for size in sizes:
                            specs = []
                            loaded = []
                            for version in args.version or ["2.3.3", "head"]:
                                if version in stopped:
                                    continue
                                if axis == "table" and size >= seed_ceiling.get(
                                    version, float("inf")
                                ):
                                    continue
                                directory = args.out / typedb / axis / op / version / str(size)
                                existing = directory / "report.json"
                                if existing.exists():
                                    loaded.append(json.loads(existing.read_text()))
                                    continue
                                width = size if axis in ("width", "polymorphism", "nesting") else 3
                                profile = (
                                    "typedb-3.13.6/v1"
                                    if args.mode == "proxy" and not typedb.startswith("3.12.")
                                    else released.PROFILE
                                )
                                python, models, sql = prepare(
                                    args.cache_dir, version, args.core_wheel, width, axis, profile
                                )
                                node_models = (
                                    prepare_node(
                                        args.cache_dir,
                                        version,
                                        args.node_package,
                                        width,
                                        axis,
                                        profile,
                                    )
                                    if args.sdk == "node"
                                    else None
                                )
                                name = (
                                    datasets.setdefault(
                                        (size, version),
                                        args.database_prefix + uuid.uuid4().hex[:16],
                                    )
                                    if axis == "table"
                                    else args.database_prefix + uuid.uuid4().hex[:16]
                                )
                                config = dict(
                                    mode=args.mode,
                                    server_binary=str(args.server_binary.resolve())
                                    if args.server_binary
                                    else None,
                                    proxy_port=args.proxy_port,
                                    sdk=args.sdk,
                                    hand_control=args.hand_control and axis != "concurrency",
                                    nodeModels=str(node_models) if node_models else None,
                                    version=version,
                                    typedb=typedb,
                                    axis=axis,
                                    op=op,
                                    size=size,
                                    stored=size
                                    if axis in ("table", "result")
                                    or (axis == "batch" and op in ("update_many", "put_existing"))
                                    else 100
                                    if axis == "roles"
                                    else 1000,
                                    width=width if axis == "width" else 3,
                                    models=str(models),
                                    schema=sql,
                                    database=name,
                                    keep_database=axis == "table",
                                    reuse_database=axis == "table",
                                    address=f"127.0.0.1:{tap.port}",
                                    http_port=int(http_port),
                                    samples=args.samples,
                                    warmup=args.warmup,
                                    cpu_set=args.cpu_set,
                                )
                                config["intent"] = intent(
                                    op, size, int(config["stored"]), args.sdk, version
                                )
                                config["data_shape"] = {
                                    "scalar_attributes": config["width"],
                                    "values_per_multivalued_field": size
                                    if axis == "values"
                                    else None,
                                    "role_players_per_root": size if axis == "roles" else None,
                                    "nested_levels": size if axis == "nesting" else None,
                                    "concrete_subtypes": size if axis == "polymorphism" else None,
                                }
                                if args.mode == "proxy" and version == "2.3.3":
                                    loaded.append(
                                        {
                                            "config": config,
                                            "status": "unavailable",
                                            "reason": "2.3.3 generated managers accept direct Database/Transaction only",
                                        }
                                    )
                                else:
                                    specs.append((python, config, directory))
                            measured = []
                            if specs:
                                measured = measure_block(
                                    specs, tap, args.budget, address, max_load=args.max_load or None
                                )
                            for report in loaded + measured:
                                reports.append(report)
                                version = report["config"]["version"]
                                (args.out / "matrix.md").write_text(render(reports))
                                print(typedb, axis, op, version, size, report["status"], flush=True)
                                if report["status"] != "ok":
                                    stopped.add(version)
                                    if (
                                        axis == "table"
                                        and report["status"] == "budget_exceeded"
                                        and report.get("phase") != "seeded"
                                    ):
                                        seed_ceiling[version] = size
                                    if axis == "table" and (size, version) in datasets:
                                        cleanup(address, datasets.pop((size, version)))
                            if any(
                                report["status"] == "budget_exceeded"
                                for report in loaded + measured
                            ):
                                break
                finally:
                    for name in datasets.values():
                        cleanup(address, name)
        finally:
            tap.close()


if __name__ == "__main__":
    main()
