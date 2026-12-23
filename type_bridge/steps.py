"""Schema-typed operands for the native step recorder.

Generated model scans and key lookups include descendants. Concrete models
also provide `exact()` to restrict a scan to the named type.
"""

# pyright: strict, reportPrivateUsage=false
from __future__ import annotations

import json
from collections.abc import Callable, Iterable
from datetime import date, datetime, timedelta
from decimal import Decimal
from inspect import getattr_static
from typing import (
    TYPE_CHECKING,
    ClassVar,
    Generic,
    Literal,
    Never,
    Protocol,
    Self,
    TypeVar,
    cast,
    overload,
)

from type_bridge_core import (
    Iid,
    TypeBridgeError,
    _error,
    _ModelRegistry,
    _Step,
    _step_cross,
    _step_insert,
    _step_insert_many,
    _step_put,
    _step_put_many,
    _step_select,
    _StepCondition,
    _StepThing,
    _StepValue,
)

from ._step_connection import AsyncStepConnection, Staged, StagedTransaction, StepConnection
from ._step_results import (
    Group,
    Plan,
    ReadGroup,
    ReadPlan,
    ReadRows,
    Reduction,
    Rows,
    SortKey,
    WriteMany,
    _ReadOps,
    _RowOps,
    _scalar,
    _slot,
    _Window,
    _Windowed,
    count,
    max_,
    mean,
    median,
    min_,
    std,
    sum_,
)
from ._step_values import _PlanDisplay, _Sortable

__all__ = [
    "AsyncStepConnection",
    "Column",
    "Condition",
    "Cross",
    "Group",
    "Plan",
    "ReadGroup",
    "ReadPlan",
    "ReadRows",
    "Reduction",
    "Rows",
    "SortKey",
    "Staged",
    "StagedTransaction",
    "StepConnection",
    "WriteMany",
    "Record",
    "WriteRows",
    "collect",
    "count",
    "cross",
    "max_",
    "mean",
    "median",
    "min_",
    "optional",
    "plan",
    "reachable",
    "select",
    "std",
    "sum_",
]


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


class _Stage:
    """A prefix that can precede another result in a pipeline."""


class _ReadStage(_Stage):
    pass


class _Column[T]:
    """A model-bearing projection column."""


class _ReadColumn[T](_Column[T]):
    pass


_M = TypeVar("_M", bound="mv.Model", covariant=True)
_R = TypeVar("_R", covariant=True)


class _Query(_PlanDisplay, _ReadOps[_M, _R], _ReadStage, _ReadColumn[_M], Generic[_M, _R]):  # noqa: UP046 - the parameters are covariant
    _model: type[_M]
    _thing: _StepThing
    _windows: tuple[_Window, ...]
    __tb_query__: ClassVar[bool] = True

    def __repr__(self) -> str:
        return f"<binding {self._model.__name__}>"

    # Stubs expose the schema fields and their precise types. Keep dynamic
    # lookup and Python's implicit model operations on the runtime class.
    if not TYPE_CHECKING:

        def __getattr__(self, name: str) -> object:
            if name == "iid" or name in self._model.__tb_step_members__:
                return getattr_static(self._model, name).__get__(self, self._model)
            raise _error("step_binding_requires_loaded_model")

        def _requires_loaded(self, *args: object) -> Never:
            raise _error("step_binding_requires_loaded_model")

        __dict__ = property(_requires_loaded)
        __bool__ = __iter__ = __eq__ = __hash__ = _requires_loaded
        __setattr__ = __delattr__ = __reduce_ex__ = _requires_loaded

    @classmethod
    def _bind(
        cls,
        model: type[mv.Model],
        thing: _StepThing,
        *,
        windows: tuple[_Window, ...] = (),
    ) -> Self:
        query = object.__new__(cls)
        object.__setattr__(query, "_model", model)
        object.__setattr__(query, "_thing", thing)
        step = thing.step()
        for apply in windows:
            step = apply(step)
        object.__setattr__(query, "_windows", windows)
        object.__setattr__(query, "_step", step)
        object.__setattr__(query, "_prefix", ())
        object.__setattr__(query, "_layout", None)
        return query

    def _scope(self) -> _Bound:
        return self

    def _window(self, apply: _Window) -> Self:
        return self._bind(
            self._model,
            self._thing,
            windows=(*self._windows, apply),
        )

    def _where(self, *conditions: object) -> Self:
        thing = self._thing
        for condition in conditions:
            if not isinstance(condition, Condition):
                raise TypeError("where expects a Condition for each argument")
            thing = thing.and_(condition._resolve(self))
        return self._bind(self._model, thing, windows=self._windows)

    def delete(self) -> WriteRows[_M]:
        return WriteRows(self._model, self._thing, self._step.delete(self._thing))

    def _set(self, values: dict[str, object]) -> WriteRows[_M]:
        if not values:
            raise _error("query_plan_write_empty")
        fields: list[tuple[str, _StepValue]] = []
        clears: list[str] = []
        for name, value in values.items():
            attr, owns = _ownership(self._model, name)
            info = self._model.model_fields[name]
            if any(isinstance(marker, mv.Card) for marker in info.metadata):
                raise _error("query_plan_update_cardinality")
            if value is None:
                clears.append(owns)
            else:
                fields.append((owns, _write_operand(self, name, attr, owns, value)))
        step = self._step
        if fields:
            step = step.set(self._thing, fields)
        # The core requires an ownership delete to be the final write stage.
        if clears:
            step = step.unset(self._thing, clears)
        return WriteRows(self._model, self._thing, step)

    def _edge(self, players: dict[str, object], *, unlink: bool) -> WriteRows[_M]:
        if len(players) != 1:
            raise TypeError("A link or unlink step changes exactly one role edge")
        ((name, player),) = players.items()
        member = self._model.__tb_step_members__.get(name)
        if member is None or member[1] != "role":
            raise _error("unknown_role")
        step = self._step.link(self._thing, member[2], _player(player)._in(self), unlink)
        return WriteRows(self._model, self._thing, step)

    @property
    def is_(self) -> Callable[[type[_M]], Condition]:
        """Match this model or a subtype (TypeQL `isa`)."""
        return lambda model: self._is_type(model, subtypes=True)

    @property
    def is_exact(self) -> Callable[[type[_M]], Condition]:
        """Match only this model (TypeQL `isa!`)."""
        return lambda model: self._is_type(model, subtypes=False)

    def _is_type(self, model: type[mv.Model], *, subtypes: bool) -> Condition:
        _package(self._model.__tb_registry__, model.__tb_registry__)
        return Condition(lambda b: self._in(b).is_(model.__type_id__, subtypes))

    def _in(self, context: _Context) -> _StepThing:
        _package(self._model.__tb_registry__, context._model.__tb_registry__)
        return self._thing


