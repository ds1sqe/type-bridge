"""Schema-typed operands for the native step recorder."""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

from collections.abc import Callable
from datetime import date, datetime, timedelta
from decimal import Decimal
from typing import Never, Self, cast

from type_bridge_core import Iid, _error, _ModelRegistry, _StepCondition, _StepThing, _StepValue

from . import model_values as mv
from .model_values import Model


def _package(expected: _ModelRegistry, actual: _ModelRegistry) -> None:
    if actual is not expected:
        raise _error("generated_token_package_mismatch")


type _Context = Binding[object, object]


class Condition[S]:
    def __init__(self, resolve: Callable[[_Context], _StepCondition]) -> None:
        self._resolve = resolve

    def __and__(self, other: Condition[object]) -> Condition[object]:
        return Condition(lambda b: _StepCondition.all_([self._resolve(b), other._resolve(b)]))

    def __or__(self, other: Condition[object]) -> Condition[object]:
        return Condition(lambda b: _StepCondition.any_([self._resolve(b), other._resolve(b)]))

    def __invert__(self) -> Condition[object]:
        return Condition(lambda b: self._resolve(b).not_())

    def __bool__(self) -> Never:
        raise _error("condition_used_as_bool")


class _Unavailable:  # pyright: ignore[reportUnusedClass]
    """Mask an inherited entry when a subtype no longer has its schema facet."""

    def __init__(self, name: str) -> None:
        self.name = name

    def __get__(self, obj: object, owner: type[object]) -> Never:
        raise AttributeError(self.name)


class Many:
    """Cardinality of a scan."""


class ByKey:
    """Cardinality of a unique key lookup."""


class Binding[M, R]:
    """A model variable. Refinements retain the core variable's identity."""

    def __init__(self, model: type[Model], thing: _StepThing) -> None:
        self._model = model
        self._thing = thing

    def where(self, *conditions: Condition[object]) -> Self:
        thing = self._thing
        for condition in conditions:
            thing = thing.and_(condition._resolve(self))
        return type(self)(self._model, thing)

    def is_(self, model: type[Model]) -> Condition[object]:
        _package(self._model.__tb_registry__, model.__tb_registry__)
        return Condition(lambda b: self._in(b).is_(model.__type_id__, False))

    def _in(self, context: _Context) -> _StepThing:
        _package(self._model.__tb_registry__, context._model.__tb_registry__)
        return self._thing

    @property
    def iid(self) -> IidExpr[object]:
        return IidExpr("string", lambda b: self._in(b).iid())

    def __getattr__(self, name: str) -> Member:
        if name not in self._model.__tb_step_members__:
            raise AttributeError(name)
        return _member(self._model, name, self)


def _scan_root[B: _Context](binding: type[B], model: type[Model], *, subtypes: bool = False) -> B:  # pyright: ignore[reportUnusedFunction]
    """Both class scan entry points use this default."""
    scan = _StepThing.subtypes if subtypes else _StepThing.exact
    return binding(model, scan(model.__type_id__))


def _lookup[B: _Context](  # pyright: ignore[reportUnusedFunction]
    binding: type[B], model: type[Model], key: str, attribute: type[object], value: object
) -> B:
    if isinstance(value, mv.Attribute):
        _package(model.__tb_registry__, value.__tb_registry__)
        value = cast(mv.Attribute[object], value)
        if not isinstance(value, attribute):
            raise _error("field_value_attribute_mismatch")
    _, domain, label = model.__tb_step_members__[key]
    return binding(
        model,
        _StepThing.get(model.__type_id__, label, _literal(model.__tb_registry__, domain, value)),
    )


