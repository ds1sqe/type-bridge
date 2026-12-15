"""Verify the guide’s SDK source includes and the Python conformance producer’s recovery behavior."""

from __future__ import annotations

import importlib.util
import re
from pathlib import Path
from types import ModuleType, SimpleNamespace
from typing import Any, Literal

import pytest

from type_bridge import CommitConflict, CommitOutcomeUnknown, CommitRejected, Failure

ROOT = Path(__file__).resolve().parents[3]
GUIDE = ROOT / "docs/guide/concurrency.md"
PURCHASE = ROOT / "examples/purchase"
INCLUDE = re.compile(r'^ *--8<-- "([^":]+):([a-z][-_0-9a-z]*)"$', re.MULTILINE)


@pytest.fixture(scope="module")
def recovery() -> ModuleType:
    spec = importlib.util.spec_from_file_location(
        "docs_purchase_recovery", PURCHASE / "python/recovery.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_every_guide_include_names_a_section_of_an_existing_file() -> None:
    # pymdownx.snippets skips a missing file or section silently.
    includes = INCLUDE.findall(GUIDE.read_text(encoding="utf-8"))
    assert {path for path, _ in includes} == {
        "examples/purchase/ts/program.ts",
        "examples/purchase/rust/main.rs",
        "examples/purchase/c/program.c",
    }
    for path, section in includes:
        text = (ROOT / path).read_text(encoding="utf-8")
        for marker in ("start", "end"):
            assert text.count(f"--8<-- [{marker}:{section}]") == 1, (path, section, marker)


def _failure(reason: Literal["conflict", "cardinality"] | None, code: str) -> Failure:
    return Failure("commit", reason, None, None, 0, code)


def _conflict() -> CommitConflict:
    return CommitConflict(
        "transaction", "commit_definitely_aborted", "conflict", failure=_failure("conflict", "STC2")
    )


def _rejected() -> CommitRejected:
    return CommitRejected(
        "transaction",
        "commit_definitely_aborted",
        "rejected",
        failure=_failure("cardinality", "CNT5"),
    )


def _unknown() -> CommitOutcomeUnknown:
    return CommitOutcomeUnknown(
        "transaction",
        "commit_outcome_unknown",
        "unknown",
        failure=_failure(None, "STC1"),
        retry_safe=False,
    )


class Transaction:
    """A staged block that commits on a clean exit."""

    def __init__(self, result: int | bool, failure: BaseException | None = None) -> None:
        self.result, self.failure = result, failure
        self.staged: list[object] = []
        self.commits = 0
        self.closed = False

    def stage(self, plan: object) -> SimpleNamespace:
        self.staged.append(plan)
        return SimpleNamespace(result=lambda: self.result)

    def __enter__(self) -> Transaction:
        return self

    def __exit__(self, exc_type: object, *_: object) -> None:
        self.closed = True
        if exc_type is None:
            self.commits += 1
            if self.failure:
                raise self.failure


class Database:
    """Opens one fresh transaction per attempt; commits fail as scripted."""

    def __init__(self, *failures: BaseException, answer: int = 1) -> None:
        self.failures, self.answer = list(failures), answer
        self.opened: list[Transaction] = []

    def write(self) -> Transaction:
        failure = self.failures.pop(0) if self.failures else None
        self.opened.append(Transaction(self.answer, failure))
        return self.opened[-1]


def test_buy_retries_a_conflict_on_a_fresh_transaction(
    recovery: ModuleType, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(recovery.time, "sleep", lambda _: None)
    plan = object()
    db = Database(_conflict(), _conflict())
    assert recovery.buy(db, plan) is True
    assert [tx.commits for tx in db.opened] == [1, 1, 1]
    assert all(tx.closed and tx.staged == [plan] for tx in db.opened)


def test_buy_reports_a_failed_condition_without_retrying(recovery: ModuleType) -> None:
    db = Database(answer=0)
    assert recovery.buy(db, object()) is False
    assert len(db.opened) == 1


@pytest.mark.parametrize("failure", [_rejected, _unknown])
def test_buy_raises_every_other_commit_failure_at_once(recovery: ModuleType, failure: Any) -> None:
    db = Database(failure())
    with pytest.raises((CommitRejected, CommitOutcomeUnknown)):
        recovery.buy(db, object())
    assert len(db.opened) == 1


def test_buy_raises_the_last_conflict(
    recovery: ModuleType, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(recovery.time, "sleep", lambda _: None)
    db = Database(*[_conflict() for _ in range(3)])
    with pytest.raises(CommitConflict):
        recovery.buy(db, object(), attempts=3)
    assert len(db.opened) == 3


def _proxy(tx: Transaction, check: Transaction | None = None) -> Any:
    return SimpleNamespace(write=lambda: tx, read=lambda: check)


def _lost_reply() -> CommitOutcomeUnknown:
    return CommitOutcomeUnknown(
        "transaction",
        "commit_outcome_unknown",
        "the proxy reply was not received",
        retry_safe=False,
    )


@pytest.mark.parametrize("count", [0, 1])
def test_buy_over_proxy_uses_the_committed_count(recovery: ModuleType, count: int) -> None:
    tx = Transaction(count)
    statement = object()
    assert recovery.buy_over_proxy(_proxy(tx), statement, object()) is (count == 1)
    assert (tx.staged, tx.commits, tx.closed) == ([statement], 1, True)


@pytest.mark.parametrize("applied", [True, False])
def test_buy_over_proxy_reads_the_database_after_a_lost_reply(
    recovery: ModuleType, applied: bool
) -> None:
    tx = Transaction(1, _lost_reply())
    check = Transaction(applied)
    placed = object()
    assert recovery.buy_over_proxy(_proxy(tx, check), object(), placed) is applied
    assert (tx.commits, tx.closed) == (1, True)
    assert (check.staged, check.commits, check.closed) == ([placed], 1, True)


def test_buy_over_proxy_raises_a_definite_failure(recovery: ModuleType) -> None:
    tx = Transaction(1, _conflict())
    with pytest.raises(CommitConflict):
        recovery.buy_over_proxy(_proxy(tx), object(), object())
    assert tx.closed
