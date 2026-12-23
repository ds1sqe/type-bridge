"""Operators shared by loaded attributes and references to native plan values."""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

import math
import operator
import re
from collections.abc import Callable
from typing import TYPE_CHECKING, ClassVar, cast

from type_bridge_core import TypeBridgeError, _error, _StepCondition, _StepValue

if TYPE_CHECKING:
    from . import _step_results
    from .steps import Condition, SortKey, _Bound, _Context

_ARITHMETIC: dict[str, Callable[[float, float], object]] = {
    "add": operator.add,
    "sub": operator.sub,
    "mul": operator.mul,
    "div": lambda a, b: a / b,
    "mod": operator.mod,
    "pow": lambda a, b: a**b,
}
_COMPARE: dict[str, Callable[[float, float], bool]] = {
    "equal": operator.eq,
    "not_equal": operator.ne,
    "less": operator.lt,
    "less_or_equal": operator.le,
    "greater": operator.gt,
    "greater_or_equal": operator.ge,
    "contains": lambda a, b: str(b).casefold() in str(a).casefold(),
    "starts_with": lambda a, b: str(a).startswith(str(b)),
    "ends_with": lambda a, b: str(a).endswith(str(b)),
    "like": lambda a, b: re.search(str(b), str(a)) is not None,
}


def _symbolic(value: object) -> bool:
    return isinstance(value, _Scalar) and value._reference is not None


def _raw(value: object) -> object:
    return value.value if isinstance(value, _Scalar) else value


class _PlanDisplay:
    def __format__(self, spec: str) -> str:
        text = str(self)
        try:
            return format(text, spec)
        except ValueError:
            return text


class _Scalar(_PlanDisplay):
    _display: str | None = None

    def __format__(self, spec: str) -> str:
        if self._reference is None:
            return object.__format__(self, spec)
        return super().__format__(spec)

    def __repr__(self) -> str:
        if self._display is not None:
            return f"<plan field {self._display}>"
        if self._reference is not None:
            return f"<plan expression {self._domain}>"
        return object.__repr__(self)

    _domain: ClassVar[str]
    _anchors: tuple[_Bound, ...] = ()
    _reference: Callable[[_Context], _StepValue] | None = None
    _presence: Callable[[_Context, bool], _StepCondition] | None = None
    # The model and ownership a field reference reads (`_steps._field_of`'s
    # arguments); a literal compared with it and refused names that field, as
    # a written one does.
    _owns: tuple[str, str] | None = None

    @property
    def value(self) -> object:
        raise _error("step_field_has_no_value")

    def _equality_key(self) -> object:
        return self.value

    def _compare(self, op: str, other: object) -> Condition:
        domain = _steps._numeric_domain(other, self._domain)

        def evaluate() -> bool:
            if op in ("equal", "not_equal"):
                right = other._equality_key() if isinstance(other, _Scalar) else other
                equal = self._equality_key() == right
                return equal if op == "equal" else not equal
            if self._domain in {"date", "datetime", "datetime_tz", "duration"}:
                return _steps._compare_temporal(op, self, other)
            return _COMPARE[op](cast(float, _raw(self)), cast(float, _raw(other)))

        def right(b: _Context) -> _StepValue:
            # Checked as a value, not as the field's: no write constraint applies.
            try:
                return _steps._operand(b, domain, other)
            except TypeBridgeError as error:
                if self._owns is not None and not _symbolic(other):
                    _steps._name_the_field(error, _steps._field_of(*self._owns))
                raise

        return _steps.Condition(
            lambda b: _steps._operand(b, self._domain, self).compare(op, right(b)),
            None if _symbolic(self) or _symbolic(other) else evaluate,
        )

    def __eq__(self, other: object) -> Condition:  # pyright: ignore[reportIncompatibleMethodOverride]
        return self._compare("equal", other)

    def __ne__(self, other: object) -> Condition:  # pyright: ignore[reportIncompatibleMethodOverride]
        return self._compare("not_equal", other)

    def _has(self, present: bool) -> Condition:
        presence = self._presence
        if presence is None:
            return self._compare("equal" if present else "not_equal", self)
        return _steps.Condition(lambda b: presence(b, present))

    def present(self) -> Condition:
        return self._has(True)

    def absent(self) -> Condition:
        return self._has(False)

    def _call(self, name: str, result: str, *others: object) -> _Scalar:
        if not any(_symbolic(v) for v in (self, *others)):
            values = [_raw(v) for v in (self, *others)]
            return _steps._computed(result, _builtin(name, values))
        return _steps._expression(
            result,
            lambda b: _StepValue.call(
                name, [_steps._operand(b, self._domain, v) for v in (self, *others)]
            ),
            self,
            *others,
        )


