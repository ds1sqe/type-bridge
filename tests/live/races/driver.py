"""Race staged statements from separate processes on a live TypeDB (#253).

Each racer is a `spawn` process with its own connection and staged
block. It builds its statements, stages them, waits on a barrier with the
other racers, and then commits. A staged block opens nothing until
commit, so the barrier releases three commits that overlap on the server.
When the host is slow they can still run one after another; every scenario
accepts the serial outcome too and checks its invariant on the final state.

The statements are step values of `race_models`, the package
`type-bridge schema generate` writes for the schema in `workspace/`; the
test puts it on `sys.path`, and spawned racers inherit that path.
"""

from __future__ import annotations

import importlib
import multiprocessing
import os
import subprocess
import threading
import time
import uuid
from collections import Counter
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from multiprocessing.synchronize import Barrier
from pathlib import Path
from queue import Empty
from types import ModuleType
from typing import Any, Protocol

from type_bridge_core import PyDatabase

from type_bridge import TypeBridgeError
from type_bridge.session import Database
from type_bridge.steps import Plan, ReadPlan, StepConnection

WORKSPACE = Path(__file__).parent / "workspace"
PROCESSES = 3
DEFAULT_ROUNDS = 5
BARRIER_SECONDS = 120.0
RESULT_SECONDS = 300.0

# The workspace schema as TypeDB receives it. It must match
# workspace/schema/fragments/races.yaml: the generated package trusts that
# declaration and does not check the live schema.
SCHEMA_TYPEQL = """define
attribute item-id, value string; attribute stock, value integer; attribute price, value integer;
attribute account-id, value string; attribute balance, value integer;
attribute order-id, value string; attribute name, value string; attribute on-call, value boolean;
attribute shift-id, value string;
entity item, owns item-id @key, owns stock @card(0..1), owns price @card(0..1), plays purchase:item;
entity account, owns account-id @key, owns balance @card(0..1), plays purchase:buyer;
entity doctor, owns name @key, owns on-call @card(0..1), plays assignment:assignee @card(0..1);
entity shift, owns shift-id @key, plays assignment:target;
relation purchase, relates buyer, relates item, owns order-id @key;
relation assignment, relates assignee, relates target;
"""


def rounds(environ: Mapping[str, str]) -> int:
    """Rounds per scenario: TB_RACE_ROUNDS, or 5."""
    raw = environ.get("TB_RACE_ROUNDS", "").strip()
    if not raw:
        return DEFAULT_ROUNDS
    value = int(raw)
    if value < 1:
        raise ValueError(f"TB_RACE_ROUNDS must be at least 1, got {value}")
    return value


@dataclass(frozen=True)
class Target:
    """One live TypeDB database."""

    address: str
    http_port: int
    database: str


@dataclass(frozen=True)
class Outcome:
    """One racer's commit, as plain data that crosses the process boundary.

    `kind` is `committed` (with each staged statement's matched count),
    `conflict` (CommitConflict), `rejected` (CommitRejected or a typed
    query-phase failure), `unknown` (CommitOutcomeUnknown) or `error`.
    """

    kind: str
    code: str | None = None
    phase: str | None = None
    matched: tuple[int, ...] = ()
    error_class: str | None = None
    retry_safe: bool | None = None
    detail: str = ""

    @property
    def label(self) -> str:
        """`committed:1,0`, `conflict:STC2`, `rejected:CNT5`, ..."""
        if self.kind == "committed":
            return "committed:" + ",".join(str(count) for count in self.matched)
        return f"{self.kind}:{self.code}"


class _Failure(Protocol):
    code: str | None
    phase: str
    retry_safe: bool


def classify(error: BaseException) -> Outcome:
    """Map an SDK commit error to an Outcome by its class and typed failure."""
    from type_bridge import CommitConflict, CommitOutcomeUnknown, CommitRejected

    failure: _Failure | None = getattr(error, "failure", None)
    if isinstance(error, CommitOutcomeUnknown):
        kind = "unknown"
    elif isinstance(error, CommitConflict):
        kind = "conflict"
    elif isinstance(error, CommitRejected) or (failure is not None and failure.code):
        kind = "rejected"
    else:
        kind = "error"
    return Outcome(
        kind,
        code=failure.code if failure is not None else None,
        phase=failure.phase if failure is not None else None,
        error_class=type(error).__name__,
        retry_safe=getattr(error, "retry_safe", None),
        detail=f"{type(error).__name__}: {error}",
    )


def tally(outcomes: Iterable[Outcome]) -> Counter[str]:
    """Count outcomes by label."""
    return Counter(outcome.label for outcome in outcomes)


def winners(outcomes: Iterable[Outcome]) -> int:
    """Racers that committed and whose first statement matched."""
    return sum(1 for o in outcomes if o.kind == "committed" and o.matched and o.matched[0] > 0)


