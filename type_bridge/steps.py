"""Schema-typed operands for the native step recorder.

Generated model scans and key lookups include descendants. Concrete models
also provide `exact()` to restrict a scan to the named type.
"""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

from collections.abc import Callable
from datetime import date, datetime, timedelta
from decimal import Decimal
from typing import ClassVar, Generic, Never, Self, TypeVar, cast, overload

from type_bridge_core import (
    Iid,
    _error,
    _ModelRegistry,
    _Step,
    _step_insert,
    _step_put,
    _StepCondition,
    _StepThing,
    _StepValue,
)

__all__ = ["Condition", "Inserted", "Plan", "ReadPlan", "WriteRows", "reachable"]


def _package(expected: _ModelRegistry, actual: _ModelRegistry) -> None:
    if actual is not expected:
        raise _error("generated_token_package_mismatch")


type _Bound = _Query[mv.Model, object]
type _Context = _Bound | _CreateScope


class Condition:
    def __init__(
        self,
        resolve: Callable[[_Context], _StepCondition],
        evaluate: Callable[[], bool] | None = None,
    ) -> None:
        self._resolve = resolve
        self._evaluate = evaluate

    def __and__(self, other: Condition) -> Condition:
        return Condition(
            lambda b: _StepCondition.all_([self._resolve(b), other._resolve(b)]),
            (lambda: bool(self) and bool(other)) if self._evaluate and other._evaluate else None,
        )

    def __or__(self, other: Condition) -> Condition:
        return Condition(
            lambda b: _StepCondition.any_([self._resolve(b), other._resolve(b)]),
            (lambda: bool(self) or bool(other)) if self._evaluate and other._evaluate else None,
        )

    def __invert__(self) -> Condition:
        return Condition(
            lambda b: self._resolve(b).not_(), (lambda: not bool(self)) if self._evaluate else None
        )

    def __bool__(self) -> bool:
        if self._evaluate is not None:
            return self._evaluate()
        raise _error("condition_used_as_bool")


class _Unavailable:  # pyright: ignore[reportUnusedClass]
    """Mask an inherited entry when a subtype no longer has its schema facet."""

    def __init__(self, name: str) -> None:
        self.name = name

    def __get__(self, obj: object, owner: type[object]) -> Never:
        raise AttributeError(self.name)


class Plan[R]:
    """A statement with a statically known result."""


class ReadPlan[R](Plan[R]):
    """A statement accepted by a read transaction."""


_M = TypeVar("_M", bound="mv.Model", covariant=True)
_R = TypeVar("_R", covariant=True)


class _Query(ReadPlan[_R], Generic[_M, _R]):  # noqa: UP046 - both parameters are covariant
    _model: type[_M]
    _thing: _StepThing
    _many: bool
    __tb_query__: ClassVar[bool] = True

    @classmethod
    def _bind(cls, model: type[mv.Model], thing: _StepThing, *, many: bool) -> Self:
        query = object.__new__(cls)
        object.__setattr__(query, "_model", model)
        object.__setattr__(query, "_thing", thing)
        object.__setattr__(query, "_many", many)
        return query

    def _where(self, *conditions: Condition) -> Self:
        thing = self._thing
        for condition in conditions:
            thing = thing.and_(condition._resolve(self))
        return self._bind(self._model, thing, many=self._many)

    def delete(self) -> WriteRows[_M]:
        return WriteRows(self._model, self._thing, self._thing.delete())

    def _set(self, values: dict[str, object]) -> WriteRows[_M]:
        if not values:
            raise _error("query_plan_write_empty")
        fields: list[tuple[str, _StepValue]] = []
        for name, value in values.items():
            attr, owns = _ownership(self._model, name)
            info = self._model.model_fields[name]
            if mv.Key in info.metadata:
                raise _error("query_plan_key_update")
            if any(isinstance(marker, mv.Card) for marker in info.metadata):
                raise _error("query_plan_update_cardinality")
            fields.append((owns, _write_operand(self, name, attr, owns, value)))
        return WriteRows(self._model, self._thing, self._thing.set(fields))

    def _edge(self, players: dict[str, object], *, unlink: bool) -> WriteRows[_M]:
        if len(players) != 1:
            raise _error("step_link_requires_one_role")
        ((name, player),) = players.items()
        member = self._model.__tb_step_members__.get(name)
        if member is None or member[1] != "role":
            raise _error("unknown_role")
        step = self._thing.step().link(self._thing, member[2], _player(self, player), unlink)
        return WriteRows(self._model, self._thing, step)

    @property
    def is_(self) -> Callable[[type[_M]], Condition]:
        return self._is_type

    def _is_type(self, model: type[mv.Model]) -> Condition:
        _package(self._model.__tb_registry__, model.__tb_registry__)
        return Condition(lambda b: self._in(b).is_(model.__type_id__, False))

    def _in(self, context: _Context) -> _StepThing:
        _package(self._model.__tb_registry__, context._model.__tb_registry__)
        if isinstance(context, _CreateScope):
            context.rows = True
        return self._thing


