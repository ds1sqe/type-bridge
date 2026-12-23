"""Result shapes and row operations shared by bindings and composed steps."""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

from collections.abc import Callable
from copy import copy
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from decimal import Decimal
from typing import Self, cast, overload

from type_bridge_core import (
    PyTransactionContext,
    Transaction,
    _error,
    _ModelRegistry,
    _Step,
    _step_plan,
    _StepProgram,
    _StepValue,
)

from . import steps as s
from ._explanation import ExecutionProgramExplanation
from ._step_values import _Scalar

type _Ordered = (
    s.mv.String
    | s.mv.Boolean
    | s.mv.Integer
    | s.mv.Double
    | s.mv.Decimal
    | s.mv.Date
    | s.mv.DateTime
    | s.mv.DateTimeTZ
)
type _SortField = _Ordered | s.mv.Expression[_Ordered, None] | s.Iid
type _Numeric = s.mv.Integer | s.mv.Double | s.mv.Decimal
type _Number = _Numeric | s.mv.Expression[_Numeric, None]
type _Window = Callable[[_Step], _Step]


@dataclass(frozen=True)
class SortKey:
    _field: _SortField


@dataclass(frozen=True)
class Reduction[T]:
    _name: str
    _field: _Scalar | None


def count(field: _Scalar | s.Iid | None = None) -> Reduction[int]:
    """Count every row or just the rows in which `field` has a value."""
    # An IID on a binding is typed as Iid and backed by _IidField.
    return Reduction("count", cast(_Scalar | None, field))


@overload
def sum_(field: s.mv.Integer | s.mv.Expression[s.mv.Integer, None]) -> Reduction[s.mv.Integer]: ...
@overload
def sum_(field: s.mv.Double | s.mv.Expression[s.mv.Double, None]) -> Reduction[s.mv.Double]: ...
@overload
def sum_(field: s.mv.Decimal | s.mv.Expression[s.mv.Decimal, None]) -> Reduction[s.mv.Decimal]: ...
def sum_(field: _Number) -> Reduction[object]:
    return Reduction("sum", field)


@overload
def min_(
    field: s.mv.Integer | s.mv.Expression[s.mv.Integer, None],
) -> Reduction[s.mv.Integer | None]: ...
@overload
def min_(
    field: s.mv.Double | s.mv.Expression[s.mv.Double, None],
) -> Reduction[s.mv.Double | None]: ...
@overload
def min_(
    field: s.mv.Decimal | s.mv.Expression[s.mv.Decimal, None],
) -> Reduction[s.mv.Decimal | None]: ...
def min_(field: _Number) -> Reduction[object]:
    return Reduction("min", field)


@overload
def max_(
    field: s.mv.Integer | s.mv.Expression[s.mv.Integer, None],
) -> Reduction[s.mv.Integer | None]: ...
@overload
def max_(
    field: s.mv.Double | s.mv.Expression[s.mv.Double, None],
) -> Reduction[s.mv.Double | None]: ...
@overload
def max_(
    field: s.mv.Decimal | s.mv.Expression[s.mv.Decimal, None],
) -> Reduction[s.mv.Decimal | None]: ...
def max_(field: _Number) -> Reduction[object]:
    return Reduction("max", field)


@overload
def mean(
    field: s.mv.Decimal | s.mv.Expression[s.mv.Decimal, None],
) -> Reduction[s.mv.Decimal | None]: ...
@overload
def mean(
    field: s.mv.Integer | s.mv.Double | s.mv.Expression[s.mv.Integer | s.mv.Double, None],
) -> Reduction[s.mv.Double | None]: ...
def mean(field: _Number) -> Reduction[object]:
    return Reduction("mean", field)


@overload
def median(
    field: s.mv.Decimal | s.mv.Expression[s.mv.Decimal, None],
) -> Reduction[s.mv.Decimal | None]: ...
@overload
def median(
    field: s.mv.Integer | s.mv.Double | s.mv.Expression[s.mv.Integer | s.mv.Double, None],
) -> Reduction[s.mv.Double | None]: ...
def median(field: _Number) -> Reduction[object]:
    return Reduction("median", field)


def std(field: _Number) -> Reduction[s.mv.Double | None]:
    return Reduction("std", field)


# None denotes a bare model, the domain "count" a reducer's count. A
# projection carries how many leading columns are group keys, then a slot
# for each column.
type _Slot = tuple[str, type[object] | None] | None
type _Layout = tuple[int, tuple[_Slot, ...]] | None