# -------------------------------------------------------------- statements


def models() -> ModuleType:
    """The generated `race_models` package."""
    return importlib.import_module("race_models")


def purchase(order: str, account: str) -> Plan[int]:
    """The one-statement purchase of item I1: stock and balance checked and taken."""
    m = models()
    item = m.Item.exact().where(m.Item.item_id == "I1", m.Item.stock > 0)
    buyer = m.Account.exact().where(
        m.Account.account_id == account, m.Account.balance >= item.price
    )
    return m.plan(
        item,
        buyer,
        item.set(stock=item.stock - 1),
        buyer.set(balance=buyer.balance - item.price),
        m.Purchase.insert(order_id=order, buyer=buyer, item=item),
    ).count()


def off_call(doctor: str, colleague: str, *, touch: bool) -> Plan[int]:
    """Take `doctor` off call while `colleague` is on call.

    The check reads the colleague's on-call ownership and writes nothing
    there, so concurrent racers write-skew. With `touch` the statement also
    rewrites that ownership with its own value, which takes its lock.
    """
    m = models()
    me = m.Doctor.exact().where(m.Doctor.name == doctor, m.Doctor.on_call == True)  # noqa: E712
    other = m.Doctor.exact().where(m.Doctor.name == colleague, m.Doctor.on_call == True)  # noqa: E712
    if touch:
        return m.plan(me, other, me.set(on_call=False), other.set(on_call=other.on_call)).count()
    return m.plan(me, other, me.set(on_call=False)).count()


def assign(doctor: str, shift: str) -> Plan[int]:
    """Assign `doctor` to `shift`; `plays assignee @card(0..1)` is the rule."""
    m = models()
    return m.Assignment.insert(
        assignee=m.Doctor.exact().where(m.Doctor.name == doctor),
        target=m.Shift.exact().where(m.Shift.shift_id == shift),
    ).count()


def claim_key(stock: int) -> Plan[int]:
    """Insert item K1; `item-id @key` lets one racer have it."""
    return models().Item.insert(item_id="K1", stock=stock).count()


def bulk_items(prefix: str, rows: int) -> Plan[list[Any]]:
    """Insert `rows` items with ids `prefix0`, `prefix1`, ...; it answers the items."""
    m = models()
    return m.Item.insert([m.Item(item_id=f"{prefix}{number}") for number in range(rows)])


def count_of(model: Any, **equal: str | int | bool) -> ReadPlan[int]:
    """Count exact `model` instances whose fields equal the given values."""
    conditions = [getattr(model, attribute) == value for attribute, value in equal.items()]
    things = model.exact()
    return (things.where(*conditions) if conditions else things).count()


# --------------------------------------------------------------- scenarios

DOCTORS = ("alice", "bob", "carol")
# The commit paths raced on one stock update, outside the scenarios.
ORDINARY_MODES = ("raw-transaction", "step-write", "step-block")


@dataclass(frozen=True)
class Scenario:
    """Seed TypeQL, and the statements racer `index` stages."""

    seed: tuple[str, ...]
    statements: Callable[[int], list[Plan[int]]]


def _skew(index: int, *, touch: bool) -> list[Plan[int]]:
    # Cyclic: racer i reads doctor i+1 and takes doctor i off call.
    me, colleague = DOCTORS[index], DOCTORS[(index + 1) % len(DOCTORS)]
    return [off_call(me, colleague, touch=touch)]


DOCTOR_SEED = tuple(
    f'insert $d isa doctor, has name "{name}", has on-call true;' for name in DOCTORS
)

SCENARIOS: dict[str, Scenario] = {
    "purchase": Scenario(
        (
            'insert $i isa item, has item-id "I1", has stock 1, has price 40;',
            *(
                f'insert $a isa account, has account-id "A{i}", has balance 100;'
                for i in range(PROCESSES)
            ),
        ),
        lambda i: [purchase(f"O{i}", f"A{i}")],
    ),
    "skew": Scenario(DOCTOR_SEED, lambda i: _skew(i, touch=False)),
    "touch": Scenario(DOCTOR_SEED, lambda i: _skew(i, touch=True)),
    "plays-card": Scenario(
        (
            'insert $d isa doctor, has name "alice", has on-call true;',
            *(f'insert $s isa shift, has shift-id "S{i}";' for i in range(PROCESSES + 1)),
        ),
        lambda i: [assign("alice", f"S{i}")],
    ),
    "key": Scenario((), lambda i: [claim_key(i)]),
}


# -------------------------------------------------------------- live setup


def connect(target: Target) -> PyDatabase:
    """A bare connection, for raw TypeQL and database administration."""
    return PyDatabase.connect(target.address, target.database, http_port=target.http_port)