class _Write[M: mv.Model, R](Plan[R]):
    def __init__(self, model: type[M], thing: _StepThing, step: _Step) -> None:
        self._model = model
        self._thing = thing
        self._step = step


class WriteRows[M: mv.Model](_Write[M, list[M]]):
    """One result model per written match."""


class Inserted[M: mv.Model](_Write[M, M]):
    """One model created entirely from raw Python values."""


class _CreateScope:
    """A create has package authority but no implicit input row."""

    def __init__(self, model: type[mv.Model]) -> None:
        self._model = model
        self.rows = False


def _ownership(model: type[mv.Model], name: str) -> tuple[type[object], str]:
    field = model.__tb_write_fields__.get(name)
    if field is None:
        raise _error("unknown_field")
    return field


def _write_operand(
    b: _Context, name: str, attr: type[object], owns: str, value: object
) -> _StepValue:
    if isinstance(value, _Scalar):
        if isinstance(b, _CreateScope):
            b.rows = True
        if value._reference is not None:
            return value._reference(b)
        if value._domain != cast(type[mv.Attribute], attr)._domain:
            raise _error("field_value_attribute_mismatch")
    return _literal(b._model.__tb_registry__, b._model.__tb_step_members__[name][1], value, owns)


def _player(b: _Context, value: object) -> _StepThing:
    if not isinstance(value, _Query):
        raise _error("incompatible_role_player")
    return cast(_Bound, value)._in(b)


def _create[M: mv.Model](  # pyright: ignore[reportUnusedFunction]
    model: type[M], values: dict[str, object], *, put: bool
) -> Inserted[M] | WriteRows[M]:
    scope = _CreateScope(model)
    fields: list[tuple[str, _StepValue]] = []
    players: list[tuple[str, _StepThing]] = []
    for name, info in model.model_fields.items():
        raw, domain, label = model.__tb_step_members__[name]
        if name not in values:
            if info.is_required():
                model.__tb_registry__.validate_member_cardinality(model, raw, 0)
            continue
        value = values[name]
        card = next((m for m in info.metadata if isinstance(m, mv.Card)), None)
        if card is None:
            items = [value]
        else:
            if not isinstance(value, list):
                raise _error("step_collection_requires_list")
            items = cast(list[object], value)
            model.__tb_registry__.validate_member_cardinality(model, raw, len(items))
        if domain == "role":
            players.extend((label, _player(scope, player)) for player in items)
        else:
            attr, owns = _ownership(model, name)
            for item in items:
                fields.append((owns, _write_operand(scope, name, attr, owns, item)))
    if values.keys() - model.model_fields.keys():
        raise _error("unknown_field")
    create = _step_put if put else _step_insert
    step, thing = create(model.__type_id__, fields, players, rows=scope.rows)
    return WriteRows(model, thing, step) if scope.rows else Inserted(model, thing, step)


