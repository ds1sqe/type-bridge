"""Delivery control for the native ``type_bridge.plan`` and ``type_bridge.io`` records."""

from __future__ import annotations

from type_bridge_core import _debug_flush

__all__ = ["flush"]


def flush() -> None:
    """Return once every debug record emitted before the call has reached ``logging``.

    The native engine queues its debug records, and one background thread hands
    them to the ``type_bridge.plan`` and ``type_bridge.io`` loggers in emission
    order. A record can therefore reach its handler after the operation that
    emitted it has returned. ``flush`` waits until that thread has delivered
    every record queued before the call, including every record of an operation
    whose result the caller already holds. It releases the GIL while it waits
    and returns at once when nothing is queued.

    Call it from synchronous code or from a coroutine. Records that arrived while
    the queue was full were dropped and are not recovered.

    Raises:
        RuntimeError: When called from a handler that is receiving a TypeBridge
            debug record; that wait could never finish.
    """
    _debug_flush()