class _Write[M: mv.Model, R](_RowOps[M, R], _Stage, _Column[M]):
    def __init__(self, model: type[M], thing: _StepThing, step: _Step) -> None:
        self._model = model
        self._thing = thing
        super().__init__(_Query[mv.Model, object]._bind(model, thing), step)


type _CreateVerb = Literal["insert", "put", "put_exact"]


class WriteRows[M: mv.Model](_Write[M, list[M]]):
    """The models a write answers, one per row TypeDB answers."""

    # A list write takes rows built by the same operation on this model.
    _row: tuple[_CreateVerb, list[tuple[str, _StepValue]], list[tuple[str, _StepThing]]] | None = (
        None
    )


class _CreateScope:
    """A create has package authority but no implicit input row."""

    def __init__(self, model: type[mv.Model]) -> None:
        self._model = model


def _ownership(model: type[mv.Model], name: str) -> tuple[type[object], str]:
    field = model.__tb_write_fields__.get(name)
    if field is None:
        raise _error("unknown_field")
    return field


def _field_of(owner: str, owns: str) -> str:
    # The field as the model `owner` owns it. A value given for it is checked and named
    # there: TypeDB names the instance's own type, not the supertype that
    # declares the ownership, which a plan writes.
    attribute = json.loads(owns)["attribute"]
    return json.dumps({"attribute": attribute, "owner": json.loads(owner)})


def _write_operand(
    b: _Context, name: str, attr: type[object], owns: str, value: object
) -> _StepValue:
    field = _field_of(b._model.__type_id__, owns)
    if isinstance(value, _Scalar):
        if value._reference is not None:
            return value._reference(b)
        if value._domain != cast(type[mv.Attribute], attr)._domain:
            raise _error("field_value_attribute_mismatch")
    registry = b._model.__tb_registry__
    try:
        if not isinstance(value, _Scalar):
            # Checked as construction checks it: a wrong host value is one
            # refusal, wrong_scalar_domain, wherever the field is written.
            registry.validate_attribute_value(attr, value)
        return _literal(registry, b._model.__tb_step_members__[name][1], value, field)
    except TypeBridgeError as error:
        _name_the_field(error, field)
        raise


def _name_the_field(error: TypeBridgeError, field: str) -> None:
    # A host value is checked against its attribute, where no field is known;
    # given for a field, its refusal (a wrong domain or a broken attribute
    # rule) names the field as an owner constraint's refusal does.
    identity = json.loads(field)
    attribute = {"kind": "type", "value": {"kind": "attribute", "label": identity["attribute"]}}
    if not error.path or error.path == [attribute]:
        error.path = [
            {"kind": "type", "value": identity["owner"]},
            {"kind": "field", "value": identity},
        ]


