"""``type_bridge.debug.flush`` waits for every queued native debug record."""

from __future__ import annotations

import asyncio
import json
import logging
import os
import subprocess
import sys
import threading
import time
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
# With a slow handler, these take at least a quarter second to deliver.
SLOW_BUILDS = 50
SLOW_DELIVERY = 0.005
THIS_FILE = str(Path(__file__).resolve())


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
    def __init__(self, delay: float = 0) -> None:
        super().__init__(logging.DEBUG)
        self.count = 0
        self.delay = delay

    def emit(self, record: logging.LogRecord) -> None:
        if json.loads(record.getMessage())["name"] == "type_bridge.plan.build":
            time.sleep(self.delay)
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


def test_flush_waits_for_records_another_thread_emitted(builds: Builds) -> None:
    # The slow handler keeps the records queued, so the flush must wait for them.
    builds.delay = SLOW_DELIVERY
    emitter = threading.Thread(target=build_plans, args=(SLOW_BUILDS,))
    emitter.start()
    emitter.join()
    assert builds.count < SLOW_BUILDS
    debug.flush()
    assert builds.count == SLOW_BUILDS


def test_flush_from_a_coroutine_delivers_every_record(builds: Builds) -> None:
    builds.delay = SLOW_DELIVERY

    async def run() -> tuple[int, int]:
        build_plans(SLOW_BUILDS)
        queued = builds.count
        debug.flush()
        return queued, builds.count

    queued, delivered = asyncio.run(run())
    assert queued < SLOW_BUILDS
    assert delivered == SLOW_BUILDS


def test_flush_delivers_every_record_of_a_burst(builds: Builds) -> None:
    build_plans(BUILDS)
    debug.flush()
    assert builds.count == BUILDS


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
        f"ns = runpy.run_path({THIS_FILE!r}); "
        "start = time.monotonic(); debug.flush(); ns['build_plans'](10); debug.flush(); "
        "print(time.monotonic() - start)"
    )
    result = subprocess.run(
        [sys.executable, "-c", code], capture_output=True, text=True, check=True, timeout=60
    )
    assert float(result.stdout) < 5


@pytest.mark.skipif(not hasattr(os, "fork"), reason="needs os.fork")
def test_flush_in_a_forked_child_delivers_the_childs_records() -> None:
    # The parent's logging thread does not survive fork; the child starts its own.
    code = f"""
import logging, os, runpy, signal, time, warnings
from type_bridge import debug
warnings.simplefilter("ignore", DeprecationWarning)  # fork with threads running
ns = runpy.run_path({THIS_FILE!r})
ns["build_plans"](3)  # still queued in the parent when it forks
pid = os.fork()
if pid == 0:
    handler = ns["Builds"]()
    logger = logging.getLogger("type_bridge.plan")
    logger.setLevel(logging.DEBUG)
    logger.addHandler(handler)
    debug.flush()
    ns["build_plans"](5)
    debug.flush()
    os._exit(0 if handler.count == 5 else 1)
deadline = time.monotonic() + 30
while time.monotonic() < deadline:
    done, status = os.waitpid(pid, os.WNOHANG)
    if done:
        os._exit(os.waitstatus_to_exitcode(status))
    time.sleep(0.05)
os.kill(pid, signal.SIGKILL)  # a hung child must not outlive the test
os._exit(1)
"""
    subprocess.run([sys.executable, "-c", code], check=True, timeout=60)


@pytest.mark.skipif(sys.platform == "win32", reason="needs SIGINT delivered by os.kill")
def test_ctrl_c_interrupts_a_waiting_flush() -> None:
    code = f"""
import logging, os, runpy, signal, threading, time
from type_bridge import debug
ns = runpy.run_path({THIS_FILE!r})

class Stuck(logging.Handler):
    def emit(self, record):
        time.sleep(60)

logger = logging.getLogger("type_bridge.plan")
logger.setLevel(logging.DEBUG)
logger.addHandler(Stuck(logging.DEBUG))
ns["build_plans"](1)
# A process started with SIGINT ignored (a background job) would never see
# the interrupt; this process takes Python's handler while it waits.
previous = signal.signal(signal.SIGINT, signal.default_int_handler)
threading.Timer(0.5, os.kill, (os.getpid(), signal.SIGINT)).start()
try:
    debug.flush()
    interrupted = False
except KeyboardInterrupt:
    interrupted = True
finally:
    signal.signal(signal.SIGINT, previous)
os._exit(0 if interrupted else 1)
"""
    subprocess.run([sys.executable, "-c", code], check=True, timeout=30)


def test_import_works_where_the_platform_has_no_fork() -> None:
    # Windows has neither function; the native module must load without them.
    code = """
import os
for name in ("fork", "register_at_fork"):
    vars(os).pop(name, None)
import type_bridge
"""
    subprocess.run([sys.executable, "-c", code], check=True, timeout=60)
