"""Race cleanup retries only TypeDB's in-use refusal, within its deadline (offline)."""

from __future__ import annotations

from types import SimpleNamespace

import pytest

from type_bridge import TypeBridgeError

from . import driver
from .driver import Target

TARGET = Target("127.0.0.1:1729", 8000, "d23_owned")


def _refusal(code: str | None) -> TypeBridgeError:
    return TypeBridgeError(
        "provider",
        "provider_operation_failed",
        "The database provider could not complete the requested operation",
        details={
            "operation": {"kind": "text", "value": "write"},
            **({} if code is None else {"provider_code": {"kind": "text", "value": code}}),
        },
    )


class _Server:
    """Deletes refused with `refusals` in turn, then accepted, on a fake clock."""

    def __init__(self, refusals: list[TypeBridgeError | None]) -> None:
        self.refusals = refusals
        self.now = 1000.0
        self.attempts = 0
        self.closed = 0

    def delete_database(self) -> None:
        self.attempts += 1
        refusal = self.refusals[min(self.attempts, len(self.refusals)) - 1]
        if refusal is not None:
            raise refusal

    def close(self) -> None:
        self.closed += 1

    def sleep(self, seconds: float) -> None:
        self.now += seconds


@pytest.fixture
def server(monkeypatch: pytest.MonkeyPatch, request: pytest.FixtureRequest) -> _Server:
    fake = _Server(request.param)
    monkeypatch.setattr(driver, "connect", lambda target: fake)
    monkeypatch.setattr(
        driver, "time", SimpleNamespace(monotonic=lambda: fake.now, sleep=fake.sleep)
    )
    return fake


@pytest.mark.parametrize("server", [[_refusal("DBD2"), _refusal("DBD2"), None]], indirect=True)
def test_in_use_refusals_are_waited_out(server: _Server) -> None:
    driver.drop_database(TARGET)
    assert (server.attempts, server.closed, server.now) == (3, 3, 1002.0)


@pytest.mark.parametrize(
    "server",
    [[_refusal("DBC1")], [_refusal(None)], [RuntimeError("unrelated")]],
    indirect=True,
)
def test_other_failures_propagate_at_once(server: _Server) -> None:
    with pytest.raises((TypeBridgeError, RuntimeError)) as caught:
        driver.drop_database(TARGET)
    assert caught.value is server.refusals[0]
    assert (server.attempts, server.closed, server.now) == (1, 1, 1000.0)


@pytest.mark.parametrize("server", [[_refusal("DBD2")]], indirect=True)
def test_an_in_use_refusal_propagates_at_the_deadline(server: _Server) -> None:
    with pytest.raises(TypeBridgeError) as caught:
        driver.drop_database(TARGET)
    assert caught.value.details["provider_code"]["value"] == "DBD2"
    assert server.now == 1000.0 + driver.DROP_SECONDS
    assert server.attempts == server.closed == int(driver.DROP_SECONDS) + 1