def _slot(field: object) -> tuple[str, type[object]]:
    if isinstance(field, s._IidField):
        return "iid", field._attribute_type
    if not isinstance(field, (s.mv.Attribute, s.mv.Expression)):
        raise _error("query_plan_step_value_unbound")
    cls = cast(s.mv.Attribute | s.mv.Expression[s.mv.Attribute, None], field)._attribute_type
    return field._domain, cls


_KEY_DOMAINS: dict[type[object], str] = {
    bool: "boolean",
    int: "integer",
    float: "double",
    Decimal: "decimal",
    str: "string",
    date: "date",
    timedelta: "duration",
}


def _group_slot(key: object) -> tuple[str, type[object] | None]:
    # A literal key answers in its native Python type. Named attributes
    # and calculated values still answer in the corresponding domain class.
    if isinstance(key, datetime):
        return ("datetime_tz" if key.utcoffset() is not None else "datetime"), None
    if isinstance(key, s.Iid):
        return "iid", s.Iid
    if domain := _KEY_DOMAINS.get(type(key)):
        return domain, None
    return _slot(key)


def _group_operand(context: s._Context, key: object) -> _StepValue:
    if isinstance(key, s._Query):
        return _StepValue.thing(key._in(context))
    if isinstance(key, _Scalar) and key._reference is not None:
        return key._reference(context)
    domain, _ = _group_slot(key)
    return s._literal(context._model.__tb_registry__, "string" if domain == "iid" else domain, key)


def _reduction_layout(
    keys: tuple[s._Key[object], ...], terms: tuple[Reduction[object], ...]
) -> _Layout:
    slots: list[_Slot] = [None if isinstance(key, s._Query) else _group_slot(key) for key in keys]
    for term in terms:
        if term._field is None or term._name == "count":
            slots.append(("count", int))
            continue
        domain = term._field._domain
        if term._name == "std" or (term._name in ("mean", "median") and domain != "decimal"):
            domain = "double"
        slots.append((domain, s._domain_class(domain)))
    return len(keys), tuple(slots)


class Plan[R]:
    """A native step and its typed result, ready to explain or fire."""

    _layout: _Layout = None

    def __init__(
        self,
        context: s._Context,
        step: _Step,
        prefix: tuple[_Step, ...] = (),
        layout: _Layout = None,
    ) -> None:
        self._layout = layout
        self._context = context
        self._step = step
        self._prefix = prefix

    def _scope(self) -> s._Context:
        return self._context

    def _program(
        self,
        expected: _ModelRegistry | None = None,
        transaction: Transaction | PyTransactionContext | None = None,
    ) -> _StepProgram:
        registry = self._scope()._model.__tb_registry__
        if expected is not None:
            s._package(expected, registry)
        step = _step_plan([*self._prefix, self._step]) if self._prefix else self._step
        return _StepProgram(step, registry, transaction)

    def explain(self) -> ExecutionProgramExplanation:
        """Build the core's JSON explanation against the installed schema, without I/O."""
        return ExecutionProgramExplanation.from_json(self._program().explain_json())

    def plan_bytes(self) -> list[bytes]:
        """The canonical bytes of each plan this statement runs, in execution order, without I/O.

        They are canonical JSON, the same in every SDK for the same statement
        and caller values; a capture build records these bytes for each plan
        it dispatches.
        """
        return self._program().plan_bytes()


class ReadPlan[R](Plan[R]):
    """A statement accepted by a read transaction."""


class WriteMany[M](Plan[list[M]]):
    """The models an `insert` or `put` of a list writes."""

    def count(self) -> Plan[int]:
        """The number of rows written instead: each statement ends in
        `reduce $n = count;`, and their counts add up."""
        return Plan(self._scope(), self._step.count(), self._prefix)


def _scalar(context: s._Context, field: object) -> _StepValue:
    if not isinstance(field, _Scalar) or field._reference is None:
        raise _error("query_plan_step_value_unbound")
    return field._reference(context)


def _size(rows: int) -> int:
    if type(rows) is not int or not 0 <= rows < 1 << 64:
        raise _error("step_window_range")
    return rows


