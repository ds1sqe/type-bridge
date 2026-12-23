# pyright: strict, reportPrivateUsage=false
"""Schema-independent building blocks of a generated package's models submodule."""

from __future__ import annotations

import json
from copy import copy
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from decimal import Decimal as DecimalValue
from functools import partial
from typing import ClassVar, Never, Self, Unpack, cast, get_args

from pydantic import (
    BaseModel,
    ConfigDict,
    Field,
    GetCoreSchemaHandler,
    GetJsonSchemaHandler,
    PrivateAttr,
    ValidatorFunctionWrapHandler,
    WrapValidator,
    model_validator,
)
from pydantic.config import ExtraValues
from pydantic.fields import FieldInfo
from pydantic.json_schema import JsonSchemaValue
from pydantic_core import PydanticUndefined, core_schema
from type_bridge_core import (
    Iid,
    TypeBridgeError,
    _error,
    _ModelRegistry,  # pyright: ignore[reportPrivateUsage]
    _StepValue,
)

from . import steps as _s
from ._step_values import _Fraction, _Numeric, _Ordered, _PlanDisplay, _Scalar, _Sortable, _Text

__all__ = [
    "Attribute",
    "Boolean",
    "Card",
    "Date",
    "DateTime",
    "DateTimeTZ",
    "Decimal",
    "Double",
    "Duration",
    "Entity",
    "Flag",
    "Iid",
    "Integer",
    "Key",
    "Many",
    "Model",
    "Reference",
    "Relation",
    "Role",
    "String",
    "Vector",
]


@dataclass(frozen=True)
class _TemporalKey:
    domain: str
    value: str | int


