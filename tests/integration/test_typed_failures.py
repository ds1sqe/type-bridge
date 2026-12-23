"""Live raw provider failures and commit certainty through the Python SDK."""

import json
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor
from contextlib import suppress
from pathlib import Path
from uuid import uuid4

import pytest
from type_bridge_core import PyDatabase

from type_bridge import (
    CommitOutcomeUnknown,
    CommitRejected,
    RawQueryError,
    TypeBridgeError,
)

pytestmark = pytest.mark.integration

FIXTURE = json.loads(
    (Path(__file__).resolve().parents[1] / "contracts/typed-failure-scenarios.json").read_bytes()
)


@pytest.mark.parametrize("case", ["stc2", "cnt5", "cnt9", "paused"])
def test_python_typed_provider_failure(case: str) -> None:
    address = os.getenv("TYPEDB_ADDRESS")
    container = os.getenv("TYPE_BRIDGE_FAILURE_CONTAINER")
    if not address or not container:
        pytest.skip("requires isolated failure-smoke environment and owned pause container")
    assert container.startswith("tb-failure-smoke-")
    db = PyDatabase.connect(
        address, f"tb_failure_python_{uuid4().hex}", http_port=int(os.environ["TYPEDB_HTTP_PORT"])
    )
    db.create_database()
    try:
        _raw_provider_failure(db, case, container)
    finally:
        db.delete_database()
        db.close()


@pytest.mark.parametrize("case", ["stc2", "cnt5", "cnt9"])
def test_python_raw_provider_failure_without_pause(clean_db, case: str) -> None:
    _raw_provider_failure(clean_db, case, None)


def _raw_provider_failure(db, case: str, container: str | None) -> None:
    contexts = []
    try:
        schema = db.raw_transaction("schema")
        contexts.append(schema)
        schema.execute_query(FIXTURE["schema"])
        schema.commit()
        seed = db.raw_transaction("write")
        contexts.append(seed)
        seed.execute_query(FIXTURE["seed"])
        seed.commit()
        tx = db.raw_transaction("write")
        contexts.append(tx)
        if case == "stc2":
            other = db.raw_transaction("write")
            contexts.append(other)
            tx.execute_query(FIXTURE["purchase"])
            other.execute_query(FIXTURE["purchase"])
            with ThreadPoolExecutor(max_workers=2) as pool:
                futures = [pool.submit(context.commit) for context in [tx, other]]
                errors = [future.exception() for future in futures]
            assert sum(error is None for error in errors) == 1
            error = next(error for error in errors if error is not None)
            assert isinstance(error, TypeBridgeError)
            read = db.raw_transaction("read")
            contexts.append(read)
            assert read.execute_query(FIXTURE["stock_read"])["answers"] == [{"stock": 0}]
        elif case == "cnt5":
            tx.execute_query(FIXTURE["cnt5"])
            with pytest.raises(TypeBridgeError) as caught:
                tx.commit()
            error = caught.value
        elif case == "cnt9":
            with pytest.raises(RawQueryError) as caught:
                tx.execute_query(FIXTURE["cnt9"])
            error = caught.value
        else:
            tx.execute_query(FIXTURE["paused"])
            assert container is not None
            subprocess.run(["docker", "pause", container], check=True)
            try:
                with pytest.raises(TypeBridgeError) as caught:
                    tx.commit()
                error = caught.value
            finally:
                subprocess.run(["docker", "unpause", container], check=True)
        # A raw commit failure is a typed commit outcome, coded
        # commit_definitely_aborted when TypeDB rejected it; a refused query
        # is a RawQueryError. TypeDB's own code is the provider_code detail.
        expected = {
            "stc2": CommitRejected,
            "cnt5": CommitRejected,
            "cnt9": RawQueryError,
            "paused": CommitOutcomeUnknown,
        }[case]
        assert type(error) is expected
        provider = error.details.get("provider_code", {}).get("value")
        if case == "paused":
            assert error.code == "commit_outcome_unknown"
            assert provider
        else:
            assert error.code == (
                "provider_operation_failed" if case == "cnt9" else "commit_definitely_aborted"
            )
            assert provider == {"stc2": "STC2", "cnt5": "CNT5", "cnt9": "CNT9"}[case]
        assert error.retry_safe is (case != "paused")
        print(case, type(error).__name__, error.code, provider)
    finally:
        for context in contexts:
            with suppress(RuntimeError):
                context.close()


def test_python_unknown_schema_type_fails_as_stale_schema(clean_db) -> None:
    """A plan valid under its authority names a type the database lacks:
    TypeDB refuses it (INF2) and the Python failure code is stale_schema."""
    from type_bridge_core import plan_authority

    from type_bridge._native import core_database_for
    from type_bridge.plan import Plan

    purchase = json.loads(
        (Path(__file__).resolve().parents[1] / "fixtures/plan_builder/purchase.json").read_bytes()
    )
    authority = plan_authority(
        bytes.fromhex(purchase["declared_hex"]), purchase["scope"], purchase["profile"]
    )

    class Item:
        __type_id__ = '{"kind":"entity","label":"item"}'

    plan = Plan.builder()
    plan.exact(Item)
    built = plan.count().build(authority)
    tx = core_database_for(clean_db).staged_transaction("read", commit_on_exit=False)
    pending = tx.stage(built)
    with pytest.raises(Exception) as raised:
        tx.commit()
    tx.close()
    assert getattr(raised.value, "code", None) == "stale_schema", raised.value
    failure = getattr(raised.value, "failure", None)
    assert failure is not None and failure.code == "INF2"
    with pytest.raises(Exception):
        pending.result()
