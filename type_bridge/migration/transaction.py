"""Callback-scoped execution on the engine's migration transaction."""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

from typing import TYPE_CHECKING, cast

if TYPE_CHECKING:
    from type_bridge_core import JsonValue, PyTransactionContext, _ModelRegistry

    from type_bridge.steps import Plan


class MigrationTransaction:
    """Execute generated plans and raw TypeQL in one migration step.

    The engine owns commit, rollback and close. The handle expires when the
    callback finishes or is cancelled. After TypeDB acknowledges cleanup, a
    cancelled step reports `migration_execution_cancelled`.

    If a write fails after dispatch, later calls raise the same typed
    error. Returning normally after catching it rolls back the step and
    reports the original error code to the migration caller.
    """

    def __init__(
        self, native_transaction: PyTransactionContext, registry: _ModelRegistry | None = None
    ) -> None:
        self._registry = registry
        self._native_tx = native_transaction

    def execute[T](self, statement: Plan[T], /) -> T:
        """Run a step immediately in the migration's transaction and return its answer."""
        from type_bridge.steps import Plan

        if not isinstance(statement, Plan):  # pyright: ignore[reportUnnecessaryIsInstance]
            raise TypeError("a plan argument must be a step")
        program = statement._program(self._registry, self._native_tx)
        value = program.execute(self._native_tx, statement._layout)
        return cast(T, value)

    def execute_query(self, query: str) -> dict[str, JsonValue]:
        """Run raw TypeQL and return the ordinary raw API's answer.

        After an error, later queries can run if TypeDB kept the transaction
        open. If TypeDB aborted it, later queries report `raw_transaction_failed`.
        """
        return self._native_tx.execute_query(query)