def _player(value: object) -> _Bound:
    if not isinstance(value, _Query):
        raise _error(
            "incompatible_role_player",
            "a step needs a role-player binding. For a loaded model, pass a binding "
            'such as Item.get("I1")',
        )
    return cast(_Bound, value)


class Record[M]:
    """A validated JSON write. Each player names an existing thing by key."""

    def __init__(self, model: type[M], text: str) -> None:
        self._model = model
        if not issubclass(model, mv.Relation):
            raise TypeError("a relation record needs a generated relation class")
        self._fields, self._players = model.__tb_registry__.record_fields(model, text)


def _write_player(value: object, scope: _CreateScope) -> _StepThing:
    if isinstance(value, mv.Model):
        return scope._model.__tb_registry__.player_step(value)
    return _player(value)._in(scope)


def _create[M: mv.Model](  # pyright: ignore[reportUnusedFunction]
    model: type[M],
    values: dict[str, object],
    *rows: list[M] | M | Record[M] | list[Record[M]],
    verb: _CreateVerb,
    bulk: bool = False,
) -> Plan[list[M]]:
    """Build a keyword write, a write of one whole model, or one standalone
    statement over authored rows."""
    scope = _CreateScope(model)
    exact = verb == "put_exact"
    if rows:
        if len(rows) != 1 or values:
            raise TypeError("a write takes named fields, one model or one list of models")
        row = rows[0]
        if isinstance(row, list):
            if not bulk:
                raise TypeError(
                    f"{model.__name__} has a many-valued field: write its rows one by one"
                )
            items = cast(list[object], row)
            relation = issubclass(model, mv.Relation)
            if not relation and not any(isinstance(item, (Record, WriteRows)) for item in items):
                return WriteMany[M](
                    scope,
                    model.__tb_registry__.bulk_step(
                        model, cast(list[M], row), verb != "insert", exact=exact
                    ),
                )
            # Rows written as this model's own inserts or puts, players and all;
            # a relation's model writes its fields and players as its single
            # write does.
            written: list[tuple[list[tuple[str, _StepValue]], list[tuple[str, _StepThing]]]] = []
            for item in items:
                own = None
                if isinstance(item, Record):
                    item = _create(model, {}, cast("Record[M]", item), verb=verb)
                elif relation and type(item) is model:
                    item = _create(model, {}, item, verb=verb)
                if isinstance(item, WriteRows):
                    write = cast("WriteRows[mv.Model]", item)
                    own = write._row if write._model is model else None
                if own is None or own[0] != verb:
                    raise TypeError(
                        f"a list {verb} of {model.__name__} takes {model.__name__} models "
                        f"or {model.__name__}.{verb}(...) rows"
                    )
                written.append((own[1], own[2]))
            step = (
                _step_insert_many(model.__type_id__, written)
                if verb == "insert"
                else _step_put_many(model.__type_id__, written, exact=exact)
            )
            return WriteMany[M](scope, step)
        if isinstance(row, Record):
            if row._model is not model:
                _package(model.__tb_registry__, row._model.__tb_registry__)
                raise TypeError(f"{model.__name__} requires its own JSON record")
            return _write_row(model, verb, row._fields, row._players)
        if type(row) is not model:
            raise TypeError(f"{model.__name__} writes a whole model of its own type only")
        # A loaded or read model writes the fields it holds, as if they were named.
        values = {name: value for name, value in vars(row).items() if value is not None}
    fields: list[tuple[str, _StepValue]] = []
    players: list[tuple[str, _StepThing]] = []
    # The schema's member order, not pydantic's (inherited fields first), so
    # one statement has one plan in every SDK.
    for name, (raw, domain, label) in model.__tb_step_members__.items():
        info = model.model_fields[name]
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
                raise TypeError("A collection input to a generated step requires a list")
            items = cast(list[object], value)
            model.__tb_registry__.validate_member_cardinality(model, raw, len(items))
        if domain == "role":
            players.extend((label, _write_player(player, scope)) for player in items)
        else:
            attr, owns = _ownership(model, name)
            for item in items:
                fields.append((owns, _write_operand(scope, name, attr, owns, item)))
    if values.keys() - model.model_fields.keys():
        raise _error("unknown_field")
    return _write_row(model, verb, fields, players)


def _write_row[M: mv.Model](
    model: type[M],
    verb: _CreateVerb,
    fields: list[tuple[str, _StepValue]],
    players: list[tuple[str, _StepThing]],
) -> WriteRows[M]:
    exact = verb == "put_exact"
    step, thing = (
        _step_insert(model.__type_id__, fields, players)
        if verb == "insert"
        else _step_put(model.__type_id__, fields, players, exact=exact)
    )
    write = WriteRows(model, thing, step)
    write._row = (verb, fields, players)
    return write


