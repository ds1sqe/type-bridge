from collections.abc import Sequence
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from decimal import Decimal as DecimalValue
from typing import ClassVar, Self, overload

from pydantic import BaseModel
from pydantic.fields import FieldInfo
from type_bridge_core import Iid as Iid
from type_bridge_core import _ModelRegistry  # pyright: ignore[reportPrivateUsage]

from ._step_values import _Scalar  # pyright: ignore[reportPrivateUsage]
from .steps import (  # pyright: ignore[reportPrivateUsage]
    Condition,
    ReadPlan,
    SortKey,
    _Bound,  # pyright: ignore[reportPrivateUsage]
    _IidDescriptor,  # pyright: ignore[reportPrivateUsage]
    _Pinned,  # pyright: ignore[reportPrivateUsage]
    _Query,  # pyright: ignore[reportPrivateUsage]
)

class Attribute(_Scalar):
    _attribute_value: object
    __tb_registry__: ClassVar[_ModelRegistry]
    @property
    def value(self) -> object: ...
    @property
    def canonical(self) -> str | None: ...
    def __init__(self, value: object, /) -> None: ...
    @property
    def _attribute_type(self) -> type[Self]: ...
    @property
    def _nullable_attribute_type(self) -> type[Self | None]: ...
    def __hash__(self) -> int: ...
    def runtime_attribute_value(self) -> object: ...
    def encode_attribute(self) -> bytes: ...
    @classmethod
    def decode_attribute(cls, data: bytes) -> Self: ...