def _zoned_key(canonical: str) -> datetime | _TemporalKey:
    instant = _StepValue.zoned_instant_nanoseconds(canonical)
    if instant % 1000 == 0:
        # A local year outside 1..9999 can still name a Python instant in
        # another offset. Shift towards the interior of the datetime range.
        epoch = _StepValue.zoned_instant_nanoseconds("1970-01-01T00:00:00Z")
        elapsed = timedelta(microseconds=(instant - epoch) // 1000)
        offset = timedelta(days=1) - timedelta(microseconds=1)
        if instant > epoch:
            offset = -offset
        try:
            return datetime(1970, 1, 1, tzinfo=timezone(offset)) + (elapsed + offset)
        except OverflowError:
            pass
    return _TemporalKey("datetime_tz", instant)


class Attribute(_Scalar):
    """Nominal scalar validated by its package's native projection codec."""

    __slots__ = ("_attribute_value",)
    __tb_registry__: ClassVar[_ModelRegistry]
    __model_form__: ClassVar[str] = "complete"
    __type_id__: ClassVar[str]
    _attribute_value: object
    _domain: ClassVar[str]

    def __init__(self, value: object) -> None:
        self.__tb_registry__.validate_attribute_value(type(self), value)
        self._attribute_value = value

    @property
    def value(self) -> object:
        """Return the exact Python value, raising on a lossy temporal conversion."""
        if self._reference is not None:
            raise _error("step_field_has_no_value")
        if not hasattr(self, "__tb_registry__"):
            return self._attribute_value
        return self.__tb_registry__.attribute_native_value(self._view_type, self._attribute_value)

    @property
    def canonical(self) -> str | None:
        """Return lossless temporal text, including month or nanosecond precision."""
        if self._reference is not None:
            raise _error("step_field_has_no_value")
        if not hasattr(self, "__tb_registry__"):
            return None
        return self.__tb_registry__.attribute_canonical_text(self._view_type, self._attribute_value)

    def _equality_key(self) -> object:
        try:
            return self.value
        except ValueError:
            canonical = self.canonical
            if canonical is None:
                raise
            if self._domain == "datetime_tz":
                return _zoned_key(canonical)
            return _TemporalKey(self._domain, canonical)

    def __hash__(self) -> int:
        if self._reference is not None:
            raise TypeError(f"unhashable type: '{type(self).__name__}'")
        return hash(self._equality_key())

    def _display_value(self) -> object:
        canonical = self.canonical
        return self.value if canonical is None else canonical

    def __str__(self) -> str:
        if self._reference is not None:
            return super().__repr__()
        return str(self._display_value())

    def __repr__(self) -> str:
        if self._reference is not None:
            return super().__repr__()
        value = self._display_value()
        display = str(value) if isinstance(value, DecimalValue) else repr(value)
        return f"{type(self).__name__}({display})"

    @property
    def _view_type(self) -> type[Self] | str:
        return (
            type(self) if hasattr(type(self), "__tb_registry__") else self._domain.replace("_", "-")
        )

    @property
    def _attribute_type(self) -> type[Self]:
        return type(self)

    def runtime_attribute_value(self) -> object:
        if self._reference is not None:
            raise _error("step_field_has_no_value")
        return self._attribute_value

    def encode_attribute(self) -> bytes:
        if self._reference is not None:
            raise _error("step_field_has_no_value")
        return self.__tb_registry__.encode("attribute", self)

    @classmethod
    def decode_attribute(cls, data: bytes) -> Self:
        return cast(Self, cls.__tb_registry__.decode("attribute", cls, data))

    @classmethod
    def __get_pydantic_json_schema__(
        cls, schema: core_schema.CoreSchema, handler: GetJsonSchemaHandler
    ) -> JsonSchemaValue:
        # The same JSON scalar codec reads and writes an attribute.
        if schema["type"] == "function-plain" and (
            domain := schema.get("json_schema_input_schema")
        ):
            return handler(domain)
        return handler(schema)

    @classmethod
    def __get_pydantic_core_schema__(
        cls, source: object, handler: GetCoreSchemaHandler
    ) -> core_schema.CoreSchema:
        def validate(value: object, info: core_schema.ValidationInfo) -> Self:
            if type(value) is cls:
                value.runtime_attribute_value()
                return value
            if info.mode == "json":
                # JSON holds a value as `fetch` prints it; the core's codec reads it.
                value = cls.__tb_registry__.attribute_from_json(cls, json.dumps(value))
            return cls(value)

        def dump(value: Self, info: core_schema.SerializationInfo) -> object:
            if info.mode == "json":
                text = cls.__tb_registry__.attribute_to_json(cls, value._attribute_value)
                return json.loads(text)
            canonical = value.canonical
            if canonical is not None:
                try:
                    return value.value
                except ValueError:
                    return canonical
            return value._attribute_value

        json_schema = {
            "integer": core_schema.int_schema(),
            "double": core_schema.float_schema(),
            "boolean": core_schema.bool_schema(),
            "vector": core_schema.list_schema(core_schema.float_schema()),
        }.get(cls._domain, core_schema.str_schema())
        return core_schema.with_info_plain_validator_function(
            validate,
            json_schema_input_schema=json_schema,
            serialization=core_schema.plain_serializer_function_ser_schema(dump, info_arg=True),
        )


class String(_Text, Attribute):
    _domain = "string"


class Boolean(_Sortable, Attribute):
    _domain = "boolean"


class Integer(_Numeric, Attribute):
    _domain = "integer"


class Double(_Fraction, Attribute):
    _domain = "double"

    def __init__(self, value: object) -> None:
        # Python admits integers where a float is annotated. Convert only
        # losslessly. The projection validates the resulting scalar or rejects
        # the original out-of-domain input with its standard diagnostic.
        if type(value) is int:
            try:
                candidate = float(value)
            except OverflowError:
                pass
            else:
                if candidate == value:
                    value = candidate
        super().__init__(value)


class Decimal(_Fraction, Attribute):
    _domain = "decimal"


class Date(_Ordered, Attribute):
    _domain = "date"


class DateTime(_Ordered, Attribute):
    _domain = "datetime"


class DateTimeTZ(_Ordered, Attribute):
    _domain = "datetime_tz"


class Duration(Attribute):
    _domain = "duration"


class Vector(Attribute):
    """TypeDB's `vector(N, "float32")`: compared by equality only, as TypeDB does."""

    _domain = "vector"

    def __init__(self, value: object) -> None:
        # Held as a tuple, so the value stays as written and hashable.
        super().__init__(tuple(cast(list[float], value)) if type(value) is list else value)


class Expression[A: Attribute, Missing](_Fraction, _Text):
    """A plan value. Selecting it answers one cell per row."""

    _attribute_type: type[A]


class Scalar[A: Attribute, Missing](Expression[A, Missing]):
    """A scalar operand such as an optional field or a function result."""


class Many[A: Attribute](Expression[A, None]):
    """A multiple-valued field that may have no values."""


class RequiredMany[A: Attribute](Expression[A, Never]):
    """A multiple-valued field with at least one value per owner."""


@dataclass(frozen=True)
class Card:
    """Bounds declared by an owned field or role in the generated schema."""

    minimum: int
    maximum: int | None


class Key:
    """Marker for a schema key."""


def Flag(marker: type[Key] | Card) -> FieldInfo:
    """Declare a required key or a cardinality-constrained list."""
    field = (
        FieldInfo(default_factory=list)
        if isinstance(marker, Card) and marker.minimum == 0
        else FieldInfo()
    )
    field.metadata.append(marker)
    return field


@dataclass(frozen=True)
class Role[P]:
    """A generated relation role with its player type and declared cardinality."""

    name: str
    player: type[P] | str
    card: Card = Card(0, 1)
    sequence: bool = False
    read: str | None = None

    def __get_pydantic_core_schema__(
        self, source: object, handler: GetCoreSchemaHandler
    ) -> core_schema.CoreSchema:
        # An Item and its FinalItem subtype can have identical fields. If
        # the union guesses the other class, the next write matches the
        # wrong type even though its key is unchanged.
        element = get_args(source)[0] if self.sequence else source
        choices = get_args(element)
        players = [t for t in choices if isinstance(t, type) and issubclass(t, Model)]
        if len({_player_label(t) for t in players}) < 2:
            return handler(source)
        union = core_schema.union_schema(
            [(handler.generate_schema(_TaggedPlayer(t)), _player_label(t)) for t in players],
            serialization=core_schema.wrap_serializer_function_ser_schema(_dump_player),
        )
        if self.sequence:
            return core_schema.list_schema(union)
        if type(None) in choices:
            return core_schema.nullable_schema(union)
        return union


def _player_label(model: type[Model]) -> str:
    return cast(str, json.loads(model.__type_id__)["label"])


@dataclass(frozen=True)
class _TaggedPlayer:
    model: type[Model]

    def __get_pydantic_core_schema__(
        self, source: object, handler: GetCoreSchemaHandler
    ) -> core_schema.CoreSchema:
        return core_schema.no_info_before_validator_function(
            self._validate, handler.generate_schema(self.model)
        )

    def _validate(self, value: object) -> object:
        if not isinstance(value, dict):
            return value
        members = cast(dict[str, object], value)
        label = _player_label(self.model)
        if members.get("$type") != label:
            raise ValueError(f"this player needs $type equal to {label!r}")
        return {key: field for key, field in members.items() if key != "$type"}

    def __get_pydantic_json_schema__(
        self, schema: core_schema.CoreSchema, handler: GetJsonSchemaHandler
    ) -> JsonSchemaValue:
        model = handler.resolve_ref_schema(handler(schema))
        return {
            **model,
            "properties": {"$type": {"const": _player_label(self.model)}, **model["properties"]},
            "required": ["$type", *model.get("required", [])],
        }


def _dump_player(value: Model, serialize: core_schema.SerializerFunctionWrapHandler) -> object:
    return {"$type": _player_label(type(value)), **serialize(value)}


class _RoleField(_PlanDisplay, Role[object]):  # pyright: ignore[reportUnusedClass]
    """Role metadata bound to an occurrence in a step."""

    def __init__(
        self, marker: Role[object], owner: type[Model], label: str, bound: _s._Bound | None
    ):
        super().__init__(marker.name, marker.player, marker.card, marker.sequence, marker.read)
        self._owner = owner
        self._label = label
        self._bound = bound

    def __repr__(self) -> str:
        return f"<plan field {self._owner.__name__}.{self.name}>"

    def __eq__(self, other: object) -> _s.Condition:  # pyright: ignore[reportIncompatibleMethodOverride]
        player = _s._player(other)
        return _s.Condition(
            lambda b: _s._receiver(self._owner, b, self._bound).links(self._label, player._in(b))
        )


class _StepDescriptor[R, W, V]:
    """Return the schema token on a class and the stored field on an instance."""

    def __init__(self, name: str, token: V) -> None:
        self.name = name
        self.token = token

    def __get__(self, obj: object, owner: type[object]) -> V | R:
        if obj is None:
            return self.token
        if isinstance(obj, _s._Query):
            query = cast(_s._Bound, obj)
            return cast(V, _s._member(query._model, self.name, query))
        return cast(R, vars(obj)[self.name])

    def __set__(self, obj: object, value: W) -> None:
        # BaseModel routes assignments to known fields through its validator.
        setattr(obj, self.name, value)


class Model(BaseModel):
    model_config = ConfigDict(
        extra="forbid", strict=True, validate_assignment=True, validate_by_name=True
    )
    __tb_registry__: ClassVar[_ModelRegistry]
    __tb_write_fields__: ClassVar[dict[str, tuple[type[object], str]]] = {}
    __tb_step_members__: ClassVar[dict[str, tuple[str, str, str]]] = {}
    __tb_field_names__: ClassVar[dict[str, str]] = {}
    __model_form__: ClassVar[str] = "complete"
    __type_id__: ClassVar[str]
    _iid: Iid | None = PrivateAttr(default=None)
    _deleted: bool = PrivateAttr(default=False)

    @property
    def deleted(self) -> bool:
        """Whether this snapshot was returned by a delete."""
        return self._deleted

    @property
    def iid(self) -> Iid | None:
        return self._iid

    def runtime_values(self) -> dict[str, object]:
        aliases = {escaped: original for original, escaped in self.__tb_field_names__.items()}
        return {
            aliases.get(name, name): tuple(cast(list[object], value))
            if isinstance(value, list)
            else value
            for name, value in self.__dict__.items()
        }

    def _create_values(self) -> dict[str, object]:
        # The wire distinguishes an omitted collection from a supplied empty one.
        return {
            name: value
            for name, value in self.runtime_values().items()
            if not isinstance(value, tuple)
            or value
            or self.__tb_field_names__.get(name, name) in self.model_fields_set
        }

    def __setattr__(self, name: str, value: object) -> None:
        if name not in type(self).model_fields:
            super().__setattr__(name, value)
            return
        # Pydantic publishes a field before running the after validator. Preserve
        # the previous model when the projection rejects an owner constraint.
        previous = self.__dict__.copy()
        supplied = self.__pydantic_fields_set__.copy()
        try:
            super().__setattr__(name, value)
        except BaseException:
            object.__setattr__(self, "__dict__", previous)
            object.__setattr__(self, "__pydantic_fields_set__", supplied)
            raise

    @classmethod
    def model_validate_json(
        cls,
        json_data: str | bytes | bytearray,
        *,
        strict: bool | None = None,
        extra: ExtraValues | None = None,
        context: object | None = None,
        by_alias: bool | None = None,
        by_name: bool | None = None,
    ) -> Self:
        """Validate JSON text; a document that names a key twice, a field by
        its name or its label, is refused with `record_json_malformed`.

        Only this call sees the text's keys: through a `TypeAdapter`, inside
        another model's JSON, or from a dict, pydantic parses the text itself
        and keeps the last value."""
        _refuse_a_field_named_twice(cls, json_data)
        return super().model_validate_json(
            json_data,
            strict=strict,
            extra=extra,
            context=context,
            by_alias=by_alias,
            by_name=by_name,
        )

    @model_validator(mode="before")
    @classmethod
    def _requires_loaded_model(cls, value: object) -> object:
        if isinstance(value, _s._Query):
            raise _error("step_binding_requires_loaded_model")
        # A model of another generated package is refused by its package, as
        # every binding refuses a foreign token, before Pydantic's type check.
        if isinstance(value, Model) and type(value).__tb_registry__ is not cls.__tb_registry__:
            raise _error("generated_token_package_mismatch")
        return value

    @model_validator(mode="after")
    def _validate_projected_input(self) -> Self:
        if self.__model_form__ == "complete":
            self.__tb_registry__.validate_create(type(self), self)
        return self

    @classmethod
    def __init_subclass__(cls, **kwargs: Unpack[ConfigDict]) -> None:
        # Runs before Pydantic collects fields. Keep the declaration's Role[P]
        # spelling while giving the validator its projected player/container.
        annotations: dict[str, object] = cls.__dict__.get("__annotations__", {})
        for name in annotations:
            marker = cls.__dict__.get(name)
            if not isinstance(marker, Role):
                continue
            marker = cast(Role[object], marker)
            player = marker.player if isinstance(marker.player, str) else marker.player.__name__
            if marker.read and marker.read != player:
                player += " | " + marker.read
            if marker.sequence:
                annotations[name] = f"list[{player}]"
                field = Flag(marker.card)
            elif marker.card.minimum == 0:
                annotations[name] = player + " | None"
                field = FieldInfo(default=None)
            else:
                annotations[name] = player
                field = FieldInfo()
            field.metadata.append(marker)
            setattr(cls, name, field)
        # A field also answers to its attribute's label, the key `fetch` prints.
        members: dict[str, tuple[str, str, str]] = cls.__dict__.get("__tb_step_members__", {})
        for name, (_, domain, label) in members.items():
            if label == name or domain == "role" or name not in annotations:
                continue
            current = cls.__dict__.get(name, PydanticUndefined)
            if not isinstance(current, FieldInfo):
                current = FieldInfo(default=current)
            field = (
                Field(alias=label, default_factory=current.default_factory)
                if current.default_factory is not None
                else Field(alias=label, default=current.default)
            )
            field.metadata.extend(current.metadata)
            setattr(cls, name, field)
        # A value given for a field names this model's field, an inherited one
        # too: TypeDB names the instance's own type, not the declaring supertype.
        writes: dict[str, tuple[type[object], str]] = cls.__dict__.get("__tb_write_fields__", {})
        inherited: dict[str, FieldInfo] = getattr(cls, "__pydantic_fields__", {})
        for name, (_, owns) in writes.items():
            if name in annotations:
                current = cls.__dict__.get(name, PydanticUndefined)
                if not isinstance(current, FieldInfo):
                    current = FieldInfo(default=current)
            elif name in inherited:
                current = copy(inherited[name])
                current.metadata = [m for m in current.metadata if not _names_a_field(m)]
            else:
                continue
            field = _s._field_of(cls.__type_id__, owns)  # pyright: ignore[reportPrivateUsage]
            current.metadata.append(WrapValidator(partial(_validate_at_field, field)))
            setattr(cls, name, current)
        super().__init_subclass__(**kwargs)


def _validate_at_field(field: str, value: object, handler: ValidatorFunctionWrapHandler) -> object:
    try:
        return handler(value)
    except TypeBridgeError as error:
        _s._name_the_field(error, field)  # pyright: ignore[reportPrivateUsage]
        raise


def _names_a_field(marker: object) -> bool:
    return (
        isinstance(marker, WrapValidator)
        and getattr(marker.func, "func", None) is _validate_at_field
    )


class _Members(tuple[tuple[str, object], ...]):
    """One JSON object's members in document order, repeated keys kept."""


def _refuse_a_field_named_twice(model: type[Model], text: str | bytes | bytearray) -> None:
    # Pydantic keeps the last value of a repeated key. `fetch` never prints a
    # key twice, and keeping either value would drop the other.
    try:
        document: object = json.loads(text, object_pairs_hook=_Members)
    except (ValueError, RecursionError):
        return  # pydantic reports text that is not JSON or nests too deeply
    if not isinstance(document, _Members):
        return
    fields = {name: name for name in model.model_fields} | {
        info.alias: name for name, info in model.model_fields.items() if info.alias
    }
    named = [fields.get(key, key) for key, _ in document]
    if len(set(named)) != len(named):
        raise _error("record_json_malformed")


class _Thing(Model):
    def encode_create(self) -> bytes:
        return self.__tb_registry__.encode("create", self)

    def encode_snapshot(self) -> bytes:
        return self.__tb_registry__.encode("snapshot", self)

    @classmethod
    def decode_snapshot(cls, data: bytes) -> Self:
        return cast(Self, cls.__tb_registry__.decode("snapshot", cls, data))


class Entity(_Thing):
    """Generated entity model."""


class Relation(_Thing):
    """Generated relation model with schema-typed role fields."""

    @classmethod
    def from_json(cls, text: str) -> _s.Record[Self]:
        """Load a write with key objects for its players."""
        return _s.Record(cls, text)

    def to_json(self) -> str:
        """Write a record with just the keys of the players."""
        return self.__tb_registry__.record_json(self)


class Reference(Model):
    __model_form__ = "reference"

    def encode_reference(self) -> bytes:
        return self.__tb_registry__.encode("reference", self)

    @classmethod
    def decode_reference(cls, data: bytes) -> Self:
        return cast(Self, cls.__tb_registry__.decode("reference", cls, data))


def _supports_direct_fill() -> bool:
    # Probe the installed Pydantic, including the state initialized by its
    # public constructor. Unknown layouts use model_construct for every row.
    probe = Model.model_construct()
    return (
        set(BaseModel.__slots__)
        == {"__dict__", "__pydantic_fields_set__", "__pydantic_extra__", "__pydantic_private__"}
        and not vars(probe)
        and probe.__pydantic_fields_set__ == set()
        and probe.__pydantic_extra__ is None
        and probe.__pydantic_private__ == {"_iid": None, "_deleted": False}
    )


def _install(  # pyright: ignore[reportUnusedFunction]
    projection: str,
    semantic: str,
    fingerprint: str,
    authority: bytes,
    models: list[tuple[type[object], type[Model] | None]],
    structs: list[type[object]],
) -> _ModelRegistry:

    namespace = {c.__name__: c for pair in models for c in pair if c is not None}
    for cls in namespace.values():
        if issubclass(cls, Model):
            cls.model_rebuild(force=True, _types_namespace=namespace)
    registry = _ModelRegistry(
        projection,
        semantic,
        fingerprint,
        models,
        authority,
        structs,
        _supports_direct_fill(),
    )
    for cls in namespace.values():
        setattr(cls, "__tb_registry__", registry)
        if issubclass(cls, Model):
            # Install after rebuilding so tokens never become field defaults.
            for name in cls.model_fields:
                token = _s._member(cls, name) if name in cls.__tb_step_members__ else None
                descriptor = _StepDescriptor[object, object, object](name, token)
                type.__setattr__(cls, name, descriptor)
            if issubclass(cls, _Thing):
                type.__setattr__(cls, "iid", _s._IidDescriptor())
    return registry