def _builtin(name: str, values: list[object]) -> object:
    if name == "length":
        return len(cast(str, values[0]))
    numbers = cast(list[float], values)
    if name == "min":
        return min(numbers)
    if name == "max":
        return max(numbers)
    return {"abs": abs, "ceil": math.ceil, "floor": math.floor, "round": round}[name](numbers[0])


class _Sortable(_Scalar):
    def desc(self) -> SortKey:
        return _steps.SortKey(cast("_step_results._SortField", self))


class _Ordered(_Sortable):
    def __lt__(self, other: object) -> Condition:
        return self._compare("less", other)

    def __le__(self, other: object) -> Condition:
        return self._compare("less_or_equal", other)

    def __gt__(self, other: object) -> Condition:
        return self._compare("greater", other)

    def __ge__(self, other: object) -> Condition:
        return self._compare("greater_or_equal", other)


class _Numeric(_Ordered):
    def _arith(self, op: str, other: object, *, reflected: bool = False) -> _Scalar:
        domain = _steps._numeric_domain(other, self._domain)
        domains = (self._domain, domain)
        if op in ("div", "pow") or "double" in domains or (op == "mod" and "decimal" in domains):
            result = "double"
        else:
            result = "decimal" if "decimal" in domains else "integer"

        def resolve(b: _steps._Context) -> _StepValue:
            lhs, rhs = _steps._operand(b, self._domain, self), _steps._operand(b, domain, other)
            return _StepValue.arith(op, rhs, lhs) if reflected else _StepValue.arith(op, lhs, rhs)

        if self._reference is None and not _symbolic(other):
            left, right = self.value, _raw(other)
            if reflected:
                left, right = right, left
            if result == "double":
                left, right = float(cast(float, left)), float(cast(float, right))
            return _steps._computed(result, _ARITHMETIC[op](cast(float, left), cast(float, right)))
        return _steps._expression(result, resolve, self, other)

    def __add__(self, other: object) -> _Scalar:
        return self._arith("add", other)

    def __sub__(self, other: object) -> _Scalar:
        return self._arith("sub", other)

    def __mul__(self, other: object) -> _Scalar:
        return self._arith("mul", other)

    def __truediv__(self, other: object) -> _Scalar:
        return self._arith("div", other)

    def __mod__(self, other: object) -> _Scalar:
        return self._arith("mod", other)

    def __pow__(self, other: object) -> _Scalar:
        return self._arith("pow", other)

    def __radd__(self, other: object) -> _Scalar:
        return self._arith("add", other, reflected=True)

    def __rsub__(self, other: object) -> _Scalar:
        return self._arith("sub", other, reflected=True)

    def __rmul__(self, other: object) -> _Scalar:
        return self._arith("mul", other, reflected=True)

    def __rtruediv__(self, other: object) -> _Scalar:
        return self._arith("div", other, reflected=True)

    def __rmod__(self, other: object) -> _Scalar:
        return self._arith("mod", other, reflected=True)

    def __rpow__(self, other: object) -> _Scalar:
        return self._arith("pow", other, reflected=True)

    def abs(self) -> _Scalar:
        return self._call("abs", self._domain)

    __abs__ = abs

    def min(self, other: object) -> _Scalar:
        return self._call("min", self._domain, other)

    def max(self, other: object) -> _Scalar:
        return self._call("max", self._domain, other)


class _Fraction(_Numeric):  # pyright: ignore[reportUnusedClass]
    def ceil(self) -> _Scalar:
        return self._call("ceil", "integer")

    def floor(self) -> _Scalar:
        return self._call("floor", "integer")

    def round(self) -> _Scalar:
        return self._call("round", "integer")


class _Text(_Ordered):  # pyright: ignore[reportUnusedClass]
    def contains(self, other: object) -> Condition:
        return self._compare("contains", other)

    def starts_with(self, other: object) -> Condition:
        return self._compare("starts_with", other)

    def ends_with(self, other: object) -> Condition:
        return self._compare("ends_with", other)

    def like(self, other: object) -> Condition:
        return self._compare("like", other)

    def length(self) -> _Scalar:
        return self._call("length", "integer")


from . import steps as _steps  # noqa: E402
