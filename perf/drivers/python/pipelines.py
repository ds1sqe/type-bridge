"""The major TypeBridge pipelines through the Python SDK, against a live TypeDB.

Usage::

    python -m perf.drivers.python.pipelines --out FILE --cli PATH
        [--iterations N] [--warmup N] [--pipeline NAME]... [--work-dir DIR]

The same data pipelines, seeds and statements as the Rust driver
(``type-bridge-core/crates/perf/src/bin/pipelines.rs``), written as the
``type-bridge-perf-pipelines/v1`` report. ``migration_apply`` is a CLI
operation with no Python SDK entry, so only the Rust report has it.

The pipelines fire step values of the workspace's generated ``perf_models``
package through its ``connect``.

Each iteration is timed from the Python call that starts building its
statements to the last decoded answer. Stage times come from the private recorder
``type_bridge_core._perf_stages()``, which exists only in a binding built
with ``--features perf-stages``. TypeDB comes from ``TYPEDB_ADDRESS``,
``TYPEDB_HTTP_PORT``, ``TYPEDB_USERNAME`` and ``TYPEDB_PASSWORD``.

``--binding`` instead times the offline ops of ``perf.harness.binding``
with no TypeDB (the CLI still sets up the workspace for its generated
package) and writes a ``type-bridge-perf-binding/v1`` report.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from types import ModuleType
from typing import TYPE_CHECKING, Any

import type_bridge_core

from perf.drivers.workspace import Workspace

if TYPE_CHECKING:
    from type_bridge.steps import StepConnection

FORMAT = "type-bridge-perf-pipelines/v1"
BINDING_FORMAT = "type-bridge-perf-binding/v1"
SEEDED_ITEMS = 1_000
FILTER_STOCK = 900
BATCH_ROWS = 1_000
MIXED_BATCH_ROWS = 50
DOCTORS = 10
# The data pipelines, in run order, with logical operations per iteration.
PIPELINES: dict[str, int] = {
    "insert_one": 1,
    "fetch_by_key": 1,
    "fetch_filtered": 1,
    "update": 1,
    "delete": 1,
    "batch_given_rows_1k": BATCH_ROWS,
    "staged_mixed": 1,
}
# The offline ``--binding`` ops, in report order (perf/harness/binding.py).
BINDING_OPS = ("build_purchase", "build_rows_1k", "encode_rows_1k")


# -------------------------------------------------------------- statements
# Step values of the generated package, which ``main`` loads.


def insert_one(m: ModuleType, number: int) -> Any:
    return m.Item.insert(item_id=f"new-{number}", stock=number, price=5).count()


def insert_rows(m: ModuleType, prefix: str, numbers: range) -> Any:
    """One statement over given rows; it answers the inserted models."""
    return m.Item.insert([m.Item(item_id=f"{prefix}{n}", stock=n, price=5) for n in numbers])


def fetch_key(m: ModuleType, key: str) -> Any:
    item = m.Item.where(m.Item.item_id == key)
    return m.select(item.stock, item.price)


def fetch_stocked(m: ModuleType) -> Any:
    item = m.Item.where(m.Item.stock >= FILTER_STOCK)
    return m.select(item.item_id, item.stock)


def restock_key(m: ModuleType, key: str) -> Any:
    item = m.Item.where(m.Item.item_id == key)
    return item.set(stock=item.stock + 1).count()


def delete_key(m: ModuleType, key: str) -> Any:
    return m.Item.where(m.Item.item_id == key).delete().count()


def buy(m: ModuleType, order: str) -> Any:
    """The one-statement purchase of ``I1`` by ``A1``, the binding ops' purchase."""
    item = m.Item.get("I1").where(m.Item.stock > 0)
    buyer = m.Account.get("A1").where(m.Account.balance >= item.price)
    return m.plan(
        buyer,
        item.set(stock=item.stock - 1),
        buyer.set(balance=buyer.balance - item.price),
        m.Purchase.insert(order_id=order, buyer=buyer, item=item),
    )


def touch(m: ModuleType) -> Any:
    """Rewrite every doctor's on-call value with itself, taking its lock."""
    doctor = m.Doctor.all()
    return doctor.set(on_call=doctor.on_call).count()


