"""Synchronous firing over the native direct or proxy staged transaction."""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from enum import Enum
from functools import cached_property
from typing import TYPE_CHECKING, Literal, Self, cast, overload

from type_bridge_core import ProxyConnection, Transaction, _error, _ModelRegistry, _StagedStep

if TYPE_CHECKING:
    from ._step_results import Plan, ReadPlan, _Layout

type _Kind = Literal["read", "write"]


class _Block(Enum):
    open = 0


class Staged[T]:
    """The typed result of one statement, available after the block commits."""

    def __init__(self, pending: _StagedStep, layout: _Layout) -> None:
        self._pending = pending
        self._layout = layout

    @cached_property
    def _value(self) -> T:
        return cast(T, self._pending.result(self._layout))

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
            raise _error("step_plan_argument")
        if self._kind == "read" and not isinstance(statement, ReadPlan):
            raise _error("staged_read_only")
        if (
            self._registry is not None
            and statement._scope()._model.__tb_registry__ is not self._registry
        ):
            raise _error("generated_token_package_mismatch")
        return Staged(statement._program().stage(self._tx), statement._layout)


class StepConnection(ABC):
    """Fire a generated step on its own or stage several steps together."""

    _step_registry: _ModelRegistry | None = None

    @abstractmethod
    def _open_step_transaction(self, kind: _Kind) -> Transaction: ...

    @overload
    def read(self, /) -> StagedTransaction[Literal["read"]]: ...
    @overload
    def read[T](self, statement: ReadPlan[T], /) -> T: ...
    def read[T](
        self, statement: ReadPlan[T] | _Block = _Block.open, /
    ) -> T | StagedTransaction[Literal["read"]]:
        tx = StagedTransaction(self._open_step_transaction("read"), "read", self._step_registry)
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
        tx = StagedTransaction(self._open_step_transaction("write"), "write", self._step_registry)
        if isinstance(statement, _Block):
            return tx
        with tx:
            pending = tx.stage(statement)
        return pending.result()


class _Proxy(StepConnection):
    def __init__(self, native: ProxyConnection, registry: _ModelRegistry) -> None:
        self._native = native
        self._step_registry = registry

    def _open_step_transaction(self, kind: _Kind) -> Transaction:
        return self._native._step_transaction(kind)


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