def _scan_root[B: _Bound](  # pyright: ignore[reportUnusedFunction]
    binding: type[B],
    model: type[mv.Model],
    *,
    exact: bool = False,
    key: tuple[str, _StepValue] | None = None,
) -> B:
    """A model root includes descendants unless the caller requests exact()."""
    if key is not None:
        thing = _StepThing.get(model.__type_id__, *key, exact=exact)
    else:
        scan = _StepThing.exact if exact else _StepThing.subtypes
        thing = scan(model.__type_id__)
    return binding._bind(model, thing)


def _lookup[B: _Bound](  # pyright: ignore[reportUnusedFunction]
    binding: type[B],
    model: type[mv.Model],
    key: str,
    attribute: type[object],
    value: object,
    *,
    exact: bool = False,
) -> B:
    if isinstance(value, mv.Attribute):
        _package(model.__tb_registry__, value.__tb_registry__)
        if not isinstance(value, attribute):
            raise _error("field_value_attribute_mismatch")
    else:
        # A key is checked as construction checks it, so a wrong host value
        # is the same refusal as at a write.
        try:
            model.__tb_registry__.validate_attribute_value(attribute, value)
        except TypeBridgeError as error:
            _name_the_field(error, _field_of(model.__type_id__, _ownership(model, key)[1]))
            raise
    _, domain, label = model.__tb_step_members__[key]
    literal = _literal(model.__tb_registry__, domain, value)
    return _scan_root(binding, model, exact=exact, key=(label, literal))


def _literal(
    registry: _ModelRegistry, domain: str, value: object, field: str | None = None
) -> _StepValue:
    if isinstance(value, mv.Attribute):
        if hasattr(type(value), "__tb_registry__"):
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
    if field is not None:
        return registry.field_literal(field, domain, value)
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


class _IidField(_Sortable):
    _domain = "string"
    _attribute_type = Iid

    def in_(self, iids: Iterable[Iid], /) -> Condition:
        pins = [self == iid for iid in iids]
        return Condition(lambda b: _StepCondition.any_([pin._resolve(b) for pin in pins]))


class _IidDescriptor:  # pyright: ignore[reportUnusedClass]
    @overload
    def __get__(self, obj: _Bound | None, owner: type[mv.Model]) -> Iid: ...
    @overload
    def __get__(self, obj: mv.Model, owner: type[mv.Model]) -> Iid | None: ...

    def __get__(
        self, obj: mv.Model | _Bound | None, owner: type[mv.Model]
    ) -> Iid | _IidField | None:
        bound = obj if isinstance(obj, _Query) else None
        if isinstance(obj, mv.Model) and bound is None:
            return obj._iid
        model = bound._model if bound is not None else owner
        field = _IidField()
        field._reference = lambda b: _receiver(model, b, bound).iid()
        field._display = f"{model.__name__}.iid"
        field._anchors = (bound,) if bound is not None else ()
        return field


def _reference[A: mv.Attribute](cls: type[A], resolve: Callable[[_Context], _StepValue]) -> A:
    attr = object.__new__(cls)
    attr._reference = resolve
    return attr


def _field_reference[A: mv.Attribute](
    kind: type[mv.Expression[mv.Attribute, None]],
    cls: type[A],
    resolve: Callable[[_Context], _StepValue],
) -> mv.Expression[A, None]:
    attr = cast(mv.Expression[A, None], object.__new__(kind))
    object.__setattr__(attr, "_domain", cls._domain)
    attr._reference = resolve
    object.__setattr__(attr, "_attribute_type", cls)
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
    return _derived(cls, resolve, operands)