def orders(m: ModuleType, prefix: str, rows: int) -> Any:
    """Orders ``{prefix}{n}`` of ``I1`` by ``A1``: one statement over given rows with players."""
    return m.Purchase.insert(
        [
            m.Purchase.insert(
                order_id=f"{prefix}{n}", buyer=m.Account.get("A1"), item=m.Item.get("I1")
            )
            for n in range(rows)
        ]
    ).count()


# --------------------------------------------------------------- iterations


def expect(answer: object, rows: int) -> None:
    if isinstance(answer, int):
        actual = answer
    elif isinstance(answer, list):
        actual = len(answer)  # pyright: ignore[reportUnknownArgumentType]
    else:
        raise AssertionError(f"unexpected answer {answer!r}")
    if actual != rows:
        raise AssertionError(f"{actual} rows, expected {rows}")


def seed(name: str, db: StepConnection, m: ModuleType, iterations: int) -> None:
    if name in ("fetch_by_key", "fetch_filtered", "update"):
        db.write(insert_rows(m, "item-", range(SEEDED_ITEMS)))
    elif name == "delete":
        db.write(insert_rows(m, "doomed-", range(iterations)))
    elif name == "staged_mixed":
        # One stocked item and one funded account, enough for every purchase,
        # and the on-call doctors the touch rewrites.
        db.write(m.Item.insert(item_id="I1", stock=1_000_000, price=1))
        db.write(m.Account.insert(account_id="A1", balance=1_000_000_000))
        db.write(
            m.Doctor.insert([m.Doctor.insert(name=f"D{n}", on_call=True) for n in range(DOCTORS)])
        )


def iteration(name: str, db: StepConnection, m: ModuleType, number: int) -> None:
    key = f"item-{number % SEEDED_ITEMS}"
    if name == "insert_one":
        expect(db.write(insert_one(m, number)), 1)
    elif name == "fetch_by_key":
        expect(db.read(fetch_key(m, key)), 1)
    elif name == "fetch_filtered":
        expect(db.read(fetch_stocked(m)), SEEDED_ITEMS - FILTER_STOCK)
    elif name == "update":
        expect(db.write(restock_key(m, key)), 1)
    elif name == "delete":
        expect(db.write(delete_key(m, f"doomed-{number}")), 1)
    elif name == "batch_given_rows_1k":
        expect(db.write(insert_rows(m, f"batch-{number}-", range(BATCH_ROWS)).count()), BATCH_ROWS)
    elif name == "staged_mixed":
        with db.write() as tx:
            bought = tx.stage(buy(m, f"O{number}").count())
            touched = tx.stage(touch(m))
            batch = tx.stage(orders(m, f"B{number}-", MIXED_BATCH_ROWS))
        expect(bought.result(), 1)
        expect(touched.result(), DOCTORS)
        expect(batch.result(), MIXED_BATCH_ROWS)
    else:
        raise ValueError(f"{name} is not a step data pipeline")


# ------------------------------------------------------------------- driver


@dataclass
class Config:
    out: Path
    cli: Path
    work_dir: Path
    iterations: int
    warmup: int
    only: list[str]
    binding: bool
    address: str
    http_port: int
    username: str
    password: str
    samples: dict[str, list[dict[str, object]]] = field(default_factory=dict)


def _stage_reader() -> Callable[[], dict[str, int]]:
    reader = getattr(type_bridge_core, "_perf_stages", None)
    if reader is None:
        raise SystemExit(
            "error: type_bridge_core has no _perf_stages(); build it with `--features perf-stages`"
        )
    return reader


def connect_steps(config: Config, m: ModuleType, database: str) -> StepConnection:
    policy = m.DirectConnectionPolicy(
        config.address, database, config.username, config.password, config.http_port
    )
    return m.connect(policy)


def measure(
    config: Config, stages: Callable[[], dict[str, int]], run: Callable[[int], None]
) -> list[dict[str, object]]:
    samples: list[dict[str, object]] = []
    for number in range(config.warmup + config.iterations):
        stages()
        started = time.perf_counter_ns()
        run(number)
        total = time.perf_counter_ns() - started
        recorded = stages()
        if number >= config.warmup:
            samples.append({"total_ns": total, "stages": dict(sorted(recorded.items()))})
    return samples