def connect_steps(target: Target) -> Database:
    """A connection of the generated package, for its statements."""
    m = models()
    policy = m.DirectConnectionPolicy(target.address, target.database, http_port=target.http_port)
    return m.connect(policy)


def fresh_database(base: Target, label: str, seed: Iterable[str]) -> Target:
    """Create a database with the schema and seed; return its target."""
    prefix = os.environ.get("TB_RACE_DATABASE_PREFIX", "tb_race_")
    name = f"{prefix}{label.replace('-', '_')}_{os.getpid()}_{uuid.uuid4().hex[:8]}"
    target = Target(base.address, base.http_port, name)
    db = connect(target)
    try:
        db.create_database()
        schema = db.transaction("schema")
        schema.execute_query(SCHEMA_TYPEQL)
        schema.commit()
        queries = list(seed)
        if queries:
            write = db.transaction("write")
            for query in queries:
                write.execute_query(query)
            write.commit()
    finally:
        db.close()
    return target


DROP_SECONDS = 120.0


def drop_database(target: Target) -> None:
    """Delete the database, waiting out server-side transactions.

    After a pause the server can still hold the abandoned client's
    transaction for a while, and refuses the delete until it ends (DBD2).
    """
    deadline = time.monotonic() + DROP_SECONDS
    while True:
        db = connect(target)
        try:
            db.delete_database()
            return
        except TypeBridgeError as error:
            if not _in_use(error) or time.monotonic() >= deadline:
                raise
        finally:
            db.close()
        time.sleep(1.0)


def _in_use(error: TypeBridgeError) -> bool:
    """TypeDB refused the delete because a transaction holds the database."""
    code = error.details.get("provider_code", {}).get("value")
    return error.code == "provider_operation_failed" and code == "DBD2"


def read_counts(
    target: Target, statements: Mapping[str, Callable[[ModuleType], ReadPlan[int]]]
) -> dict[str, int]:
    """Run count statements in one staged read block."""
    db = connect_steps(target)
    try:
        with db.read() as tx:
            pending = {name: tx.stage(build(models())) for name, build in statements.items()}
        return {name: answer.result() for name, answer in pending.items()}
    finally:
        db.close()


def _matched(answer: object) -> int:
    """A count answers itself; a write answering models, their number."""
    return answer if isinstance(answer, int) else len(answer) if isinstance(answer, list) else -1


def _commit(
    db: StepConnection,
    statements: Sequence[Plan[object]],
    before_commit: Callable[[], object] = lambda: None,
    after_commit: Callable[[], object] = lambda: None,
) -> Outcome:
    """Stage the statements and bracket the write block's exit before reading results."""
    try:
        with db.write() as tx:
            pending = [tx.stage(statement) for statement in statements]
            before_commit()
    except Exception as error:  # noqa: BLE001 - the typed failure is the outcome
        return classify(error)
    finally:
        after_commit()
    return Outcome("committed", matched=tuple(_matched(answer.result()) for answer in pending))


def commit_alone(target: Target, statements: Callable[[], Sequence[Plan[object]]]) -> Outcome:
    """Stage and commit statements in one block, with no racer."""
    db = connect_steps(target)
    try:
        return _commit(db, statements())
    finally:
        db.close()


# ------------------------------------------------------------------ racing


def _ordinary_racer(target: Target, mode: str, index: int, barrier: Barrier) -> Outcome:
    """Race an eager raw transaction, a one-statement write or a staged block."""
    if mode == "raw-transaction":
        native = connect(target)
        try:
            tx = native.transaction("write")
            try:
                tx.execute_query(
                    f'match $i isa item, has item-id "I1"; update $i has stock {index + 10};'
                )
                barrier.wait(BARRIER_SECONDS)
                tx.commit()
            finally:
                tx.close()
        except Exception as error:  # noqa: BLE001 - inspect the SDK's actual exception class
            return classify(error)
        finally:
            native.close()
        return Outcome("committed", matched=(1,))
    m = models()
    item = m.Item.exact().where(m.Item.item_id == "I1")
    restock: Plan[int] = item.set(stock=index + 10).count()
    db = connect_steps(target)
    try:
        if mode == "step-block":
            return _commit(db, [restock], lambda: barrier.wait(BARRIER_SECONDS))
        barrier.wait(BARRIER_SECONDS)
        try:
            matched = db.write(restock)
        except Exception as error:  # noqa: BLE001 - inspect the SDK's actual exception class
            return classify(error)
        return Outcome("committed", matched=(matched,))
    finally:
        db.close()