def _derived[A: mv.Attribute](
    cls: type[A],
    resolve: Callable[[_Context], _StepValue],
    operands: tuple[object, ...],
    *,
    wrap_scalar: bool = False,
) -> A | mv.Expression[A, None]:
    anchors: list[_Bound] = []
    for operand in operands:
        if isinstance(operand, _Query):
            anchors.append(cast(_Bound, operand))
        elif isinstance(operand, _Scalar):
            wrap_scalar |= isinstance(operand, mv.Expression)
            anchors.extend(operand._anchors)
    result = _field_reference(mv.Scalar, cls, resolve) if wrap_scalar else _reference(cls, resolve)
    result._anchors = tuple(anchors)
    return result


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

    spec = owner.model_fields[name]
    card = next((mark for mark in spec.metadata if isinstance(mark, mv.Card)), None)
    if card is not None:
        kind = mv.RequiredMany if card.minimum else mv.Many
        field = _field_reference(kind, attr, resolve)
    elif not spec.is_required():
        field = _field_reference(mv.Scalar, attr, resolve)
    else:
        field = _reference(attr, resolve)
    field._anchors = (bound,) if bound is not None else ()
    field._display = f"{owner.__name__}.{name}"
    field._owns = (owner.__type_id__, owner.__tb_write_fields__[name][1])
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

    start = _player(source)
    end = _player(target)

    def resolve(b: _Context) -> _StepCondition:
        _package(b._model.__tb_registry__, relation.__tb_registry__)
        return _StepCondition.reachable(
            start._in(b),
            end._in(b),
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
    args: tuple[tuple[str | type[mv.Model], object], ...],
) -> mv.Scalar[E, None]:
    for kind, value in args:
        if isinstance(kind, type):
            if not isinstance(value, _Query):
                raise TypeError(f"{name} expects a {kind.__name__} binding")
            binding = cast(_Bound, value)
            _package(registry, binding._model.__tb_registry__)
            if not issubclass(binding._model, kind):
                raise TypeError(f"{name} expects a {kind.__name__} binding")

    def resolve(b: _Context) -> _StepValue:
        _package(b._model.__tb_registry__, registry)
        return _StepValue.function(
            name,
            [
                _operand(b, kind, value)
                if isinstance(kind, str)
                else _StepValue.thing(cast(_Bound, value)._in(b))
                for kind, value in args
            ],
        )

    return cast(
        mv.Scalar[E, None], _derived(result, resolve, tuple(v for _, v in args), wrap_scalar=True)
    )


from . import model_values as mv  # noqa: E402
from ._step_values import _Scalar  # noqa: E402


class _Projected[T](Protocol):
    @property
    def _attribute_type(self) -> type[T]: ...


class _NullableProjected[T](Protocol):
    @property
    def _nullable_attribute_type(self) -> type[T]: ...


class _Selected[T](Protocol):
    @property
    def _selected_type(self) -> type[T]: ...


# An optional model can also leave fields from its match unbound.
# A nullable scalar alone leaves all its neighbouring cells unchanged.
type _NullableReadArg[T] = Column[T] | _ReadColumn[T] | _NullableProjected[T]
type _NullableArg[T] = Column[T] | _Column[T] | _NullableProjected[T]
type _ReadArg[T] = _ReadColumn[T] | _Selected[T]
type _Arg[T] = _Column[T] | _Selected[T]
# Group by a field, a binding, or a literal in a supported value domain.
type _KeyValue = (
    mv.Model | mv.Attribute | Iid | bool | int | float | str | Decimal | datetime | date | timedelta
)
type _Key[T] = _Query[T, object] | _Projected[T] | T  # pyright: ignore[reportInvalidTypeArguments]


class Column[T]:
    """A related model projected as an optional cell or a collected list."""

    def __init__(self, binding: _Bound, kind: str) -> None:
        if not isinstance(binding, _Query):  # pyright: ignore[reportUnnecessaryIsInstance]
            raise TypeError("this step operation requires a generated model binding")
        if binding._windows:
            raise _error("step_scoped_column_window")
        self._binding = binding
        self._kind = kind


def optional[M: mv.Model](binding: _Query[M, object], /) -> Column[M | None]:
    """Keep the outer row when the binding and its projected fields are absent."""
    return Column(binding, "optional")


class Collected[M: mv.Model](Column[list[M]], _ReadColumn[list[M]]):
    """A collection is present even if it has no members."""


def collect[M: mv.Model](binding: _Query[M, object], /) -> Collected[M]:
    """Keep each outer row, including those with no members."""
    return Collected(binding, "collect")


class Cross[A, B](ReadRows[tuple[A, B]], _ReadStage):
    """A Cartesian pair, also usable as a pipeline prefix."""


def cross[A: mv.Model, B: mv.Model](
    left: _Query[A, object], right: _Query[B, object], /
) -> Cross[A, B]:
    if not isinstance(left, _Query) or not isinstance(right, _Query):  # pyright: ignore[reportUnnecessaryIsInstance]
        raise TypeError("this step operation requires a generated model binding")
    _package(left._model.__tb_registry__, right._model.__tb_registry__)
    windows = tuple(q._step for q in (left, right) if q._windows)
    return Cross(
        _CreateScope(left._model),
        _step_cross(left._thing, right._thing),
        windows,
        (0, (None, None)),
    )


class _Selection[R](_Windowed[R], _Stage):
    """A tuple of columns that can be sorted or used by a subsequent step."""

    def first[T](self: _Selection[list[T]]) -> Plan[T | None]:
        """Return the first tuple, or None if there are no rows."""
        return Plan(self._scope(), self._step.first(), self._prefix, self._layout)

    def one[T](self: _Selection[list[T]]) -> Plan[T]:
        """Require exactly one tuple before commit."""
        return Plan(self._scope(), self._step.one(), self._prefix, self._layout)

    def count(self) -> Plan[int]:
        """The number of tuples after the window. TypeDB counts them; no
        column is fetched. Apply `distinct()` first to count distinct tuples."""
        return Plan(self._scope(), self._step.count(), self._prefix)