def _scan_root[B: _Bound](  # pyright: ignore[reportUnusedFunction]
    binding: type[B],
    model: type[mv.Model],
    *,
    exact: bool = False,
    key: tuple[str, _StepValue] | None = None,
) -> B:
    """A model root includes descendants unless the caller requests exact()."""
    if key is not None:
        thing = _StepThing.get(model.__type_id__, *key, subtypes=not exact)
    else:
        scan = _StepThing.exact if exact else _StepThing.subtypes
        thing = scan(model.__type_id__)
    return binding._bind(model, thing, many=key is None)


def _lookup[B: _Bound](  # pyright: ignore[reportUnusedFunction]
    binding: type[B], model: type[mv.Model], key: str, attribute: type[object], value: object
) -> B:
    if isinstance(value, mv.Attribute):
        _package(model.__tb_registry__, value.__tb_registry__)
        if not isinstance(value, attribute):
            raise _error("field_value_attribute_mismatch")
    _, domain, label = model.__tb_step_members__[key]
    return _scan_root(binding, model, key=(label, _literal(model.__tb_registry__, domain, value)))


def _literal(
    registry: _ModelRegistry, domain: str, value: object, owns: str | None = None
) -> _StepValue:
    if isinstance(value, mv.Attribute):
        if hasattr(value, "__tb_registry__"):
            _package(registry, value.__tb_registry__)
        value = value.canonical or value.runtime_attribute_value()
    domain = domain.replace("_", "-")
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
    if owns is not None:
        return registry.field_literal(owns, domain, value)
    return _StepValue.literal(domain, value)


def _compare_temporal(op: str, left: object, right: object) -> bool:  # pyright: ignore[reportUnusedFunction]
    if not isinstance(left, mv.Attribute):
        return False
    domain = left._domain.replace("_", "-")
    if isinstance(right, mv.Attribute):
        right = right.canonical
    if isinstance(right, datetime) and domain == "datetime-tz":
        right = left.__tb_registry__.zoned_literal_text(right)
    elif isinstance(right, date):
        right = right.isoformat()
    elif not isinstance(right, (str, timedelta)):
        return op == "not_equal"
    return _StepValue.compare_temporal(domain, left.canonical, op, right)


def _operand(b: _Context, domain: str, value: object) -> _StepValue:
    if isinstance(value, _Scalar) and value._reference is not None:
        return value._reference(b)
    return _literal(b._model.__tb_registry__, domain, value)


def _numeric_domain(value: object, default: str) -> str:  # pyright: ignore[reportUnusedFunction]
    if default not in ("decimal", "double", "integer"):
        return default
    if isinstance(value, _Scalar):
        return value._domain.replace("_", "-")
    if isinstance(value, int) and not isinstance(value, bool):
        return "integer"
    if isinstance(value, float):
        return "double"
    if isinstance(value, Decimal):
        return "decimal"
    return default


def _receiver(owner: type[object], context: _Context, bound: _Bound | None) -> _StepThing:
    if not issubclass(owner, mv.Model):
        raise _error("invalid_model_identity")
    _package(context._model.__tb_registry__, owner.__tb_registry__)
    if bound is not None:
        return bound._in(context)
    if isinstance(context, _CreateScope) or not issubclass(context._model, owner):
        raise _error("step_class_field_owner_mismatch")
    return context._thing


class _IidDescriptor:  # pyright: ignore[reportUnusedClass]
    @overload
    def __get__(self, obj: _Bound | None, owner: type[mv.Model]) -> mv.Attribute: ...
    @overload
    def __get__(self, obj: mv.Model, owner: type[mv.Model]) -> Iid | None: ...

    def __get__(
        self, obj: mv.Model | _Bound | None, owner: type[mv.Model]
    ) -> Iid | None | mv.Attribute:
        bound = obj if isinstance(obj, _Query) else None
        if isinstance(obj, mv.Model) and bound is None:
            return obj._iid
        model = bound._model if bound is not None else owner
        return _reference(mv._Iid, lambda b: _receiver(model, b, bound).iid())


def _reference[A: mv.Attribute](cls: type[A], resolve: Callable[[_Context], _StepValue]) -> A:
    attr = object.__new__(cls)
    attr._reference = resolve
    return attr


