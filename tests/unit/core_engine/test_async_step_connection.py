"""Cancellation while a provider worker owns a transaction or its commit."""

import asyncio
from threading import Event

import pytest
from type_bridge_core import QueryCancellation, TypeBridgeError, _error

from type_bridge._step_connection import _run


@pytest.mark.parametrize("outcome", ["provider_cancelled", "commit_outcome_unknown", "committed"])
def test_task_cancellation_waits_for_the_provider_outcome(outcome: str) -> None:
    async def check() -> None:
        token = QueryCancellation()
        loop = asyncio.get_running_loop()
        started = asyncio.Event()
        release = Event()

        def commit() -> int:
            loop.call_soon_threadsafe(started.set)
            assert release.wait(timeout=10)
            if outcome == "provider_cancelled":
                raise _error("provider_cancelled")
            if outcome == "commit_outcome_unknown":
                raise _error("commit_outcome_unknown")
            return 3

        task = asyncio.create_task(_run(token, commit, writes=True))
        try:
            await asyncio.wait_for(started.wait(), timeout=10)
            for _ in range(2):
                task.cancel()
                await asyncio.sleep(0)
                assert token.is_cancelled and not task.done()
        finally:
            release.set()
        if outcome == "committed":
            assert await task == 3
        elif outcome == "provider_cancelled":
            with pytest.raises(asyncio.CancelledError):
                await task
        else:
            with pytest.raises(TypeBridgeError) as failure:
                await task
            assert failure.value.code == outcome

    asyncio.run(check())