class _ReadSelection[R](_Selection[R], ReadPlan[R], _ReadStage):
    def first[T](self: _ReadSelection[list[T]]) -> ReadPlan[T | None]:
        return ReadPlan(self._scope(), self._step.first(), self._prefix, self._layout)

    def one[T](self: _ReadSelection[list[T]]) -> ReadPlan[T]:
        return ReadPlan(self._scope(), self._step.one(), self._prefix, self._layout)

    def count(self) -> ReadPlan[int]:
        return ReadPlan(self._scope(), self._step.count(), self._prefix)

    def exists(self) -> ReadPlan[bool]:
        """Whether the read matches any tuple; no column is fetched."""
        return ReadPlan(self._scope(), self._step.exists(), self._prefix)


@overload
def select[M: mv.Model](a: _Query[M, object], /) -> _ReadSelection[list[tuple[M]]]: ...
@overload
def select[A](a: Column[A] | _Selected[A], /) -> _ReadSelection[list[tuple[A]]]: ...
@overload
def select[A, B](a: _ReadArg[A], b: _ReadArg[B], /) -> _ReadSelection[list[tuple[A, B]]]: ...
@overload
def select[A, B](
    a: _NullableReadArg[A], b: _NullableReadArg[B], /
) -> _ReadSelection[list[tuple[A, B]]]: ...
@overload
def select[A, B, C](
    a: _ReadArg[A], b: _ReadArg[B], c: _ReadArg[C], /
) -> _ReadSelection[list[tuple[A, B, C]]]: ...
@overload
def select[A, B, C](
    a: _NullableReadArg[A], b: _NullableReadArg[B], c: _NullableReadArg[C], /
) -> _ReadSelection[list[tuple[A, B, C]]]: ...
@overload
def select[A, B, C, D](
    a: _ReadArg[A], b: _ReadArg[B], c: _ReadArg[C], d: _ReadArg[D], /
) -> _ReadSelection[list[tuple[A, B, C, D]]]: ...
@overload
def select[A, B, C, D](
    a: _NullableReadArg[A],
    b: _NullableReadArg[B],
    c: _NullableReadArg[C],
    d: _NullableReadArg[D],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D]]]: ...
@overload
def select[A, B, C, D, E](
    a: _ReadArg[A], b: _ReadArg[B], c: _ReadArg[C], d: _ReadArg[D], e: _ReadArg[E], /
) -> _ReadSelection[list[tuple[A, B, C, D, E]]]: ...
@overload
def select[A, B, C, D, E](
    a: _NullableReadArg[A],
    b: _NullableReadArg[B],
    c: _NullableReadArg[C],
    d: _NullableReadArg[D],
    e: _NullableReadArg[E],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D, E]]]: ...
@overload
def select[A, B, C, D, E, F](
    a: _ReadArg[A],
    b: _ReadArg[B],
    c: _ReadArg[C],
    d: _ReadArg[D],
    e: _ReadArg[E],
    f: _ReadArg[F],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D, E, F]]]: ...
@overload
def select[A, B, C, D, E, F](
    a: _NullableReadArg[A],
    b: _NullableReadArg[B],
    c: _NullableReadArg[C],
    d: _NullableReadArg[D],
    e: _NullableReadArg[E],
    f: _NullableReadArg[F],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D, E, F]]]: ...
@overload
def select[
    A,
    B,
    C,
    D,
    E,
    F,
    G,
](
    a: _ReadArg[A],
    b: _ReadArg[B],
    c: _ReadArg[C],
    d: _ReadArg[D],
    e: _ReadArg[E],
    f: _ReadArg[F],
    g: _ReadArg[G],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D, E, F, G]]]: ...
@overload
def select[A, B, C, D, E, F, G](
    a: _NullableReadArg[A],
    b: _NullableReadArg[B],
    c: _NullableReadArg[C],
    d: _NullableReadArg[D],
    e: _NullableReadArg[E],
    f: _NullableReadArg[F],
    g: _NullableReadArg[G],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D, E, F, G]]]: ...
@overload
def select[
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
](
    a: _ReadArg[A],
    b: _ReadArg[B],
    c: _ReadArg[C],
    d: _ReadArg[D],
    e: _ReadArg[E],
    f: _ReadArg[F],
    g: _ReadArg[G],
    h: _ReadArg[H],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D, E, F, G, H]]]: ...