def _literal(registry: _ModelRegistry, domain: str, value: object) -> _StepValue:
    if isinstance(value, mv.Attribute):
        _package(registry, value.__tb_registry__)
        value = value.canonical or value.runtime_attribute_value()
    if isinstance(value, datetime) and domain == "datetime-tz":
        value = registry.zoned_literal_text(value)
    elif isinstance(value, date):
        value = value.isoformat()
    if domain == "double" and type(value) is int:
        try:
            converted = float(value)
        except OverflowError:
            pass
        else:
            if converted == value:
                value = converted
    return _StepValue.literal(domain, value)


def _operand(b: _Context, domain: str, value: object) -> _StepValue:
    if isinstance(value, Expr):
        return value._resolve(b)
    return _literal(b._model.__tb_registry__, domain, value)


def _numeric_domain(value: object, default: str) -> str:
    if isinstance(value, Expr):
        return value._domain
    if isinstance(value, (mv.Integer, int)) and not isinstance(value, bool):
        return "integer"
    if isinstance(value, (mv.Double, float)):
        return "double"
    if isinstance(value, (mv.Decimal, Decimal)):
        return "decimal"
    return default


class Expr[S]:
    def __init__(self, domain: str, resolve: Callable[[_Context], _StepValue]) -> None:
        self._domain = domain
        self._resolve = resolve

    def _compare(self, op: str, other: object) -> Condition[object]:
        domain = self._domain
        if domain in ("integer", "double", "decimal"):
            domain = _numeric_domain(other, domain)
        return Condition(lambda b: self._resolve(b).compare(op, _operand(b, domain, other)))

    def __eq__(self, other: object) -> Condition[object]:  # pyright: ignore[reportIncompatibleMethodOverride]
        return self._compare("equal", other)

    def __ne__(self, other: object) -> Condition[object]:  # pyright: ignore[reportIncompatibleMethodOverride]
        return self._compare("not_equal", other)

    def _call(self, name: str, result: str, *others: object) -> Expr[object]:
        return _EXPRS[result](
            result,
            lambda b: _StepValue.call(
                name, [self._resolve(b), *(_operand(b, self._domain, v) for v in others)]
            ),
        )


class OrderedExpr[S](Expr[S]):
    def __lt__(self, other: object) -> Condition[object]:
        return self._compare("less", other)

    def __le__(self, other: object) -> Condition[object]:
        return self._compare("less_or_equal", other)

    def __gt__(self, other: object) -> Condition[object]:
        return self._compare("greater", other)

    def __ge__(self, other: object) -> Condition[object]:
        return self._compare("greater_or_equal", other)


class NumericExpr[S](OrderedExpr[S]):
    def _arith(self, op: str, other: object, *, reflected: bool = False) -> Expr[object]:
        domain = _numeric_domain(other, self._domain)
        domains = (self._domain, domain)
        if op in ("div", "pow") or "double" in domains or (op == "mod" and "decimal" in domains):
            result = "double"
        else:
            result = "decimal" if "decimal" in domains else "integer"

        def resolve(b: _Context) -> _StepValue:
            lhs, rhs = self._resolve(b), _operand(b, domain, other)
            return _StepValue.arith(op, rhs, lhs) if reflected else _StepValue.arith(op, lhs, rhs)

        return _EXPRS[result](result, resolve)

    def __add__(self, other: object) -> Expr[object]:
        return self._arith("add", other)

    def __sub__(self, other: object) -> Expr[object]:
        return self._arith("sub", other)

    def __mul__(self, other: object) -> Expr[object]:
        return self._arith("mul", other)

    def __truediv__(self, other: object) -> Expr[object]:
        return self._arith("div", other)

    def __mod__(self, other: object) -> Expr[object]:
        return self._arith("mod", other)

    def __pow__(self, other: object) -> Expr[object]:
        return self._arith("pow", other)

    def __radd__(self, other: object) -> Expr[object]:
        return self._arith("add", other, reflected=True)

    def __rsub__(self, other: object) -> Expr[object]:
        return self._arith("sub", other, reflected=True)

    def __rmul__(self, other: object) -> Expr[object]:
        return self._arith("mul", other, reflected=True)

    def __rtruediv__(self, other: object) -> Expr[object]:
        return self._arith("div", other, reflected=True)

    def __rmod__(self, other: object) -> Expr[object]:
        return self._arith("mod", other, reflected=True)

    def __rpow__(self, other: object) -> Expr[object]:
        return self._arith("pow", other, reflected=True)

    def abs(self) -> Expr[object]:
        return self._call("abs", self._domain)

    __abs__ = abs

    def min(self, other: object) -> Expr[object]:
        return self._call("min", self._domain, other)

    def max(self, other: object) -> Expr[object]:
        return self._call("max", self._domain, other)


