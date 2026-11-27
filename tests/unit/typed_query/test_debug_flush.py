"""``type_bridge.debug.flush`` waits for every queued native debug record."""

from __future__ import annotations

import asyncio
import json
import logging
import subprocess
import sys
from collections.abc import Iterator
from pathlib import Path

import pytest
from type_bridge_core import plan_authority

from type_bridge import debug
from type_bridge.plan import Plan

FIXTURE = json.loads(
    (Path(__file__).parents[2] / "fixtures" / "plan_builder" / "purchase.json").read_text()
)
# Well under the 1024-record queue, so no record is dropped.
BUILDS = 100


class Item:
    __type_id__ = '{"kind":"entity","label":"item"}'


def build_plans(count: int) -> None:
    """Build `count` plans; each emits one `type_bridge.plan.build` record."""
    authority = plan_authority(
        bytes.fromhex(FIXTURE["declared_hex"]), FIXTURE["scope"], FIXTURE["profile"]
    )
    for _ in range(count):
        plan = Plan.builder()
        plan.exact(Item)
        plan.count()
        plan.build(authority)


class Builds(logging.Handler):
    def __init__(self) -> None:
        super().__init__(logging.DEBUG)
        self.count = 0

    def emit(self, record: logging.LogRecord) -> None:
        if json.loads(record.getMessage())["name"] == "type_bridge.plan.build":
            self.count += 1


@pytest.fixture
def builds() -> Iterator[Builds]:
    # Deliver earlier tests' records before this handler can count them.
    debug.flush()
    handler = Builds()
    logger = logging.getLogger("type_bridge.plan")
    level = logger.level
    logger.setLevel(logging.DEBUG)
    logger.addHandler(handler)
    try:
        yield handler
    finally:
        logger.removeHandler(handler)
        logger.setLevel(level)


def test_flush_delivers_every_record_emitted_before_it(builds: Builds) -> None:
    build_plans(BUILDS)
    debug.flush()
    assert builds.count == BUILDS


def test_flush_from_a_coroutine_delivers_every_record(builds: Builds) -> None:
    async def run() -> int:
        build_plans(BUILDS)
        debug.flush()
        return builds.count

    assert asyncio.run(run()) == BUILDS


def test_flush_inside_a_record_handler_refuses_instead_of_waiting() -> None:
    errors: list[RuntimeError] = []

    class Reentrant(logging.Handler):
        def emit(self, record: logging.LogRecord) -> None:
            try:
                debug.flush()
            except RuntimeError as error:
                errors.append(error)

    debug.flush()
    handler = Reentrant(logging.DEBUG)
    logger = logging.getLogger("type_bridge.plan")
    level = logger.level
    logger.setLevel(logging.DEBUG)
    logger.addHandler(handler)
    try:
        build_plans(1)
        debug.flush()
    finally:
        logger.removeHandler(handler)
        logger.setLevel(level)
    assert len(errors) == 1
    assert "handler" in str(errors[0])


def test_flush_without_a_handler_returns_promptly() -> None:
    # pytest attaches root handlers, so measure in a process without any.
    code = (
        "import runpy, time; from type_bridge import debug; "
        f"ns = runpy.run_path({str(Path(__file__).resolve())!r}); "
        "start = time.monotonic(); debug.flush(); ns['build_plans'](10); debug.flush(); "
        "print(time.monotonic() - start)"
    )
    result = subprocess.run(
        [sys.executable, "-c", code], capture_output=True, text=True, check=True, timeout=60
    )
    assert float(result.stdout) < 5