class String(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> str: ...
    def __init__(self, value: str, /) -> None: ...
    def __eq__(self, other: String | str | Many[String]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: String | str | Many[String]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: String | str | Many[String]) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    def contains(self, other: String | str | Many[String]) -> Condition: ...
    starts_with = contains
    ends_with = contains
    like = contains
    def length(self) -> Integer: ...

class Integer(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> int: ...
    def __init__(self, value: int, /) -> None: ...
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    @overload
    def __add__(self, other: Integer | int) -> Integer: ...
    @overload
    def __add__(self, other: Many[Integer]) -> Many[Integer]: ...
    @overload
    def __add__(self, other: Decimal | DecimalValue) -> Decimal: ...
    @overload
    def __add__(self, other: Many[Decimal]) -> Many[Decimal]: ...
    @overload
    def __add__(self, other: Double | float) -> Double: ...
    @overload
    def __add__(self, other: Many[Double]) -> Many[Double]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__(self, other: Integer | int) -> Integer: ...
    @overload
    def __mod__(self, other: Many[Integer]) -> Many[Integer]: ...
    @overload
    def __mod__(self, other: Decimal | Double | DecimalValue | float) -> Double: ...
    @overload
    def __mod__(self, other: Many[Decimal | Double]) -> Many[Double]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double: ...
    @overload
    def __truediv__(self, other: Many[Integer | Decimal | Double]) -> Many[Double]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min(self, other: Integer | int) -> Integer: ...
    @overload
    def min(self, other: Many[Integer]) -> Many[Integer]: ...
    max = min
    def abs(self) -> Integer: ...
    __abs__ = abs

class Decimal(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> DecimalValue: ...
    def __init__(self, value: DecimalValue, /) -> None: ...
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    @overload
    def __add__(self, other: Integer | Decimal | int | DecimalValue) -> Decimal: ...
    @overload
    def __add__(self, other: Many[Integer | Decimal]) -> Many[Decimal]: ...
    @overload
    def __add__(self, other: Double | float) -> Double: ...
    @overload
    def __add__(self, other: Many[Double]) -> Many[Double]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__(self, other: Integer | Decimal | Double | int | DecimalValue | float) -> Double: ...
    @overload
    def __mod__(self, other: Many[Integer | Decimal | Double]) -> Many[Double]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double: ...
    @overload
    def __truediv__(self, other: Many[Integer | Decimal | Double]) -> Many[Double]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min(self, other: Decimal | DecimalValue) -> Decimal: ...
    @overload
    def min(self, other: Many[Decimal]) -> Many[Decimal]: ...
    max = min
    def abs(self) -> Decimal: ...
    __abs__ = abs
    def ceil(self) -> Integer: ...
    floor = ceil
    round = ceil

class Double(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> float: ...
    def __init__(self, value: float, /) -> None: ...
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    @overload
    def __add__(self, other: Integer | Decimal | Double | int | DecimalValue | float) -> Double: ...
    @overload
    def __add__(self, other: Many[Integer | Decimal | Double]) -> Many[Double]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__(self, other: Integer | Decimal | Double | int | DecimalValue | float) -> Double: ...
    @overload
    def __mod__(self, other: Many[Integer | Decimal | Double]) -> Many[Double]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double: ...
    @overload
    def __truediv__(self, other: Many[Integer | Decimal | Double]) -> Many[Double]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min(self, other: Double | float) -> Double: ...
    @overload
    def min(self, other: Many[Double]) -> Many[Double]: ...
    max = min
    def abs(self) -> Double: ...
    __abs__ = abs
    def ceil(self) -> Integer: ...
    floor = ceil
    round = ceil

class Boolean(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> bool: ...
    def __init__(self, value: bool, /) -> None: ...
    def __eq__(self, other: Boolean | bool | Many[Boolean]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Boolean | bool | Many[Boolean]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]

class Date(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> date: ...
    def __init__(self, value: date | str, /) -> None: ...
    def __eq__(self, other: Date | date | str | Many[Date]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Date | date | str | Many[Date]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: Date | date | str | Many[Date]) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__

class DateTime(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> datetime: ...
    def __init__(self, value: datetime | str, /) -> None: ...
    def __eq__(self, other: DateTime | datetime | str | Many[DateTime]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: DateTime | datetime | str | Many[DateTime]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: DateTime | datetime | str | Many[DateTime]) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__

class DateTimeTZ(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> datetime: ...
    def __init__(self, value: datetime | str, /) -> None: ...
    def __eq__(self, other: DateTimeTZ | datetime | str | Many[DateTimeTZ]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: DateTimeTZ | datetime | str | Many[DateTimeTZ]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: DateTimeTZ | datetime | str | Many[DateTimeTZ]) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__

class Duration(Attribute):
    __hash__ = Attribute.__hash__
    @property
    def value(self) -> timedelta: ...
    def __init__(self, value: timedelta, /) -> None: ...
    def __eq__(self, other: Duration | timedelta | Many[Duration]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Duration | timedelta | Many[Duration]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]

class Vector(Attribute):
    """TypeDB's `vector(N, "float32")`: compared by equality only, as TypeDB does."""

    __hash__ = Attribute.__hash__
    @property
    def value(self) -> tuple[float, ...]: ...
    def __init__(self, value: Sequence[float], /) -> None: ...
    def __eq__(self, other: Vector | Sequence[float]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    __ne__ = __eq__  # pyright: ignore[reportAssignmentType]

class Many[A: Attribute](_Scalar):
    def desc(
        self: Many[String | Boolean | Integer | Double | Decimal | Date | DateTime | DateTimeTZ],
    ) -> SortKey: ...
    @property
    def _attribute_type(self) -> type[A]: ...
    @property
    def _nullable_attribute_type(self) -> type[A | None]: ...
    @overload
    def __eq__(
        self: Many[Integer | Decimal | Double],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    @overload
    def __eq__(self: Many[String], other: String | str | Many[String]) -> Condition: ...
    @overload
    def __eq__(self: Many[Boolean], other: Boolean | bool | Many[Boolean]) -> Condition: ...
    @overload
    def __eq__(self: Many[Date], other: Date | date | str | Many[Date]) -> Condition: ...
    @overload
    def __eq__(
        self: Many[DateTime], other: DateTime | datetime | str | Many[DateTime]
    ) -> Condition: ...
    @overload
    def __eq__(
        self: Many[DateTimeTZ], other: DateTimeTZ | datetime | str | Many[DateTimeTZ]
    ) -> Condition: ...
    @overload
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self: Many[Duration], other: Duration | timedelta | Many[Duration]
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Many[Integer | Decimal | Double],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    @overload
    def __ne__(self: Many[String], other: String | str | Many[String]) -> Condition: ...
    @overload
    def __ne__(self: Many[Boolean], other: Boolean | bool | Many[Boolean]) -> Condition: ...
    @overload
    def __ne__(self: Many[Date], other: Date | date | str | Many[Date]) -> Condition: ...
    @overload
    def __ne__(
        self: Many[DateTime], other: DateTime | datetime | str | Many[DateTime]
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Many[DateTimeTZ], other: DateTimeTZ | datetime | str | Many[DateTimeTZ]
    ) -> Condition: ...
    @overload
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self: Many[Duration], other: Duration | timedelta | Many[Duration]
    ) -> Condition: ...
    @overload
    def __gt__(
        self: Many[Integer | Decimal | Double],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Condition: ...
    @overload
    def __gt__(self: Many[String], other: String | str | Many[String]) -> Condition: ...
    @overload
    def __gt__(self: Many[Date], other: Date | date | str | Many[Date]) -> Condition: ...
    @overload
    def __gt__(
        self: Many[DateTime], other: DateTime | datetime | str | Many[DateTime]
    ) -> Condition: ...
    @overload
    def __gt__(
        self: Many[DateTimeTZ], other: DateTimeTZ | datetime | str | Many[DateTimeTZ]
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    def contains(self: Many[String], other: String | str | Many[String]) -> Condition: ...
    starts_with = contains
    ends_with = contains
    like = contains
    def length(self: Many[String]) -> Many[Integer]: ...
    @overload
    def __add__(self: Many[Integer], other: Integer | int | Many[Integer]) -> Many[Integer]: ...
    @overload
    def __add__(
        self: Many[Integer], other: Decimal | DecimalValue | Many[Decimal]
    ) -> Many[Decimal]: ...
    @overload
    def __add__(self: Many[Integer], other: Double | float | Many[Double]) -> Many[Double]: ...
    @overload
    def __add__(
        self: Many[Decimal], other: Integer | Decimal | int | DecimalValue | Many[Integer | Decimal]
    ) -> Many[Decimal]: ...
    @overload
    def __add__(self: Many[Decimal], other: Double | float | Many[Double]) -> Many[Double]: ...
    @overload
    def __add__(
        self: Many[Double],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Many[Double]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__(self: Many[Integer], other: Integer | int | Many[Integer]) -> Many[Integer]: ...
    @overload
    def __mod__(
        self: Many[Integer], other: Decimal | Double | DecimalValue | float | Many[Decimal | Double]
    ) -> Many[Double]: ...
    @overload
    def __mod__(
        self: Many[Decimal],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Many[Double]: ...
    @overload
    def __mod__(
        self: Many[Double],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Many[Double]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__(
        self: Many[Integer],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Many[Double]: ...
    @overload
    def __truediv__(
        self: Many[Decimal],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Many[Double]: ...
    @overload
    def __truediv__(
        self: Many[Double],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Many[Integer | Decimal | Double],
    ) -> Many[Double]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min(self: Many[Integer], other: Integer | int | Many[Integer]) -> Many[Integer]: ...
    @overload
    def min(
        self: Many[Decimal], other: Decimal | DecimalValue | Many[Decimal]
    ) -> Many[Decimal]: ...
    @overload
    def min(self: Many[Double], other: Double | float | Many[Double]) -> Many[Double]: ...
    max = min
    @overload
    def abs(self: Many[Integer]) -> Many[Integer]: ...
    @overload
    def abs(self: Many[Decimal]) -> Many[Decimal]: ...
    @overload
    def abs(self: Many[Double]) -> Many[Double]: ...
    __abs__ = abs
    def ceil(self: Many[Decimal | Double]) -> Many[Integer]: ...
    floor = ceil
    round = ceil

@dataclass(frozen=True)
class Card:
    minimum: int
    maximum: int | None

class Key: ...

def Flag(marker: type[Key] | Card) -> FieldInfo: ...

@dataclass(frozen=True)
class Role[P]:
    name: str
    player: type[P] | str
    card: Card = ...
    sequence: bool = ...
    read: str | None = ...
    def __eq__(self, other: P) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]

class _RoleField(Role[object]):
    _owner: type[Model]
    _label: str
    def __init__(
        self, marker: Role[object], owner: type[Model], label: str, bound: _Bound | None
    ) -> None: ...

class _StepDescriptor[R, W, V, VM]:
    def __init__(self, name: str, token: V) -> None: ...
    # A key-pinned binding reads one value per field, as the core's pin has it.
    @overload
    def __get__(self, obj: _Query[Model, object, _Pinned], owner: type[object]) -> V: ...
    @overload
    def __get__(self, obj: ReadPlan[Sequence[object]], owner: type[object]) -> VM: ...
    @overload
    def __get__(self, obj: None | ReadPlan[object], owner: type[object]) -> V: ...
    @overload
    def __get__(self, obj: object, owner: type[object]) -> R: ...
    def __set__(self, obj: object, value: W) -> None: ...

class Model(BaseModel):
    __tb_registry__: ClassVar[_ModelRegistry]
    __tb_write_fields__: ClassVar[dict[str, tuple[type[object], str]]]
    __tb_step_members__: ClassVar[dict[str, tuple[str, str, str]]]
    __type_id__: ClassVar[str]
    @property
    def _iid(self) -> Iid | None: ...
    def runtime_values(self) -> dict[str, object]: ...
    @property
    def iid(self) -> Iid | None: ...
    @property
    def deleted(self) -> bool: ...

class _Thing(Model):
    iid: ClassVar[_IidDescriptor] = ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def encode_create(self) -> bytes: ...
    def encode_snapshot(self) -> bytes: ...
    @classmethod
    def decode_snapshot(cls, data: bytes) -> Self: ...

class Entity(_Thing):
    """Generated entity model."""

class Relation(_Thing): ...

class Reference(Model):
    def encode_reference(self) -> bytes: ...
    @classmethod
    def decode_reference(cls, data: bytes) -> Self: ...

def _supports_direct_fill() -> bool: ...
def _install(
    projection: str,
    semantic: str,
    fingerprint: str,
    authority: bytes,
    models: list[tuple[type[object], type[Model] | None]],
    structs: list[type[object]],
) -> _ModelRegistry: ...