def run_pipeline(
    name: str,
    config: Config,
    workspace: Workspace,
    m: ModuleType,
    stages: Callable[[], dict[str, int]],
) -> list[dict[str, object]]:
    database = f"tb_perf_py_{os.getpid()}_{name}"
    try:
        workspace.apply(database)
        db = connect_steps(config, m, database)
        try:
            seed(name, db, m, config.warmup + config.iterations)
            return measure(config, stages, lambda number: iteration(name, db, m, number))
        finally:
            db.close()
    finally:
        workspace.drop(database, config.username, config.password)


def parse(argv: Sequence[str] | None, env: dict[str, str]) -> Config:
    parser = argparse.ArgumentParser(prog="python -m perf.drivers.python.pipelines")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cli", type=Path, required=True, help="type-bridge CLI binary")
    parser.add_argument("--work-dir", type=Path)
    parser.add_argument("--iterations", type=int, default=30)
    parser.add_argument("--warmup", type=int, default=5)
    parser.add_argument("--pipeline", action="append", default=[], choices=sorted(PIPELINES))
    parser.add_argument("--binding", action="store_true", help="time the offline binding ops")
    arguments = parser.parse_args(argv)
    for name in ("TYPEDB_USERNAME", "TYPEDB_PASSWORD"):
        if not arguments.binding and not env.get(name):
            parser.error(f"set {name} for the TypeDB login")
    if arguments.iterations < 1 or arguments.warmup < 1:
        parser.error("--iterations and --warmup take positive counts")
    return Config(
        out=arguments.out,
        cli=arguments.cli,
        work_dir=arguments.work_dir or Path(tempfile.mkdtemp(prefix="type-bridge-perf-py-")),
        iterations=arguments.iterations,
        warmup=arguments.warmup,
        only=arguments.pipeline,
        binding=arguments.binding,
        address=env.get("TYPEDB_ADDRESS") or "localhost:1729",
        http_port=int(env.get("TYPEDB_HTTP_PORT") or "8000"),
        username=env.get("TYPEDB_USERNAME", ""),
        password=env.get("TYPEDB_PASSWORD", ""),
    )


def binding(config: Config, m: ModuleType) -> dict[str, object]:
    """Time the offline ops: no database opens, since staging needs a connected one.

    Each op takes a step statement's plan bytes, which builds its plans:
    the purchase and the 1k-row insert from their values, and the same
    insert's plan bytes again from its statement value.
    """
    rows = insert_rows(m, "batch-", range(BATCH_ROWS))
    calls: dict[str, Callable[[], object]] = {
        "build_purchase": lambda: buy(m, "O0").plan_bytes(),
        "build_rows_1k": lambda: insert_rows(m, "batch-", range(BATCH_ROWS)).plan_bytes(),
        "encode_rows_1k": rows.plan_bytes,
    }
    ops = []
    for name in BINDING_OPS:
        call = calls[name]
        samples = []
        for number in range(config.warmup + config.iterations):
            started = time.perf_counter_ns()
            call()
            elapsed = time.perf_counter_ns() - started
            if number >= config.warmup:
                samples.append(elapsed)
        ops.append({"name": name, "samples_ns": samples})
    return {"format": BINDING_FORMAT, "binding": "python", "warmup": config.warmup, "ops": ops}


def main(argv: Sequence[str] | None = None) -> int:
    config = parse(argv, dict(os.environ))
    stages = _stage_reader()
    workspace = Workspace.create(config.work_dir, config.cli, config.address, config.http_port)
    package = workspace.models()
    if config.binding:
        config.out.parent.mkdir(parents=True, exist_ok=True)
        text = json.dumps(binding(config, package), indent=2) + "\n"
        config.out.write_text(text, encoding="utf-8")
        return 0
    pipelines = []
    for name, operations in PIPELINES.items():
        if config.only and name not in config.only:
            continue
        print(f"pipeline {name}", file=sys.stderr)
        samples = run_pipeline(name, config, workspace, package, stages)
        pipelines.append({"name": name, "operations": operations, "samples": samples})
    report = {
        "format": FORMAT,
        "binding": "python",
        "warmup": config.warmup,
        "pipelines": pipelines,
    }
    config.out.parent.mkdir(parents=True, exist_ok=True)
    config.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