def _racer(
    target: Target,
    scenario: str,
    index: int,
    barrier: Barrier,
    results: Any,
) -> None:
    outcome = Outcome("error", detail="racer did not finish")
    try:
        if scenario in ORDINARY_MODES:
            outcome = _ordinary_racer(target, scenario, index, barrier)
            return
        db = connect_steps(target)
        try:
            statements = SCENARIOS[scenario].statements(index)
            outcome = _commit(db, statements, lambda: barrier.wait(BARRIER_SECONDS))
        finally:
            db.close()
    except Exception as error:  # noqa: BLE001 - reported to the parent as an error outcome
        barrier.abort()
        outcome = Outcome("error", detail=f"{type(error).__name__}: {error}")
    finally:
        results.put((index, os.getpid(), outcome))


def race(target: Target, scenario: str) -> list[Outcome]:
    """Run one round: PROCESSES racers, one process and connection each."""
    context = multiprocessing.get_context("spawn")
    barrier = context.Barrier(PROCESSES)
    results = context.Queue()
    processes = [
        context.Process(target=_racer, args=(target, scenario, index, barrier, results))
        for index in range(PROCESSES)
    ]
    for process in processes:
        process.start()
    collected: dict[int, Outcome] = {}
    pids: set[int] = set()
    try:
        for _ in processes:
            index, pid, outcome = results.get(timeout=RESULT_SECONDS)
            collected[index] = outcome
            pids.add(pid)
    except Empty as error:
        raise AssertionError(f"{scenario}: a racer did not report: {collected!r}") from error
    finally:
        for process in processes:
            process.join(timeout=30)
            if process.is_alive():
                process.kill()
    assert pids.isdisjoint({os.getpid()}) and len(pids) == PROCESSES, "one process per racer"
    return [collected[index] for index in range(PROCESSES)]


# ----------------------------------------------------------- paused server

# One statement holds at most 4096 input rows; 25 statements of 4000 make
# a commit long enough (seconds) to pause the server inside it.
BULK_STATEMENTS = 25
BULK_ROWS = 4000
BULK_ITEMS = BULK_STATEMENTS * BULK_ROWS
PAUSE_ATTEMPTS = 12
COMMIT_SECONDS = 180.0


def _bulk() -> list[Plan[list[Any]]]:
    return [bulk_items(f"P{number}-", BULK_ROWS) for number in range(BULK_STATEMENTS)]


def next_pause(
    delay: float, ceiling: float, outcome: Outcome, elapsed: float
) -> tuple[float, float]:
    """The next pause delay and commit-time ceiling after a missed pause.

    A commit that went through finished before the pause, so its time is
    the new ceiling and the next pause lands a little before it. A failure
    without a typed commit outcome paused before the commit was sent, so
    the next pause moves halfway towards the ceiling.
    """
    if outcome.kind == "committed":
        return elapsed * 0.85, elapsed
    return (delay + ceiling) / 2, ceiling


def timed_commit(target: Target) -> tuple[Outcome, float]:
    """Time the unpaused write block's exit, from staging complete to commit return.

    Reading 100,000 models with result() can take another 14 seconds after
    the server answered. Including that time aims the pause at the client.
    """
    statements = _bulk()
    times: list[float] = []

    def mark() -> None:
        times.append(time.perf_counter())

    db = connect_steps(target)
    try:
        outcome = _commit(db, statements, before_commit=mark, after_commit=mark)
    finally:
        db.close()
    if len(times) < 2:  # staging failed: nothing was committed or timed
        return outcome, 0.0
    return outcome, times[1] - times[0]


def commit_while_paused(target: Target, container: str, delay: float) -> tuple[Outcome, float]:
    """Start the bulk commit, `docker pause` the container after `delay`
    seconds, and unpause it once the commit has returned. Returns the
    outcome and the seconds the commit took.

    As in the baseline, time from the staging barrier through the write
    block's exit, excluding the client's result materialisation.
    """
    statements = _bulk()
    staged = threading.Barrier(2)
    box: dict[str, Outcome] = {}
    finished: list[float] = []
    db = connect_steps(target)

    def commit() -> None:
        try:
            box["outcome"] = _commit(
                db,
                statements,
                before_commit=lambda: staged.wait(BARRIER_SECONDS),
                after_commit=lambda: finished.append(time.perf_counter()),
            )
        finally:
            # Staging failed before the barrier: release the waiting caller.
            staged.abort()

    try:
        thread = threading.Thread(target=commit, daemon=True)
        thread.start()
        try:
            staged.wait(BARRIER_SECONDS)
        except threading.BrokenBarrierError:
            thread.join(COMMIT_SECONDS)
            raise AssertionError(f"the bulk statements did not stage: {box}") from None
        started = time.perf_counter()
        time.sleep(delay)
        subprocess.run(["docker", "pause", container], check=True, capture_output=True)
        try:
            thread.join(COMMIT_SECONDS)
        finally:
            subprocess.run(["docker", "unpause", container], check=True, capture_output=True)
        thread.join(COMMIT_SECONDS)
        if thread.is_alive():
            raise AssertionError("the paused commit never returned")
    finally:
        db.close()
    return box["outcome"], finished[0] - started