@overload
def select[A, B, C, D, E, F, G, H](
    a: _NullableReadArg[A],
    b: _NullableReadArg[B],
    c: _NullableReadArg[C],
    d: _NullableReadArg[D],
    e: _NullableReadArg[E],
    f: _NullableReadArg[F],
    g: _NullableReadArg[G],
    h: _NullableReadArg[H],
    /,
) -> _ReadSelection[list[tuple[A, B, C, D, E, F, G, H]]]: ...
@overload
def select(
    a: _NullableReadArg[object],
    b: _NullableReadArg[object],
    c: _NullableReadArg[object],
    d: _NullableReadArg[object],
    e: _NullableReadArg[object],
    f: _NullableReadArg[object],
    g: _NullableReadArg[object],
    h: _NullableReadArg[object],
    i: _NullableReadArg[object],
    /,
    *rest: _NullableReadArg[object],
) -> _ReadSelection[list[tuple[object, ...]]]: ...
@overload
def select[M: mv.Model](a: _Write[M, object], /) -> _Selection[list[tuple[M]]]: ...
@overload
def select[A, B](a: _Arg[A], b: _Arg[B], /) -> _Selection[list[tuple[A, B]]]: ...
@overload
def select[A, B](a: _NullableArg[A], b: _NullableArg[B], /) -> _Selection[list[tuple[A, B]]]: ...
@overload
def select[A, B, C](a: _Arg[A], b: _Arg[B], c: _Arg[C], /) -> _Selection[list[tuple[A, B, C]]]: ...
@overload
def select[A, B, C](
    a: _NullableArg[A], b: _NullableArg[B], c: _NullableArg[C], /
) -> _Selection[list[tuple[A, B, C]]]: ...
@overload
def select[A, B, C, D](
    a: _Arg[A], b: _Arg[B], c: _Arg[C], d: _Arg[D], /
) -> _Selection[list[tuple[A, B, C, D]]]: ...
@overload
def select[A, B, C, D](
    a: _NullableArg[A], b: _NullableArg[B], c: _NullableArg[C], d: _NullableArg[D], /
) -> _Selection[list[tuple[A, B, C, D]]]: ...
@overload
def select[A, B, C, D, E](
    a: _Arg[A], b: _Arg[B], c: _Arg[C], d: _Arg[D], e: _Arg[E], /
) -> _Selection[list[tuple[A, B, C, D, E]]]: ...
@overload
def select[A, B, C, D, E](
    a: _NullableArg[A],
    b: _NullableArg[B],
    c: _NullableArg[C],
    d: _NullableArg[D],
    e: _NullableArg[E],
    /,
) -> _Selection[list[tuple[A, B, C, D, E]]]: ...
@overload
def select[A, B, C, D, E, F](
    a: _Arg[A], b: _Arg[B], c: _Arg[C], d: _Arg[D], e: _Arg[E], f: _Arg[F], /
) -> _Selection[list[tuple[A, B, C, D, E, F]]]: ...
@overload
def select[A, B, C, D, E, F](
    a: _NullableArg[A],
    b: _NullableArg[B],
    c: _NullableArg[C],
    d: _NullableArg[D],
    e: _NullableArg[E],
    f: _NullableArg[F],
    /,
) -> _Selection[list[tuple[A, B, C, D, E, F]]]: ...
@overload
def select[
    A,
    B,
    C,
    D,
    E,
    F,
    G,
](
    a: _Arg[A], b: _Arg[B], c: _Arg[C], d: _Arg[D], e: _Arg[E], f: _Arg[F], g: _Arg[G], /
) -> _Selection[list[tuple[A, B, C, D, E, F, G]]]: ...
@overload
def select[A, B, C, D, E, F, G](
    a: _NullableArg[A],
    b: _NullableArg[B],
    c: _NullableArg[C],
    d: _NullableArg[D],
    e: _NullableArg[E],
    f: _NullableArg[F],
    g: _NullableArg[G],
    /,
) -> _Selection[list[tuple[A, B, C, D, E, F, G]]]: ...
@overload
def select[
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
](
    a: _Arg[A],
    b: _Arg[B],
    c: _Arg[C],
    d: _Arg[D],
    e: _Arg[E],
    f: _Arg[F],
    g: _Arg[G],
    h: _Arg[H],
    /,
) -> _Selection[list[tuple[A, B, C, D, E, F, G, H]]]: ...
@overload
def select[A, B, C, D, E, F, G, H](
    a: _NullableArg[A],
    b: _NullableArg[B],
    c: _NullableArg[C],
    d: _NullableArg[D],
    e: _NullableArg[E],
    f: _NullableArg[F],
    g: _NullableArg[G],
    h: _NullableArg[H],
    /,
) -> _Selection[list[tuple[A, B, C, D, E, F, G, H]]]: ...
@overload
def select(
    a: _NullableArg[object],
    b: _NullableArg[object],
    c: _NullableArg[object],
    d: _NullableArg[object],
    e: _NullableArg[object],
    f: _NullableArg[object],
    g: _NullableArg[object],
    h: _NullableArg[object],
    i: _NullableArg[object],
    /,
    *rest: _NullableArg[object],
) -> _Selection[list[tuple[object, ...]]]: ...
def select(*columns: object) -> Plan[object]:
    """Keep these columns for later steps or return one tuple per answer row."""
    if not columns:
        raise _error("query_plan_output_limit")
    operands: list[_Bound | _Write[mv.Model, object] | Column[object] | _Scalar] = []
    model = None
    for column in columns:
        if isinstance(column, (_Query, _Write, Column, _Scalar)):
            operand = cast(_Bound | _Write[mv.Model, object] | Column[object] | _Scalar, column)
            operands.append(operand)
            if isinstance(operand, Column):
                anchors = (operand._binding,)
            elif isinstance(operand, _Scalar):
                anchors = operand._anchors
            else:
                anchors = (operand,)
            for anchor in anchors:
                if model is None:
                    model = anchor._model
                else:
                    _package(model.__tb_registry__, anchor._model.__tb_registry__)
        else:
            raise TypeError(
                "a selection column must be a binding, write, scoped model column, or scalar operand"
            )
    if model is None:
        raise _error("query_plan_step_value_unbound")
    context = _CreateScope(model)
    native: list[tuple[str, _StepThing | _StepValue]] = []
    prefix: list[_Step] = []
    writes = False
    for operand in operands:
        if isinstance(operand, Column):
            native.append((operand._kind, operand._binding._thing))
        elif isinstance(operand, _Scalar):
            native.append(("value", _scalar(context, operand)))
            for binding in operand._anchors:
                if binding._windows and binding._step not in prefix:
                    prefix.append(binding._step)
        else:
            native.append(("model", operand._thing))
            if isinstance(operand, _Write):
                writes = True
            if isinstance(operand, _Write) or operand._windows:
                for part in (*operand._prefix, operand._step):
                    if part not in prefix:
                        prefix.append(part)
    step = _step_select(native)
    layout = (0, tuple(_slot(op) if isinstance(op, _Scalar) else None for op in operands))
    return (_Selection if writes else _ReadSelection)[object](context, step, tuple(prefix), layout)


