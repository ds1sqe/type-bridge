"""Shared SDK deadline fixture's Python consumer (real TypeDB, direct/proxy)."""

from __future__ import annotations

import importlib
import json
import os
import shutil
import subprocess
import time
from pathlib import Path
from types import ModuleType
from typing import Any

import pytest

from type_bridge import CommitOutcomeUnknown, TypeBridgeError

ROOT = Path(__file__).resolve().parents[3]
FIXTURE_DIR = os.environ.get("TB_DEADLINE_FIXTURE_DIR")
pytestmark = [
    pytest.mark.integration,
    pytest.mark.proxy,
    pytest.mark.skipif(not FIXTURE_DIR, reason="requires the SDK deadline live fixture"),
]


def _purchase_models(
    directory: Path, scope: str, profile: str, paths: pytest.MonkeyPatch
) -> ModuleType:
    """Generate a caller against the purchase schema under this proxy's scope."""
    suite = ROOT / "tests/contracts/sdk_conformance/writes/purchase"
    shutil.copytree(suite / "schema", directory / "schema")
    package = f"deadline_{scope.replace('-', '_')}"
    (directory / "typebridge.yaml").write_text(
        f"""format: typebridge.workspace/v1
schema:
  root: schema/schema.yaml
  ownership: exclusive
  managed-scope: {scope}
compatibility:
  semantic-profile: {profile}
migrations:
  directory: migrations/v2
  app-label: purchase
bindings:
  python:
    output: generated/{package}
"""
    )
    subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "--manifest-path",
            str(ROOT / "type-bridge-core/Cargo.toml"),
            "-p",
            "type-bridge-cli",
            "--",
            "schema",
            "generate",
        ],
        cwd=directory,
        check=True,
    )
    paths.syspath_prepend(str(directory / "generated"))
    return importlib.import_module(package)


def _check_timeout(error: TypeBridgeError, transport: str) -> None:
    # The proxy's signed refusal can race the client's own deadline.
    if transport == "proxy" and isinstance(error, CommitOutcomeUnknown):
        assert error.code == "commit_outcome_unknown"
        assert not error.retry_safe
        return
    assert error.code == "transaction_deadline_exceeded"
    timeline: Any = error.details["execution_timeline"]["value"]
    stamps = timeline["stamps"]
    assert stamps[0]["phase"] == "fired"
    assert stamps[-1]["phase"] == "failed"
    assert stamps[-1]["failing_phase"] == ("fired" if transport == "direct" else "accepted"), (
        error.details
    )
    assert not any(stamp["phase"] == "db_write" for stamp in stamps)


@pytest.mark.parametrize("transport", ["direct", "proxy"])
def test_deadline_none_and_typed_timeout(
    transport: str, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    assert FIXTURE_DIR is not None
    live = json.loads((Path(FIXTURE_DIR) / "fixture.json").read_text())
    entry = live["entries"][f"python-{transport}"]
    m = _purchase_models(tmp_path, entry["scope"], live["profile"], monkeypatch)
    # The fixture has no declared keys. Match the stocked item and a buyer
    # who can pay before changing either and recording the purchase.
    item = m.Item.exact().where(m.Item.item_id == "I1", m.Item.stock > 0)
    buyer = m.Account.exact().where(m.Account.account_id == "A1", m.Account.balance >= item.price)
    purchase = m.plan(
        item,
        buyer,
        item.set(stock=item.stock - 1),
        buyer.set(balance=buyer.balance - item.price),
        m.Purchase.insert(order_id="O1", buyer=buyer, item=item),
    ).count()
    arm = Path(entry["arm"])
    for timeout, delay in [(1_000, 2_000), (0, 61_000)]:
        limits = m.QueryExecutionResourceLimits(
            timeout_milliseconds=timeout, collect_phase_timestamps=True
        )
        if transport == "direct":
            db = m.connect(
                m.DirectConnectionPolicy(
                    entry["address"],
                    entry["database"],
                    http_port=int(os.environ["TYPEDB_HTTP_PORT"]),
                    answer_limits=limits,
                )
            )
        else:
            db = m.connect_proxy(entry["endpoint"], answer_limits=limits)
        try:
            if timeout:
                pending = None
                with pytest.raises(TypeBridgeError) as raised, db.write() as tx:
                    pending = tx.stage(purchase)
                    arm.write_text(str(delay))
                _check_timeout(raised.value, transport)
                assert pending is not None
                with pytest.raises(TypeBridgeError):
                    pending.result()
                # Let the deliberately held pre-open send settle before the next call.
                time.sleep(2.1)
            else:
                with db.write() as tx:
                    pending = tx.stage(purchase)
                    arm.write_text(str(delay))
                    started = time.monotonic()
                assert time.monotonic() - started > 60
                # The timed-out purchase changed nothing. This purchase still matches.
                assert pending.result() == 1
            assert not arm.exists(), "the test-only relay must actually delay the call"
        finally:
            arm.unlink(missing_ok=True)
            if transport == "direct":
                db.close()