class FractionExpr[S](NumericExpr[S]):
    def ceil(self) -> Expr[object]:
        return self._call("ceil", "integer")

    def floor(self) -> Expr[object]:
        return self._call("floor", "integer")

    def round(self) -> Expr[object]:
        return self._call("round", "integer")


class StringExpr[S](Expr[S]):
    def contains(self, other: object) -> Condition[object]:
        return self._compare("contains", other)

    def starts_with(self, other: object) -> Condition[object]:
        return self._compare("starts_with", other)

    def ends_with(self, other: object) -> Condition[object]:
        return self._compare("ends_with", other)

    def like(self, other: object) -> Condition[object]:
        return self._compare("like", other)

    def length(self) -> Expr[object]:
        return self._call("length", "integer")


class IidExpr[S](Expr[S]): ...


class BooleanExpr[S](Expr[S]): ...


class IntegerExpr[S](NumericExpr[S]): ...


class DecimalExpr[S](FractionExpr[S]): ...


class DoubleExpr[S](FractionExpr[S]): ...


class DurationExpr[S](Expr[S]): ...


class DateExpr[S](OrderedExpr[S]): ...


class DateTimeExpr[S](OrderedExpr[S]): ...


class DateTimeTZExpr[S](OrderedExpr[S]): ...


class IidDescriptor:
    def __get__(self, obj: Model | None, owner: type[Model]) -> Iid | None | IidExpr[object]:
        if obj is not None:
            return obj._iid
        return IidExpr("string", lambda b: _receiver(owner, b, None).iid())


def _receiver(owner: type[Model], context: _Context, bound: _Context | None) -> _StepThing:
    _package(context._model.__tb_registry__, owner.__tb_registry__)
    if bound is not None:
        return bound._in(context)
    if not issubclass(context._model, owner):
        raise _error("step_class_field_owner_mismatch")
    return context._thing


class Member:
    def __init__(self, owner: type[Model], name: str, label: str, bound: _Context | None) -> None:
        self._owner = owner
        self._name = name
        self._label = label
        self._bound = bound

    @property
    def owner(self) -> type[Model]:
        return self._owner

    @property
    def name(self) -> str:
        return self._name

    def _receiver(self, b: _Context) -> _StepThing:
        return _receiver(self.owner, b, self._bound)


class RoleExpr[S, P](Member):
    def __eq__(self, player: _Context) -> Condition[object]:  # pyright: ignore[reportIncompatibleMethodOverride]
        return Condition(lambda b: self._receiver(b).links(self._label, player._in(b)))


class Field[S, A](Expr[S], Member):
    def __init__(
        self, owner: type[Model], name: str, domain: str, label: str, bound: _Context | None
    ) -> None:
        Member.__init__(self, owner, name, label, bound)
        super().__init__(domain, lambda b: self._receiver(b).field(label))

    def present(self) -> Condition[object]:
        return Condition(lambda b: self._receiver(b).has(self._label))

    def absent(self) -> Condition[object]:
        return Condition(lambda b: self._receiver(b).lacks(self._label))


class StringField[S, A](Field[S, A], StringExpr[S]): ...


class BooleanField[S, A](Field[S, A], BooleanExpr[S]): ...


class IntegerField[S, A](Field[S, A], IntegerExpr[S]): ...