@overload
def plan[T](*stages: *tuple[*tuple[_ReadStage, ...], ReadRows[T]]) -> ReadRows[T]: ...
@overload
def plan[M: mv.Model](
    *stages: *tuple[*tuple[_ReadStage, ...], _Query[M, list[M]]],
) -> ReadRows[M]: ...
@overload
def plan[T](*stages: *tuple[*tuple[_ReadStage, ...], _ReadSelection[T]]) -> _ReadSelection[T]: ...
@overload
def plan[T](*stages: *tuple[*tuple[_ReadStage, ...], ReadPlan[T]]) -> ReadPlan[T]: ...
@overload
def plan[M: mv.Model](*stages: *tuple[*tuple[_Stage, ...], WriteRows[M]]) -> Rows[M]: ...
@overload
def plan[T](*stages: *tuple[*tuple[_Stage, ...], Rows[T]]) -> Rows[T]: ...
@overload
def plan[M: mv.Model](*stages: *tuple[*tuple[_Stage, ...], _Query[M, list[M]]]) -> Rows[M]: ...
@overload
def plan[T](*stages: *tuple[*tuple[_Stage, ...], _Selection[T]]) -> _Selection[T]: ...
@overload
def plan[T](*stages: *tuple[*tuple[_Stage, ...], Plan[T]]) -> Plan[T]: ...
def plan(*stages: object) -> Plan[object]:
    """Compose prefix stages in order. The final step chooses the result."""
    if not stages or not isinstance(stages[-1], Plan):
        raise TypeError("a plan argument must be a step")
    last = cast(Plan[object], stages[-1])
    context = last._scope()
    prefix: list[_Step] = []
    read = isinstance(last, ReadPlan)
    for stage in stages[:-1]:
        if not isinstance(stage, Plan):
            raise TypeError("a plan argument must be a step")
        part = cast(Plan[object], stage)
        _package(context._model.__tb_registry__, part._scope()._model.__tb_registry__)
        prefix.extend(dep for dep in part._prefix if dep not in prefix)
        prefix.append(part._step)
        read = read and isinstance(stage, ReadPlan)
    prefix.extend(dep for dep in last._prefix if dep not in prefix)
    if isinstance(last, _Selection):
        return (_ReadSelection if read else _Selection)[object](
            context, last._step, tuple(prefix), last._layout
        )
    if not isinstance(last, _RowOps):
        return (ReadPlan if read else Plan)[object](
            context, last._step, tuple(prefix), last._layout
        )
    return (
        ReadRows[object](context, last._step, tuple(prefix), last._layout)
        if read
        else Rows[object](context, last._step, tuple(prefix), last._layout)
    )