class _Windowed[R](Plan[R]):
    def _window(self, apply: _Window) -> Self:
        result = copy(self)
        result._step = apply(self._step)
        return result

    def limit(self, rows: int) -> Self:
        limit = _size(rows)
        return self._window(lambda step: step.limit(limit))

    def distinct(self) -> Self:
        """Keep one row for each combination of handles currently in scope."""
        return self._window(lambda step: step.distinct())

    def offset(self, rows: int) -> Self:
        offset = _size(rows)
        return self._window(lambda step: step.offset(offset))

    def sort(self, *keys: _SortField | SortKey) -> Self:
        """Order rows by scalar fields on this binding or a joined binding."""
        terms: list[tuple[_StepValue, str]] = []
        for key in keys:
            field, direction = (
                (key._field, "descending") if isinstance(key, SortKey) else (key, "ascending")
            )
            if not isinstance(field, _Scalar):  # pyright: ignore[reportUnnecessaryIsInstance]
                raise TypeError("a sort term must be an orderable scalar or its direction")
            terms.append((_scalar(self._scope(), field), direction))
        return self._window(lambda step: step.sort(terms))


class _RowOps[M, R](_Windowed[R]):
    def _reduce(
        self, keys: tuple[s._Key[object], ...], terms: tuple[Reduction[object], ...]
    ) -> _Step:
        if not all(isinstance(term, Reduction) for term in terms):  # pyright: ignore[reportUnnecessaryIsInstance]
            raise TypeError("a reduction term must be a step reducer")
        context = self._scope()
        # A binding key groups by the thing, TypeQL's `groupby $p`.
        return self._step.reduce(
            [_group_operand(context, key) for key in keys],
            [
                (term._name, _scalar(context, term._field) if term._field is not None else None)
                for term in terms
            ],
        )

    def first(self) -> Plan[M | None]:
        return Plan(self._scope(), self._step.first(), self._prefix, self._layout)

    def one(self) -> Plan[M]:
        return Plan(self._scope(), self._step.one(), self._prefix, self._layout)

    def count(self) -> Plan[int]:
        return Plan(self._scope(), self._step.count(), self._prefix)

    @overload
    def reduce[A](self, a: Reduction[A], /) -> Plan[tuple[A]]: ...
    @overload
    def reduce[A, B](self, a: Reduction[A], b: Reduction[B], /) -> Plan[tuple[A, B]]: ...
    @overload
    def reduce[A, B, C](
        self, a: Reduction[A], b: Reduction[B], c: Reduction[C], /
    ) -> Plan[tuple[A, B, C]]: ...
    @overload
    def reduce(
        self,
        a: Reduction[object],
        b: Reduction[object],
        c: Reduction[object],
        d: Reduction[object],
        /,
        *rest: Reduction[object],
    ) -> Plan[tuple[object, ...]]: ...
    def reduce(self, *terms: Reduction[object]) -> Plan[object]:
        return Plan(
            self._scope(), self._reduce((), terms), self._prefix, _reduction_layout((), terms)
        )

    @overload
    def group_by[A: s._KeyValue](self, a: s._Key[A], /) -> Group[A]: ...
    @overload
    def group_by[A: s._KeyValue, B: s._KeyValue](
        self, a: s._Key[A], b: s._Key[B], /
    ) -> Group[tuple[A, B]]: ...
    @overload
    def group_by[A: s._KeyValue, B: s._KeyValue, C: s._KeyValue](
        self, a: s._Key[A], b: s._Key[B], c: s._Key[C], /
    ) -> Group[tuple[A, B, C]]: ...
    @overload
    def group_by(
        self,
        a: s._Key[s._KeyValue],
        b: s._Key[s._KeyValue],
        c: s._Key[s._KeyValue],
        d: s._Key[s._KeyValue],
        /,
        *rest: s._Key[s._KeyValue],
    ) -> Group[tuple[object, ...]]: ...
    def group_by(self, first: s._Key[object], /, *keys: s._Key[object]) -> object:
        return Group[object](self, (first, *keys))