def _many_reference[A: mv.Attribute](
    cls: type[A], resolve: Callable[[_Context], _StepValue]
) -> mv.Many[A]:
    attr = cast(mv.Many[A], object.__new__(mv.Many))
    object.__setattr__(attr, "_domain", cls._domain)
    attr._reference = resolve
    return attr


def _domain_class(domain: str) -> type[mv.Attribute]:
    return {
        "integer": mv.Integer,
        "decimal": mv.Decimal,
        "double": mv.Double,
        "string": mv.String,
        "boolean": mv.Boolean,
        "date": mv.Date,
        "datetime": mv.DateTime,
        "datetime-tz": mv.DateTimeTZ,
        "duration": mv.Duration,
    }[domain]


def _expression(  # pyright: ignore[reportUnusedFunction]
    domain: str, resolve: Callable[[_Context], _StepValue], *operands: object
) -> _Scalar:
    cls = _domain_class(domain)
    if any(isinstance(v, mv.Many) for v in operands):
        return _many_reference(cls, resolve)
    return _reference(cls, resolve)


def _computed(domain: str, value: object) -> mv.Attribute:  # pyright: ignore[reportUnusedFunction]
    attr = object.__new__(_domain_class(domain))
    attr._attribute_value = value
    return attr


def _member(  # pyright: ignore[reportUnusedFunction]
    owner: type[object], name: str, bound: _Bound | None = None
) -> _Scalar | mv.Role[object]:
    if not issubclass(owner, mv.Model):
        raise _error("invalid_model_identity")
    _, domain, label = owner.__tb_step_members__[name]
    if domain == "role":
        marker = next(
            cast(mv.Role[object], m)
            for m in owner.model_fields[name].metadata
            if isinstance(m, mv.Role)
        )
        return mv._RoleField(marker, owner, label, bound)
    attr = cast(type[mv.Attribute], owner.__tb_write_fields__[name][0])

    def resolve(b: _Context) -> _StepValue:
        return _receiver(owner, b, bound).field(label)

    field = (
        _many_reference(attr, resolve)
        if bound is not None and bound._many
        else _reference(attr, resolve)
    )
    field._presence = lambda b, yes: (
        _receiver(owner, b, bound).has(label) if yes else _receiver(owner, b, bound).lacks(label)
    )
    return field


def reachable[A: mv.Model, B: mv.Model](
    source: A,
    target: B,
    relation: type[mv.Relation],
    from_role: mv.Role[A],
    to_role: mv.Role[B],
    *,
    minimum: int,
    maximum: int,
) -> Condition:
    if (
        not isinstance(from_role, mv._RoleField)
        or not isinstance(to_role, mv._RoleField)
        or from_role._owner is not relation
        or to_role._owner is not relation
    ):
        raise _error("reachable_role_owner_mismatch")
    if not (0 <= minimum <= maximum <= 255):
        raise _error("query_plan_reachable_depth")

    def resolve(b: _Context) -> _StepCondition:
        _package(b._model.__tb_registry__, relation.__tb_registry__)
        return _StepCondition.reachable(
            _player(b, source),
            _player(b, target),
            relation.__type_id__,
            from_role._label,
            to_role._label,
            minimum,
            maximum,
        )

    return Condition(resolve)


def _function[E: mv.Attribute](  # pyright: ignore[reportUnusedFunction]
    registry: _ModelRegistry,
    name: str,
    result: type[E],
    args: tuple[tuple[str, object], ...],
) -> E | mv.Many[E]:
    def resolve(b: _Context) -> _StepValue:
        _package(b._model.__tb_registry__, registry)
        return _StepValue.function(
            name, [_operand(b, arg_domain, value) for arg_domain, value in args]
        )

    if any(isinstance(v, mv.Many) for _, v in args):
        return _many_reference(result, resolve)
    return _reference(result, resolve)


from . import model_values as mv  # noqa: E402
from ._step_values import _Scalar  # noqa: E402