class DecimalField[S, A](Field[S, A], DecimalExpr[S]): ...


class DoubleField[S, A](Field[S, A], DoubleExpr[S]): ...


class DurationField[S, A](Field[S, A], DurationExpr[S]): ...


class DateField[S, A](Field[S, A], DateExpr[S]): ...


class DateTimeField[S, A](Field[S, A], DateTimeExpr[S]): ...


class DateTimeTZField[S, A](Field[S, A], DateTimeTZExpr[S]): ...


_EXPRS: dict[str, type[Expr[object]]] = {
    "string": StringExpr,
    "boolean": BooleanExpr,
    "integer": IntegerExpr,
    "decimal": DecimalExpr,
    "double": DoubleExpr,
    "duration": DurationExpr,
    "date": DateExpr,
    "datetime": DateTimeExpr,
    "datetime-tz": DateTimeTZExpr,
}
_FIELDS: dict[str, type[Field[object, object]]] = {
    "string": StringField,
    "boolean": BooleanField,
    "integer": IntegerField,
    "decimal": DecimalField,
    "double": DoubleField,
    "duration": DurationField,
    "date": DateField,
    "datetime": DateTimeField,
    "datetime-tz": DateTimeTZField,
}


def _member(owner: type[object], name: str, bound: _Context | None = None) -> Member:
    if not issubclass(owner, mv.Model):
        raise _error("invalid_model_identity")
    projected, domain, label = owner.__tb_step_members__[name]
    if domain == "role":
        return RoleExpr[object, object](owner, projected, label, bound)
    return _FIELDS[domain](owner, projected, domain, label, bound)


def reachable(
    source: _Context,
    target: _Context,
    relation: type[Model],
    from_role: RoleExpr[object, object],
    to_role: RoleExpr[object, object],
    *,
    minimum: int,
    maximum: int,
) -> Condition[object]:
    if from_role.owner is not relation or to_role.owner is not relation:
        raise _error("reachable_role_owner_mismatch")
    if not (0 <= minimum <= maximum <= 255):
        raise _error("query_plan_reachable_depth")

    def resolve(b: _Context) -> _StepCondition:
        _package(b._model.__tb_registry__, relation.__tb_registry__)
        return _StepCondition.reachable(
            source._in(b),
            target._in(b),
            relation.__type_id__,
            from_role._label,
            to_role._label,
            minimum,
            maximum,
        )

    return Condition(resolve)


def _function[E: Expr[object]](  # pyright: ignore[reportUnusedFunction]
    registry: _ModelRegistry,
    name: str,
    result: type[E],
    domain: str,
    args: tuple[tuple[str, object], ...],
) -> E:
    def resolve(b: _Context) -> _StepValue:
        _package(b._model.__tb_registry__, registry)
        return _StepValue.function(
            name, [_operand(b, arg_domain, value) for arg_domain, value in args]
        )

    return result(domain, resolve)


type StringOperand[S] = str | StringExpr[S] | mv.String
type BooleanOperand[S] = bool | BooleanExpr[S] | mv.Boolean
type IntegerOperand[S] = int | IntegerExpr[S] | mv.Integer
type DecimalOperand[S] = Decimal | DecimalExpr[S] | mv.Decimal
type DoubleOperand[S] = float | DoubleExpr[S] | mv.Double
type DurationOperand[S] = timedelta | str | DurationExpr[S] | mv.Duration
type DateOperand[S] = date | str | DateExpr[S] | mv.Date
type DateTimeOperand[S] = datetime | str | DateTimeExpr[S] | mv.DateTime
type DateTimeTZOperand[S] = datetime | str | DateTimeTZExpr[S] | mv.DateTimeTZ
type IidOperand[S] = Iid | IidExpr[S]
type NumericOperand[S] = IntegerOperand[S] | DecimalOperand[S] | DoubleOperand[S]
