"""Typed firing over the native direct or proxy staged transaction."""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

import asyncio
from abc import ABC, abstractmethod
from collections.abc import AsyncGenerator, Callable, Coroutine
from contextlib import AbstractAsyncContextManager, asynccontextmanager
from enum import Enum
from functools import cached_property, partial
from typing import TYPE_CHECKING, Literal, Self, cast, overload

from type_bridge_core import (
    ProxyConnection,
    QueryCancellation,
    QueryExecutionResourceLimits,
    Transaction,
    TypeBridgeError,
    _error,
    _ModelRegistry,
    _StagedStep,
)

if TYPE_CHECKING:
    from ._step_results import Plan, ReadPlan, _Layout

type _Kind = Literal["read", "write"]


type _Limits = tuple[QueryExecutionResourceLimits, ...]
type _Tokens = tuple[QueryCancellation, ...]


class _Block(Enum):
    open = 0


def _result_shape(value: object, rows: bool) -> object:
    # The core can prove a scan or a create has at most one answer.
    if not rows:
        return value
    if isinstance(value, list):
        return cast(list[object], value)
    return [] if value is None else [value]


class Staged[T]:
    """The typed result of one statement, available after the block commits."""

    def __init__(self, pending: _StagedStep, layout: _Layout, *, rows: bool) -> None:
        self._pending = pending
        self._layout = layout
        self._rows = rows

    @cached_property
    def _value(self) -> T:
        value = self._pending.result(self._layout)
        return cast(T, _result_shape(value, self._rows))

    def result(self) -> T:
        return self._value


class StagedTransaction[K: _Kind]:
    """Stage statements in order. A clean exit commits the block atomically."""

    def __init__(self, tx: Transaction, kind: K, registry: _ModelRegistry | None) -> None:
        self._tx = tx
        self._kind = kind
        self._registry = registry

    def __enter__(self) -> Self:
        self._tx.__enter__()
        return self

    def __exit__(
        self, typ: type[BaseException] | None, err: BaseException | None, traceback: object
    ) -> Literal[False]:
        return self._tx.__exit__(typ, err, traceback)

    @overload
    def stage[T](
        self: StagedTransaction[Literal["read"]], statement: ReadPlan[T], /
    ) -> Staged[T]: ...
    @overload
    def stage[T](self: StagedTransaction[Literal["write"]], statement: Plan[T], /) -> Staged[T]: ...
    def stage[T](self, statement: Plan[T], /) -> Staged[T]:
        from .steps import Plan, ReadPlan

        if not isinstance(statement, Plan):  # pyright: ignore[reportUnnecessaryIsInstance]
            raise TypeError("a plan argument must be a step")
        if self._kind == "read" and not isinstance(statement, ReadPlan):
            raise _error("staged_read_only")
        if (
            self._registry is not None
            and statement._scope()._model.__tb_registry__ is not self._registry
        ):
            raise _error("generated_token_package_mismatch")
        return Staged(
            statement._program().stage(self._tx),
            statement._layout,
            rows=statement._answer == "rows",
        )


class StepConnection(ABC):
    """Fire a generated step on its own or stage several steps together."""

    _step_registry: _ModelRegistry | None = None

    _limits: _Limits = ()
    _tokens: _Tokens = ()

    @abstractmethod
    def _open_step_transaction(
        self, kind: _Kind, limits: _Limits, tokens: _Tokens
    ) -> Transaction: ...

    def with_limits(self, limits: QueryExecutionResourceLimits, /) -> StepConnection:
        """Derive a handle that tightens the supplied dimensions on this connection."""
        return _Derived(self, (*self._limits, limits), self._tokens)

    def with_cancellation(self, token: QueryCancellation, /) -> StepConnection:
        """A cancellation by this token or any parent interrupts the operation."""
        return _Derived(self, self._limits, (*self._tokens, token))

    def _block[K: _Kind](self, kind: K) -> StagedTransaction[K]:
        return StagedTransaction(
            self._open_step_transaction(kind, self._limits, self._tokens), kind, self._step_registry
        )

    @overload
    def read(self, /) -> StagedTransaction[Literal["read"]]: ...
    @overload
    def read[T](self, statement: ReadPlan[T], /) -> T: ...
    def read[T](
        self, statement: ReadPlan[T] | _Block = _Block.open, /
    ) -> T | StagedTransaction[Literal["read"]]:
        tx = self._block("read")
        if isinstance(statement, _Block):
            return tx
        with tx:
            pending = tx.stage(statement)
        return pending.result()

    @overload
    def write(self, /) -> StagedTransaction[Literal["write"]]: ...
    @overload
    def write[T](self, statement: Plan[T], /) -> T: ...
    def write[T](
        self, statement: Plan[T] | _Block = _Block.open, /
    ) -> T | StagedTransaction[Literal["write"]]:
        tx = self._block("write")
        if isinstance(statement, _Block):
            return tx
        with tx:
            pending = tx.stage(statement)
        return pending.result()


class _Derived(StepConnection):
    def __init__(self, parent: StepConnection, limits: _Limits, tokens: _Tokens) -> None:
        self._root = parent._root if isinstance(parent, _Derived) else parent
        self._step_registry = parent._step_registry
        self._limits = limits
        self._tokens = tokens

    def _open_step_transaction(self, kind: _Kind, limits: _Limits, tokens: _Tokens) -> Transaction:
        return self._root._open_step_transaction(kind, limits, tokens)