class _ReadOps[M, R](_RowOps[M, R], ReadPlan[R]):
    def first(self) -> ReadPlan[M | None]:
        return ReadPlan(self._scope(), self._step.first(), self._prefix, self._layout)

    def one(self) -> ReadPlan[M]:
        return ReadPlan(self._scope(), self._step.one(), self._prefix, self._layout)

    def count(self) -> ReadPlan[int]:
        return ReadPlan(self._scope(), self._step.count(), self._prefix)

    def exists(self) -> ReadPlan[bool]:
        return ReadPlan(self._scope(), self._step.exists(), self._prefix)

    @overload
    def reduce[A](self, a: Reduction[A], /) -> ReadPlan[tuple[A]]: ...
    @overload
    def reduce[A, B](self, a: Reduction[A], b: Reduction[B], /) -> ReadPlan[tuple[A, B]]: ...
    @overload
    def reduce[A, B, C](
        self, a: Reduction[A], b: Reduction[B], c: Reduction[C], /
    ) -> ReadPlan[tuple[A, B, C]]: ...
    @overload
    def reduce(
        self,
        a: Reduction[object],
        b: Reduction[object],
        c: Reduction[object],
        d: Reduction[object],
        /,
        *rest: Reduction[object],
    ) -> ReadPlan[tuple[object, ...]]: ...
    def reduce(self, *terms: Reduction[object]) -> ReadPlan[object]:
        return ReadPlan(
            self._scope(), self._reduce((), terms), self._prefix, _reduction_layout((), terms)
        )

    @overload
    def group_by[A: s._KeyValue](self, a: s._Key[A], /) -> ReadGroup[A]: ...
    @overload
    def group_by[A: s._KeyValue, B: s._KeyValue](
        self, a: s._Key[A], b: s._Key[B], /
    ) -> ReadGroup[tuple[A, B]]: ...
    @overload
    def group_by[A: s._KeyValue, B: s._KeyValue, C: s._KeyValue](
        self, a: s._Key[A], b: s._Key[B], c: s._Key[C], /
    ) -> ReadGroup[tuple[A, B, C]]: ...
    @overload
    def group_by(
        self,
        a: s._Key[s._KeyValue],
        b: s._Key[s._KeyValue],
        c: s._Key[s._KeyValue],
        d: s._Key[s._KeyValue],
        /,
        *rest: s._Key[s._KeyValue],
    ) -> ReadGroup[tuple[object, ...]]: ...
    def group_by(self, first: s._Key[object], /, *keys: s._Key[object]) -> object:
        return ReadGroup[object](self, (first, *keys))


class Rows[M](_RowOps[M, list[M]]):
    """Rows of a plan that may write."""


class ReadRows[M](_ReadOps[M, list[M]], Rows[M]):
    """Rows of a read-only plan."""


class Group[K]:
    def __init__(self, source: _RowOps[object, object], keys: tuple[s._Key[object], ...]) -> None:
        self._source = source
        self._keys = keys

    @overload
    def reduce[A](self, a: Reduction[A], /) -> Plan[list[tuple[K, tuple[A]]]]: ...
    @overload
    def reduce[A, B](
        self, a: Reduction[A], b: Reduction[B], /
    ) -> Plan[list[tuple[K, tuple[A, B]]]]: ...
    @overload
    def reduce[A, B, C](
        self, a: Reduction[A], b: Reduction[B], c: Reduction[C], /
    ) -> Plan[list[tuple[K, tuple[A, B, C]]]]: ...
    @overload
    def reduce(
        self,
        a: Reduction[object],
        b: Reduction[object],
        c: Reduction[object],
        d: Reduction[object],
        /,
        *rest: Reduction[object],
    ) -> Plan[list[tuple[K, tuple[object, ...]]]]: ...
    def reduce(self, *terms: Reduction[object]) -> Plan[object]:
        return Plan(
            self._source._scope(),
            self._source._reduce(self._keys, terms),
            self._source._prefix,
            _reduction_layout(self._keys, terms),
        )


class ReadGroup[K](Group[K]):
    @overload
    def reduce[A](self, a: Reduction[A], /) -> ReadPlan[list[tuple[K, tuple[A]]]]: ...
    @overload
    def reduce[A, B](
        self, a: Reduction[A], b: Reduction[B], /
    ) -> ReadPlan[list[tuple[K, tuple[A, B]]]]: ...
    @overload
    def reduce[A, B, C](
        self, a: Reduction[A], b: Reduction[B], c: Reduction[C], /
    ) -> ReadPlan[list[tuple[K, tuple[A, B, C]]]]: ...
    @overload
    def reduce(
        self,
        a: Reduction[object],
        b: Reduction[object],
        c: Reduction[object],
        d: Reduction[object],
        /,
        *rest: Reduction[object],
    ) -> ReadPlan[list[tuple[K, tuple[object, ...]]]]: ...
    def reduce(self, *terms: Reduction[object]) -> ReadPlan[object]:
        return ReadPlan(
            self._source._scope(),
            self._source._reduce(self._keys, terms),
            self._source._prefix,
            _reduction_layout(self._keys, terms),
        )