class _Proxy(StepConnection):
    def __init__(self, native: ProxyConnection, registry: _ModelRegistry) -> None:
        self._native = native
        self._step_registry = registry

    def _open_step_transaction(self, kind: _Kind, limits: _Limits, tokens: _Tokens) -> Transaction:
        return self._native._step_transaction(kind, limits, tokens)


def _proxy_factory[**P](  # pyright: ignore[reportUnusedFunction]
    connect: Callable[P, ProxyConnection], registry: _ModelRegistry
) -> Callable[P, StepConnection]:
    def open_proxy(*args: P.args, **kwargs: P.kwargs) -> StepConnection:
        return _Proxy(connect(*args, **kwargs), registry)

    return open_proxy


def _direct_factory[**P, T: StepConnection](  # pyright: ignore[reportUnusedFunction]
    connect: Callable[P, T], registry: _ModelRegistry
) -> Callable[P, T]:
    def open_direct(*args: P.args, **kwargs: P.kwargs) -> T:
        db = connect(*args, **kwargs)
        db._step_registry = registry
        return db

    return open_direct


async def _run[T](
    token: QueryCancellation, operation: Callable[[], T], *, writes: bool = False
) -> T:
    # Signal the driver on task cancellation, and wait for its classified
    # outcome even if the task is cancelled again. A dispatched commit may
    # already have succeeded, or its signed reply may have been lost.
    worker = asyncio.create_task(asyncio.to_thread(operation))
    cancelled = None
    while True:
        try:
            result = await asyncio.shield(worker)
            break
        except asyncio.CancelledError as exc:
            if worker.cancelled():
                raise
            token.cancel()
            cancelled = exc
        except TypeBridgeError as exc:
            if cancelled is not None and exc.code in (
                "provider_cancelled",
                "cancelled_before_dispatch",
            ):
                raise cancelled from exc
            raise
    if cancelled is not None and not writes:
        raise cancelled
    return result


class AsyncStepConnection:
    """Await single statements or use an async staged transaction block."""

    def __init__(self, connection: StepConnection) -> None:
        self._connection: StepConnection | None = connection

    @property
    def _db(self) -> StepConnection:
        if self._connection is None:
            raise _error("query_resource_closed")
        return self._connection

    async def close(self) -> None:
        """Release this handle. Other views retain their connection."""
        # Release the final native owner off the event loop.
        await asyncio.to_thread(self._release)

    def _release(self) -> None:
        self._connection = None

    def with_limits(self, limits: QueryExecutionResourceLimits, /) -> AsyncStepConnection:
        return AsyncStepConnection(self._db.with_limits(limits))

    def with_cancellation(self, token: QueryCancellation, /) -> AsyncStepConnection:
        return AsyncStepConnection(self._db.with_cancellation(token))

    @asynccontextmanager
    async def _block[K: _Kind](self, kind: K) -> AsyncGenerator[StagedTransaction[K]]:
        token = QueryCancellation()
        db = self._db.with_cancellation(token)
        tx = await _run(token, lambda: db._block(kind).__enter__())
        try:
            yield tx
        except BaseException as exc:
            await _run(token, partial(tx.__exit__, type(exc), exc, exc.__traceback__))
            raise
        else:
            await _run(token, lambda: tx.__exit__(None, None, None), writes=kind == "write")

    @overload
    def read(self, /) -> AbstractAsyncContextManager[StagedTransaction[Literal["read"]]]: ...
    @overload
    def read[T](self, statement: ReadPlan[T], /) -> Coroutine[None, None, T]: ...
    def read[T](
        self, statement: ReadPlan[T] | _Block = _Block.open, /
    ) -> Coroutine[None, None, T] | AbstractAsyncContextManager[StagedTransaction[Literal["read"]]]:
        if isinstance(statement, _Block):
            return self._block("read")
        token = QueryCancellation()
        db = self._db.with_cancellation(token)
        return _run(token, lambda: db.read(statement))

    @overload
    def write(self, /) -> AbstractAsyncContextManager[StagedTransaction[Literal["write"]]]: ...
    @overload
    def write[T](self, statement: Plan[T], /) -> Coroutine[None, None, T]: ...
    def write[T](
        self, statement: Plan[T] | _Block = _Block.open, /
    ) -> (
        Coroutine[None, None, T] | AbstractAsyncContextManager[StagedTransaction[Literal["write"]]]
    ):
        if isinstance(statement, _Block):
            return self._block("write")
        token = QueryCancellation()
        db = self._db.with_cancellation(token)
        return _run(token, lambda: db.write(statement), writes=True)


def _async_factory[**P](  # pyright: ignore[reportUnusedFunction]
    connect: Callable[P, StepConnection],
) -> Callable[P, Coroutine[None, None, AsyncStepConnection]]:
    async def open_async(*args: P.args, **kwargs: P.kwargs) -> AsyncStepConnection:
        return AsyncStepConnection(await asyncio.to_thread(connect, *args, **kwargs))

    return open_async
